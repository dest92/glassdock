//! Launchpad: pantalla de vidrio con todas las apps (shell:AppsFolder), búsqueda
//! al tipear, rueda para desplazarse, Enter abre la seleccionada, Esc cierra.
//! En modo compacto es el menú Inicio propio: un panel de vidrio sobre el botón Inicio,
//! con anclados, todas las apps y botones de energía.
//!
//! Rendimiento:
//! - Índice (`Index`) armado en un hilo vigía de prioridad de fondo, que duerme en
//!   `WaitForMultipleObjects` sobre las carpetas del menú Inicio y sobre un evento del
//!   catálogo de paquetes: sólo reindexa cuando Windows avisa que algo cambió (sin sondeo).
//! - Búsqueda: arreglo de sufijos con búsqueda binaria (ver `search.rs`).
//! - Celdas retenidas: cada app se dibuja (texto + ícono) una sola vez y se reusa entre
//!   búsquedas y aperturas; filtrar es reordenar, no redibujar.
//! - Virtualización: sólo las filas visibles están colgadas del árbol de composición.
//! - Hovers: animaciones implícitas del compositor (sin timers ni CPU).

use crate::anim::Spring;
use crate::gfx::glass::{Glass, GlassStyle};
use crate::gfx::*;
use crate::icons::{ICON_PX, IconLoader};
use crate::search::{Entry, Searcher};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{HRESULT, HSTRING, Result};
use windows_numerics::Vector3;

pub const T_ANIM: usize = 1;

#[derive(Clone)]
pub struct App {
    pub name: String,
    pub path: String,
}

/// Botones de energía del pie del menú Inicio propio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Lock,
    Sleep,
    Restart,
    Shutdown,
}

/// Menú Inicio propio abierto (para el indicador del botón Inicio).
pub static START_OPEN: AtomicBool = AtomicBool::new(false);

// ---------------------------------------------------------------- índice

/// Apps (orden alfabético) + índice de búsqueda. Inmutable salvo los usos: un índice
/// nuevo reemplaza al anterior y los paneles abiertos siguen con el suyo.
pub struct Index {
    pub apps: Vec<App>,
    /// Ruta en minúsculas → posición (anclados en O(1)).
    by_path: HashMap<String, u32>,
    searcher: Mutex<Searcher>,
}

static INDEX: Mutex<Option<Arc<Index>>> = Mutex::new(None);
static WATCHING: AtomicBool = AtomicBool::new(false);
static INDEX_BUILDING: AtomicBool = AtomicBool::new(false);
static INDEX_FAILED: AtomicBool = AtomicBool::new(false);
static INDEX_WAITERS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static USAGE: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);

pub const WM_APP_INDEX_READY: u32 = WM_APP + 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexState {
    Empty,
    Ready,
    Building,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenPlan {
    UseIndex,
    Wait,
    StartBuild,
}

/// Decide la ruta de apertura sin invocar el enumerador de AppsFolder.
pub fn open_plan(state: IndexState) -> OpenPlan {
    match state {
        IndexState::Ready => OpenPlan::UseIndex,
        IndexState::Building => OpenPlan::Wait,
        IndexState::Empty | IndexState::Failed => OpenPlan::StartBuild,
    }
}

/// Adquiere el único slot de construcción. El builder corre fuera del hilo llamador.
pub(crate) fn try_begin_build(gate: &AtomicBool) -> bool {
    gate.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

thread_local! {
    /// Íconos ya procesados, por "ruta@tamaño" (sobreviven al cerrar el panel).
    static ARTS: RefCell<HashMap<String, (CompositionDrawingSurface, CompositionDrawingSurface)>> = RefCell::new(HashMap::new());
    /// Celdas ya dibujadas (texto + sprites), por "ruta@tamaño@tema".
    static CELLS: RefCell<HashMap<String, CellVis>> = RefCell::new(HashMap::new());
}

fn build_index() -> std::result::Result<Index, String> {
    let apps = try_list_apps()?;
    let by_path = apps.iter().enumerate().map(|(i, a)| (a.path.to_lowercase(), i as u32)).collect();
    let entries = with_usage(|u| {
        apps.iter()
            .map(|a| {
                let mut e = Entry::new(&a.name);
                e.uses = u.get(&a.path.to_lowercase()).copied().unwrap_or(0);
                e
            })
            .collect()
    });
    Ok(Index { apps, by_path, searcher: Mutex::new(Searcher::new(entries)) })
}

fn store(ix: Index) {
    if let Ok(mut g) = INDEX.lock() {
        *g = Some(Arc::new(ix));
    }
}

/// Arranca el hilo vigía (una vez): indexa y re-indexa sólo cuando el sistema avisa.
pub fn prewarm() {
    if std::env::var_os("GLASSDOCK_NO_PREWARM").is_some() || WATCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    queue_index_build();
    std::thread::spawn(watch_loop);
}

fn index_state() -> IndexState {
    if INDEX.lock().ok().is_some_and(|g| g.is_some()) {
        IndexState::Ready
    } else if INDEX_BUILDING.load(Ordering::Acquire) {
        IndexState::Building
    } else if INDEX_FAILED.load(Ordering::Acquire) {
        IndexState::Failed
    } else {
        IndexState::Empty
    }
}

/// Obtiene el índice listo o agenda su construcción para una apertura fría.
pub fn index_for_open(hwnd: HWND) -> Option<Arc<Index>> {
    match open_plan(index_state()) {
        OpenPlan::UseIndex => INDEX.lock().ok().and_then(|g| g.clone()),
        OpenPlan::Wait => {
            add_index_waiter(hwnd);
            None
        }
        OpenPlan::StartBuild => {
            add_index_waiter(hwnd);
            queue_index_build();
            None
        }
    }
}

pub fn retry_index(hwnd: HWND) {
    add_index_waiter(hwnd);
    queue_index_build();
}

pub fn cancel_index_waiter(hwnd: HWND) {
    if let Ok(mut waiters) = INDEX_WAITERS.lock() {
        let raw = hwnd.0 as isize;
        waiters.retain(|&w| w != raw);
    }
}

fn add_index_waiter(hwnd: HWND) {
    if let Ok(mut waiters) = INDEX_WAITERS.lock() {
        let raw = hwnd.0 as isize;
        if !waiters.contains(&raw) {
            waiters.push(raw);
        }
    }
}

/// Agenda una construcción inicial o una actualización. En una actualización se
/// conserva el índice anterior hasta que el nuevo esté completo.
fn queue_index_build() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
    if !try_begin_build(&INDEX_BUILDING) {
        return;
    }
    INDEX_FAILED.store(false, Ordering::Release);
    let spawned = std::thread::Builder::new().name("GlassDock app index".into()).spawn(|| {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        }
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let result = if com.is_ok() { build_index() } else { Err(format!("COM: {com}")) };
        if com.is_ok() {
            unsafe { CoUninitialize() };
        }
        match result {
            Ok(ix) => {
                store(ix);
                INDEX_FAILED.store(false, Ordering::Release);
            }
            Err(e) => {
                crate::log(&format!("índice de apps: {e}"));
                if INDEX.lock().ok().is_some_and(|g| g.is_none()) {
                    INDEX_FAILED.store(true, Ordering::Release);
                }
            }
        }
        INDEX_BUILDING.store(false, Ordering::Release);
        let waiters = INDEX_WAITERS.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default();
        for raw in waiters {
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_APP_INDEX_READY, WPARAM(0), LPARAM(0));
            }
        }
    });
    if let Err(e) = spawned {
        INDEX_BUILDING.store(false, Ordering::Release);
        INDEX_FAILED.store(true, Ordering::Release);
        crate::log(&format!("no se pudo iniciar la carga del índice: {e}"));
        let waiters = INDEX_WAITERS.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default();
        for raw in waiters {
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_APP_INDEX_READY, WPARAM(0), LPARAM(0));
            }
        }
    }
}

fn watch_loop() {
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Threading::*;
    unsafe {
        // Prioridad de fondo: CPU y E/S de disco bajas, no compite con el dock ni con juegos.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let mut handles: Vec<HANDLE> = Vec::new();
    let dirs = [
        std::env::var("ProgramData").map(|p| format!("{p}\\Microsoft\\Windows\\Start Menu\\Programs")),
        std::env::var("APPDATA").map(|p| format!("{p}\\Microsoft\\Windows\\Start Menu\\Programs")),
    ];
    for d in dirs.into_iter().flatten() {
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
        if let Ok(h) = unsafe { FindFirstChangeNotificationW(&HSTRING::from(d), true, filter) } {
            handles.push(h);
        }
    }
    let n_dirs = handles.len();
    // Apps empaquetadas (Store/MSIX): el catálogo avisa al terminar de instalar/actualizar/quitar.
    let pkg_event = unsafe { CreateEventW(None, false, false, None) }.ok();
    let _catalog = pkg_event.and_then(|ev| watch_packages(ev).ok());
    if let Some(ev) = pkg_event {
        handles.push(ev);
    }
    if handles.is_empty() {
        return;
    }
    loop {
        let r = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        if i >= handles.len() {
            return;
        }
        // Debounce: un instalador toca muchos archivos seguidos; esperar 1,5 s de calma.
        let mut rearm = vec![i];
        loop {
            for &k in &rearm {
                if k < n_dirs {
                    let _ = unsafe { FindNextChangeNotification(handles[k]) };
                }
            }
            rearm.clear();
            let r = unsafe { WaitForMultipleObjects(&handles, false, 1500) };
            if r == WAIT_TIMEOUT {
                break;
            }
            let k = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            if k >= handles.len() {
                return;
            }
            rearm.push(k);
        }
        queue_index_build();
    }
}

/// Se suscribe a los eventos del catálogo de paquetes; cada cambio completo señala `ev`.
fn watch_packages(ev: HANDLE) -> Result<windows::ApplicationModel::PackageCatalog> {
    use windows::ApplicationModel::*;
    use windows::Foundation::TypedEventHandler;
    let cat = PackageCatalog::OpenForCurrentUser()?;
    let raw = ev.0 as isize;
    let signal = move || unsafe {
        let _ = windows::Win32::System::Threading::SetEvent(HANDLE(raw as *mut _));
    };
    let s1 = signal.clone();
    cat.PackageInstalling(&TypedEventHandler::<PackageCatalog, PackageInstallingEventArgs>::new(move |_, a| {
        if a.as_ref().and_then(|a| a.IsComplete().ok()).unwrap_or(false) {
            s1();
        }
        Ok(())
    }))?;
    let s2 = signal.clone();
    cat.PackageUninstalling(&TypedEventHandler::<PackageCatalog, PackageUninstallingEventArgs>::new(move |_, a| {
        if a.as_ref().and_then(|a| a.IsComplete().ok()).unwrap_or(false) {
            s2();
        }
        Ok(())
    }))?;
    let s3 = signal;
    cat.PackageUpdating(&TypedEventHandler::<PackageCatalog, PackageUpdatingEventArgs>::new(move |_, a| {
        if a.as_ref().and_then(|a| a.IsComplete().ok()).unwrap_or(false) {
            s3();
        }
        Ok(())
    }))?;
    Ok(cat)
}

/// Devuelve un índice vacío usado sólo mientras se muestra el estado de carga/error.
fn empty_index() -> Arc<Index> {
    Arc::new(Index { apps: Vec::new(), by_path: HashMap::new(), searcher: Mutex::new(Searcher::new(Vec::new())) })
}

fn usage_file() -> std::path::PathBuf {
    crate::config::dir().join("usage.txt")
}

fn with_usage<R>(f: impl FnOnce(&mut HashMap<String, u32>) -> R) -> R {
    let mut g = USAGE.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(|| {
        std::fs::read_to_string(usage_file())
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('\t').and_then(|(n, p)| Some((p.to_lowercase(), n.parse().ok()?))))
            .collect()
    });
    f(map)
}

/// Cuenta un lanzamiento desde el panel (sube esa app en las búsquedas).
pub fn record_launch(path: &str) {
    let key = path.to_lowercase();
    with_usage(|m| {
        *m.entry(key.clone()).or_insert(0) += 1;
        let body: String = m.iter().map(|(p, n)| format!("{n}\t{p}\n")).collect();
        let _ = std::fs::write(usage_file(), body);
    });
    if let Some(ix) = INDEX.lock().ok().and_then(|g| g.clone()) {
        if let (Some(&i), Ok(mut s)) = (ix.by_path.get(&key), ix.searcher.lock()) {
            s.bump(i as usize);
        }
    }
}

// ---------------------------------------------------------------- panel

/// Visuales de una celda, retenidos entre búsquedas y aperturas.
#[derive(Clone)]
struct CellVis {
    root: ContainerVisual,
    icon: SpriteVisual,
    shine: SpriteVisual,
    pin_bg: SpriteVisual,
}

pub struct Launchpad {
    pub hwnd: HWND,
    gfx: Gfx,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    grid: ContainerVisual,
    viewport: ContainerVisual,
    footer: ContainerVisual,
    search_line: ContainerVisual,
    _bg: Glass,
    index: Arc<Index>,
    index_view: IndexView,
    suppress_retry_char: bool,
    /// Anclados de Inicio (rutas), primero en la grilla.
    pins: Vec<String>,
    /// Índices de `index.apps` en el orden en que se muestran.
    shown: Vec<usize>,
    /// Cuántos de `shown` son anclados (sólo sin búsqueda).
    npins: usize,
    /// Rango de celdas (índices de `shown`) colgadas del árbol ahora.
    attached: std::ops::Range<usize>,
    /// Íconos ya pedidos al hilo de íconos en este panel.
    requested: HashSet<String>,
    /// Botones de energía (x, y, lado, acción) en coords de ventana.
    power: Vec<(f32, f32, f32, Power)>,
    query: String,
    s: f32,
    w: f32,
    h: f32,
    /// Panel de contenido dentro de la ventana (a pantalla completa, toda la ventana).
    ox: f32,
    oy: f32,
    pw: f32,
    ph: f32,
    /// Menú Inicio compacto en lugar del Launchpad a pantalla completa.
    compact: bool,
    dark: bool,
    accent: windows::UI::Color,
    scroll: Spring,
    content_h: f32,
    last_tick: std::time::Instant,
    pub loader: IconLoader,
    fx: crate::config::IconGlass,
    /// Resaltado de celda (se desliza entre celdas con animación implícita).
    hl: SpriteVisual,
    /// Resaltado del botón de energía bajo el mouse.
    power_hl: SpriteVisual,
    /// Sólo Scale, para las celdas (su Offset cambia al reordenar y no debe animarse).
    implicit_scale: ImplicitAnimationCollection,
    /// Celda activa (mouse o flechas) como índice de `shown`.
    sel: Option<usize>,
    power_hover: Option<usize>,
}

impl Drop for Launchpad {
    fn drop(&mut self) {
        // Soltar las celdas retenidas para poder colgarlas en el próximo panel.
        if let Ok(c) = self.grid.Children() {
            let _ = c.RemoveAll();
        }
        if self.compact {
            START_OPEN.store(false, Ordering::Relaxed);
        }
    }
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

/// Todas las apps del menú Inicio, ordenadas por nombre.
pub fn list_apps() -> Vec<App> {
    try_list_apps().unwrap_or_default()
}

fn try_list_apps() -> std::result::Result<Vec<App>, String> {
    let mut out = Vec::new();
    unsafe {
        let folder = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from("shell:AppsFolder"), None)
            .map_err(|e| format!("AppsFolder: {e}"))?;
        let en = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems)
            .map_err(|e| format!("enumerador AppsFolder: {e}"))?;
        loop {
            let mut items = [None];
            let mut n = 0u32;
            match en.Next(&mut items, Some(&mut n)) {
                Ok(()) if n == 0 => break,
                Ok(()) => {},
                Err(e) if e.code() == HRESULT(1) => break,
                Err(e) => return Err(format!("enumerando AppsFolder: {e}")),
            }
            let Some(item) = items[0].take() else { return Err("AppsFolder devolvió un elemento vacío".into()) };
            let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok().map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                s
            });
            let id = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok().map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                s
            });
            if let (Some(name), Some(id)) = (name, id) {
                if name.is_empty() || id.is_empty() {
                    continue;
                }
                if !is_program(&name, &id) {
                    continue;
                }
                out.push(App { name, path: format!("{}{}", crate::shell::APPS_FOLDER, id) });
            }
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.name == b.name && a.path == b.path);
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IndexView {
    Ready,
    Loading,
    Failed,
}

/// Sólo programas: fuera documentación, links web y utilidades de instalador que
/// AppsFolder mezcla con las apps (ayudas .chm, "Release Notes", "Uninstall …").
fn is_program(name: &str, id: &str) -> bool {
    let id_l = id.to_lowercase();
    // Links web fuera; otros protocolos son lanzadores de juegos (steam://, uplay://…).
    if ["http://", "https://", "file://"].iter().any(|p| id_l.starts_with(p)) {
        return false;
    }
    // Los ids con ruta (carpeta conocida + archivo) se juzgan por la extensión del destino.
    if id_l.contains('\\') {
        let ext = id_l.rsplit('.').next().unwrap_or("");
        const DOCS: [&str; 15] = ["chm", "hlp", "html", "htm", "url", "txt", "pdf", "rtf", "md", "ini", "log", "xml", "doc", "docx", "website"];
        if DOCS.contains(&ext) {
            return false;
        }
    }
    let n = name.to_lowercase();
    const NOISE: [&str; 14] = [
        "uninstall",
        "desinstalar",
        "documentation",
        "documentación",
        "release notes",
        "website",
        "on the web",
        "readme",
        "léame",
        "check for",
        "reset preferences",
        "module docs",
        "manuals",
        "install additional tools",
    ];
    !NOISE.iter().any(|w| n.contains(w))
}

impl Launchpad {
    const MARGIN: f32 = 24.0; // sombra alrededor del panel compacto
    const PANEL_W: f32 = 640.0;
    const PANEL_H: f32 = 660.0;
    const FOOT_H: f32 = 64.0;

    // Geometría (px de ventana) según el modo.
    fn cell_w(&self) -> f32 {
        if self.compact { 100.0 * self.s } else { 150.0 * self.s }
    }
    fn cell_h(&self) -> f32 {
        if self.compact { 96.0 * self.s } else { 150.0 * self.s }
    }
    fn icon_px(&self) -> f32 {
        if self.compact { 48.0 * self.s } else { 84.0 * self.s }
    }
    /// Y (en ventana) donde arranca la grilla.
    fn top(&self) -> f32 {
        if self.compact { self.oy + 100.0 * self.s } else { 150.0 * self.s }
    }
    /// Y (en ventana) donde termina el área visible de la grilla.
    fn view_bottom(&self) -> f32 {
        if self.compact { self.oy + self.ph - Self::FOOT_H * self.s } else { self.h }
    }
    fn cols(&self) -> usize {
        if self.compact {
            (((self.pw - 20.0 * self.s) / self.cell_w()).floor() as usize).max(3)
        } else {
            (((self.w - 160.0 * self.s) / self.cell_w()).floor() as usize).clamp(3, 10)
        }
    }

    /// Animaciones implícitas: cualquier cambio de Offset/Opacity/Scale se interpola solo.
    /// Devuelve (completa, sólo escala).
    fn make_implicit(gfx: &Gfx) -> Result<(ImplicitAnimationCollection, ImplicitAnimationCollection)> {
        let ms = |v: i64| windows::Foundation::TimeSpan { Duration: v * 10_000 };
        let vec3 = |target: &str, dur: i64| -> Result<Vector3KeyFrameAnimation> {
            let a = gfx.comp.CreateVector3KeyFrameAnimation()?;
            a.InsertExpressionKeyFrame(1.0, &HSTRING::from("this.FinalValue"))?;
            a.SetDuration(ms(dur))?;
            a.SetTarget(&HSTRING::from(target))?;
            Ok(a)
        };
        let full = gfx.comp.CreateImplicitAnimationCollection()?;
        full.Insert(&HSTRING::from("Offset"), &vec3("Offset", 110)?)?;
        full.Insert(&HSTRING::from("Scale"), &vec3("Scale", 140)?)?;
        let op = gfx.comp.CreateScalarKeyFrameAnimation()?;
        op.InsertExpressionKeyFrame(1.0, &HSTRING::from("this.FinalValue"))?;
        op.SetDuration(ms(130))?;
        op.SetTarget(&HSTRING::from("Opacity"))?;
        full.Insert(&HSTRING::from("Opacity"), &op)?;
        let scale = gfx.comp.CreateImplicitAnimationCollection()?;
        scale.Insert(&HSTRING::from("Scale"), &vec3("Scale", 140)?)?;
        Ok((full, scale))
    }

    /// `anchor = None`: pantalla completa (Launchpad). `Some(p)`: menú Inicio compacto
    /// apoyado sobre el punto `p` (arriba del botón Inicio del dock).
    pub fn new(gfx: Gfx, hwnd: HWND, fx: crate::config::IconGlass, anchor: Option<POINT>, pins: Vec<String>, index: Option<Arc<Index>>) -> Result<Launchpad> {
        let t0 = std::time::Instant::now();
        let compact = anchor.is_some();
        let mon = match anchor {
            Some(p) => crate::system::monitor_at(p).1,
            None => crate::system::primary_monitor(),
        };
        let s = mon.scale;
        let (win, ox, oy, pw, ph) = if let Some(p) = anchor {
            let m = Self::MARGIN * s;
            let (pw, ph) = (Self::PANEL_W * s, Self::PANEL_H * s);
            let (ww, wh) = ((pw + 2.0 * m) as i32, (ph + 2.0 * m) as i32);
            let wk = mon.work;
            let x = (p.x - ww / 2).clamp(mon.rect.left - m as i32, mon.rect.right - ww + m as i32);
            let y = (p.y - wh + m as i32).clamp(mon.rect.top - m as i32, wk.bottom.max(p.y) - wh + m as i32);
            (RECT { left: x, top: y, right: x + ww, bottom: y + wh }, m, m, pw, ph)
        } else {
            let r = mon.rect;
            (r, 0.0, 0.0, (r.right - r.left) as f32, (r.bottom - r.top) as f32)
        };
        let (w, h) = ((win.right - win.left) as f32, (win.bottom - win.top) as f32);
        unsafe {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), win.left, win.top, w as i32, h as i32, SWP_NOACTIVATE);
        }
        let target = gfx.target(hwnd)?;
        let root = gfx.container()?;
        target.SetRoot(&root)?;
        let dark = crate::system::system_dark();
        let accent = crate::system::accent_color().map(|(r, g, b)| color(255, r, g, b)).unwrap_or(color(255, 74, 163, 255));
        let style = if compact {
            GlassStyle { blur: 40.0, saturation: 1.7, tint: if dark { 0.34 } else { 0.28 }, dark, shadow: true, vertical: false, rim: 0.35, tree: false, tint_rgb: None }
        } else {
            GlassStyle { blur: 60.0, saturation: 1.6, tint: if dark { 0.30 } else { 0.25 }, dark, shadow: false, vertical: false, rim: 0.0, tree: false, tint_rgb: None }
        };
        let bg = Glass::new(&gfx, if compact { 20.0 * s } else { 0.0 }, s, style)?;
        bg.set_bounds(ox, oy, pw, ph);
        if compact {
            bg.set_light(0.3, 0.0);
        }
        root.Children()?.InsertAtTop(&bg.root)?;
        let search_line = gfx.container()?;
        // La grilla vive dentro de un viewport recortado (en el modo compacto no se sale del panel).
        let viewport = gfx.container()?;
        let grid = gfx.container()?;
        viewport.Children()?.InsertAtTop(&grid)?;
        let footer = gfx.container()?;
        root.Children()?.InsertAtTop(&search_line)?;
        root.Children()?.InsertAtTop(&viewport)?;
        root.Children()?.InsertAtTop(&footer)?;
        let (implicit, implicit_scale) = Self::make_implicit(&gfx)?;
        let hl = gfx.sprite()?;
        hl.SetOpacity(0.0)?;
        hl.SetImplicitAnimations(&implicit)?;
        let power_hl = gfx.sprite()?;
        power_hl.SetOpacity(0.0)?;
        power_hl.SetImplicitAnimations(&implicit)?;
        let index_view = if index.is_some() { IndexView::Ready } else { IndexView::Loading };
        let index = index.unwrap_or_else(empty_index);
        let t_list = t0.elapsed();
        if compact {
            START_OPEN.store(true, Ordering::Relaxed);
        }
        let mut lp = Launchpad {
            hwnd,
            loader: IconLoader::new(hwnd),
            gfx,
            _target: target,
            root,
            grid,
            viewport,
            footer,
            search_line,
            _bg: bg,
            shown: Vec::new(),
            npins: 0,
            index,
            index_view,
            suppress_retry_char: false,
            pins,
            attached: 0..0,
            requested: HashSet::new(),
            power: Vec::new(),
            query: String::new(),
            s,
            w,
            h,
            ox,
            oy,
            pw,
            ph,
            compact,
            dark,
            accent,
            scroll: Spring::new(0.0, 22.0, 1.0),
            content_h: 0.0,
            last_tick: std::time::Instant::now(),
            fx,
            hl,
            power_hl,
            implicit_scale,
            sel: None,
            power_hover: None,
        };
        lp.filter();
        if compact {
            let clip = lp.gfx.comp.CreateInsetClip()?;
            clip.SetLeftInset(ox)?;
            clip.SetRightInset(w - ox - pw)?;
            clip.SetTopInset(lp.top() - 8.0 * s)?;
            clip.SetBottomInset(h - lp.view_bottom())?;
            lp.viewport.SetClip(&clip)?;
            lp.viewport.SetSize(v2(w, h))?;
            lp.build_footer()?;
        }
        lp.build_search()?;
        lp.build_grid()?;
        crate::log(&format!("apps: índice {:?}, panel {:?} ({} apps, {} celdas colgadas)", t_list, t0.elapsed(), lp.shown.len(), lp.attached.len()));
        // Aparición: fade + leve zoom (el compacto además sube un poco desde el dock).
        let anim = lp.gfx.comp.CreateScalarKeyFrameAnimation()?;
        anim.InsertKeyFrame(0.0, 0.0)?;
        anim.InsertKeyFrame(1.0, 1.0)?;
        anim.SetDuration(windows::Foundation::TimeSpan { Duration: if compact { 1_100_000 } else { 1_800_000 } })?;
        lp.root.StartAnimation(&HSTRING::from("Opacity"), &anim)?;
        if compact {
            let slide = lp.gfx.comp.CreateVector3KeyFrameAnimation()?;
            slide.InsertKeyFrame(0.0, v3(0.0, 14.0 * s))?;
            slide.InsertKeyFrame(1.0, v3(0.0, 0.0))?;
            slide.SetDuration(windows::Foundation::TimeSpan { Duration: 1_500_000 })?;
            lp.root.StartAnimation(&HSTRING::from("Offset"), &slide)?;
        } else {
            let _ = lp.grid.SetCenterPoint(Vector3 { X: w / 2.0, Y: h / 2.0, Z: 0.0 });
            let zoom = lp.gfx.comp.CreateVector3KeyFrameAnimation()?;
            zoom.InsertKeyFrame(0.0, Vector3 { X: 1.06, Y: 1.06, Z: 1.0 })?;
            zoom.InsertKeyFrame(1.0, Vector3 { X: 1.0, Y: 1.0, Z: 1.0 })?;
            zoom.SetDuration(windows::Foundation::TimeSpan { Duration: 2_200_000 })?;
            lp.grid.StartAnimation(&HSTRING::from("Scale"), &zoom)?;
        }
        Ok(lp)
    }

    fn fg(&self) -> windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
        if self.dark { rgba(1.0, 1.0, 1.0, 0.95) } else { rgba(0.05, 0.05, 0.08, 0.92) }
    }

    fn soft(&self, a: u8) -> windows::UI::Color {
        if self.dark { color(a, 255, 255, 255) } else { color(a, 0, 0, 0) }
    }

    fn rounded(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: windows::UI::Color) -> Result<SpriteVisual> {
        let sp = self.gfx.sprite()?;
        sp.SetBrush(&self.gfx.color_brush(c)?)?;
        sp.SetSize(v2(w, h))?;
        sp.SetOffset(v3(x, y))?;
        sp.SetClip(&self.gfx.comp.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, w, h, v2(r, r), v2(r, r), v2(r, r), v2(r, r))?)?;
        Ok(sp)
    }

    fn pill(&self, x: f32, y: f32, w: f32, h: f32, c: windows::UI::Color) -> Result<SpriteVisual> {
        self.rounded(x, y, w, h, h / 2.0, c)
    }

    fn text(&self, parent: &ContainerVisual, t: &str, font: &str, px: f32, weight: DWRITE_FONT_WEIGHT, c: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F, max_w: f32, x: f32, y: f32) -> Result<(f32, f32)> {
        let (surf, tw, th) = self.gfx.text_surface_font(t, font, px, weight, c, max_w)?;
        let sp = self.gfx.sprite()?;
        sp.SetBrush(&self.gfx.surface_brush(&surf)?)?;
        sp.SetSize(v2(tw, th))?;
        sp.SetOffset(v3(x.round(), y.round()))?;
        parent.Children()?.InsertAtTop(&sp)?;
        Ok((tw, th))
    }

    fn build_search(&mut self) -> Result<()> {
        let s = self.s;
        let c = self.search_line.clone();
        c.Children()?.RemoveAll()?;
        let (bw, bh) = if self.compact { (self.pw - 48.0 * s, 40.0 * s) } else { (440.0 * s, 44.0 * s) };
        let x = self.ox + (self.pw - bw) / 2.0;
        let y = if self.compact { self.oy + 22.0 * s } else { 56.0 * s };
        // Anillo de foco con el color de acento (el campo siempre tiene el foco).
        let ring = 1.5 * s;
        let a = self.accent;
        c.Children()?.InsertAtTop(&self.pill(x - ring, y - ring, bw + 2.0 * ring, bh + 2.0 * ring, color(if self.dark { 190 } else { 160 }, a.R, a.G, a.B))?)?;
        c.Children()?.InsertAtTop(&self.pill(x, y, bw, bh, if self.dark { color(235, 32, 34, 40) } else { color(235, 250, 250, 252) })?)?;
        let fg = self.fg();
        let dim = rgba(fg.r, fg.g, fg.b, 0.55);
        // Lupa: glifo de Segoe Fluent Icons (no emoji).
        let gpx = 15.0 * s;
        let (surf, gw, gh) = self.gfx.text_surface_font("\u{E721}", "Segoe Fluent Icons", gpx, DWRITE_FONT_WEIGHT_NORMAL, dim, 30.0 * s)?;
        let text_x = if self.compact { x + 16.0 * s } else { x + 18.0 * s };
        let gsp = self.gfx.sprite()?;
        gsp.SetBrush(&self.gfx.surface_brush(&surf)?)?;
        gsp.SetSize(v2(gw, gh))?;
        gsp.SetOffset(v3(text_x.round(), (y + (bh - gh) / 2.0).round()))?;
        c.Children()?.InsertAtTop(&gsp)?;
        let tx = text_x + gw + 10.0 * s;
        let px = if self.compact { 14.5 } else { 16.0 } * s;
        let (t, col) = if self.query.is_empty() { ("Buscar apps", dim) } else { (self.query.as_str(), fg) };
        let (surf, tw, th) = self.gfx.text_surface(t, px, DWRITE_FONT_WEIGHT_NORMAL, col, bw - (tx - x) - 20.0 * s)?;
        let sp = self.gfx.sprite()?;
        sp.SetBrush(&self.gfx.surface_brush(&surf)?)?;
        sp.SetSize(v2(tw, th))?;
        sp.SetOffset(v3(tx.round(), (y + (bh - th) / 2.0).round()))?;
        c.Children()?.InsertAtTop(&sp)?;
        // Cursor que titila (animación del compositor en bucle, sin timers).
        let caret_x = if self.query.is_empty() { tx } else { tx + tw - 1.0 };
        let ch = px * 1.25;
        let caret = self.rounded(caret_x.round(), (y + (bh - ch) / 2.0).round(), (1.5 * s).max(1.0), ch, 0.0, color(230, a.R, a.G, a.B))?;
        let blink = self.gfx.comp.CreateScalarKeyFrameAnimation()?;
        blink.InsertKeyFrame(0.0, 1.0)?;
        blink.InsertKeyFrame(0.5, 1.0)?;
        blink.InsertKeyFrame(0.55, 0.0)?;
        blink.InsertKeyFrame(0.95, 0.0)?;
        blink.InsertKeyFrame(1.0, 1.0)?;
        blink.SetDuration(windows::Foundation::TimeSpan { Duration: 10_600_000 })?;
        blink.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        caret.StartAnimation(&HSTRING::from("Opacity"), &blink)?;
        c.Children()?.InsertAtTop(&caret)?;
        let fs = rgba(fg.r, fg.g, fg.b, 0.7);
        let title = if !self.query.is_empty() {
            match self.shown.len() {
                0 => "Sin resultados".to_string(),
                1 => "1 resultado".to_string(),
                n => format!("{n} resultados"),
            }
        } else if self.npins > 0 {
            "Anclados y todas las apps".to_string()
        } else {
            "Todas las apps".to_string()
        };
        if self.compact {
            self.text(&c, &title, "Segoe UI Variable Text", 12.5 * s, DWRITE_FONT_WEIGHT_SEMI_BOLD, fs, bw, x + 6.0 * s, y + bh + 12.0 * s)?;
        } else if !self.query.is_empty() {
            let (surf, tw, th) = self.gfx.text_surface(&title, 13.0 * s, DWRITE_FONT_WEIGHT_SEMI_BOLD, fs, bw)?;
            let sp = self.gfx.sprite()?;
            sp.SetBrush(&self.gfx.surface_brush(&surf)?)?;
            sp.SetSize(v2(tw, th))?;
            sp.SetOffset(v3((x + (bw - tw) / 2.0).round(), (y + bh + 14.0 * s).round()))?;
            c.Children()?.InsertAtTop(&sp)?;
        }
        Ok(())
    }

    fn build_footer(&mut self) -> Result<()> {
        let s = self.s;
        let c = self.footer.clone();
        c.Children()?.RemoveAll()?;
        self.power.clear();
        let fh = Self::FOOT_H * s;
        let y0 = self.oy + self.ph - fh;
        // Franja algo más densa, como el pie del Inicio de Win11.
        let band = self.gfx.sprite()?;
        band.SetBrush(&self.gfx.color_brush(self.soft(if self.dark { 14 } else { 12 }))?)?;
        band.SetSize(v2(self.pw, fh))?;
        band.SetOffset(v3(self.ox, y0))?;
        let r = 20.0 * s;
        band.SetClip(&self.gfx.comp.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, self.pw, fh, v2(0.0, 0.0), v2(0.0, 0.0), v2(r, r), v2(r, r))?)?;
        c.Children()?.InsertAtTop(&band)?;
        let line = self.gfx.sprite()?;
        line.SetBrush(&self.gfx.color_brush(self.soft(if self.dark { 28 } else { 22 }))?)?;
        line.SetSize(v2(self.pw, s.max(1.0)))?;
        line.SetOffset(v3(self.ox, y0))?;
        c.Children()?.InsertAtTop(&line)?;
        // Usuario
        let fg = self.fg();
        let user = crate::system::user_name();
        let av = 32.0 * s;
        let ax = self.ox + 24.0 * s;
        let ay = y0 + (fh - av) / 2.0;
        c.Children()?.InsertAtTop(&self.pill(ax, ay, av, av, self.soft(if self.dark { 40 } else { 30 }))?)?;
        let initial: String = user.chars().next().map(|ch| ch.to_uppercase().collect()).unwrap_or_default();
        let (surf, iw, ih) = self.gfx.text_surface(&initial, 15.0 * s, DWRITE_FONT_WEIGHT_SEMI_BOLD, fg, av)?;
        let isp = self.gfx.sprite()?;
        isp.SetBrush(&self.gfx.surface_brush(&surf)?)?;
        isp.SetSize(v2(iw, ih))?;
        isp.SetOffset(v3((ax + (av - iw) / 2.0).round(), (ay + (av - ih) / 2.0).round()))?;
        c.Children()?.InsertAtTop(&isp)?;
        let (surf, uw, uh) = self.gfx.text_surface(&user, 13.0 * s, DWRITE_FONT_WEIGHT_NORMAL, fg, 220.0 * s)?;
        let usp = self.gfx.sprite()?;
        usp.SetBrush(&self.gfx.surface_brush(&surf)?)?;
        usp.SetSize(v2(uw, uh))?;
        usp.SetOffset(v3((ax + av + 12.0 * s).round(), (y0 + (fh - uh) / 2.0).round()))?;
        c.Children()?.InsertAtTop(&usp)?;
        // Energía: bloquear, suspender, reiniciar, apagar (glifos de Segoe Fluent Icons).
        let b = 36.0 * s;
        let gap = 6.0 * s;
        let buttons = [(Power::Lock, "\u{E72E}"), (Power::Sleep, "\u{E708}"), (Power::Restart, "\u{E777}"), (Power::Shutdown, "\u{E7E8}")];
        let mut bx = self.ox + self.pw - 24.0 * s - buttons.len() as f32 * b - (buttons.len() - 1) as f32 * gap;
        let by = y0 + (fh - b) / 2.0;
        // Resaltado de botón (debajo de los glifos).
        self.power_hl.SetBrush(&self.gfx.color_brush(self.soft(if self.dark { 46 } else { 30 }))?)?;
        self.power_hl.SetSize(v2(b, b))?;
        self.power_hl.SetClip(&self.gfx.comp.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, b, b, v2(b / 2.0, b / 2.0), v2(b / 2.0, b / 2.0), v2(b / 2.0, b / 2.0), v2(b / 2.0, b / 2.0))?)?;
        self.power_hl.SetOffset(v3(bx, by))?;
        for (p, glyph) in buttons {
            c.Children()?.InsertAtTop(&self.pill(bx, by, b, b, self.soft(if self.dark { 16 } else { 12 }))?)?;
            if p == Power::Lock {
                c.Children()?.InsertAtTop(&self.power_hl)?;
            }
            let (surf, gw, gh) = self.gfx.text_surface_font(glyph, "Segoe Fluent Icons", 15.0 * s, DWRITE_FONT_WEIGHT_NORMAL, fg, b)?;
            let gsp = self.gfx.sprite()?;
            gsp.SetBrush(&self.gfx.surface_brush(&surf)?)?;
            gsp.SetSize(v2(gw, gh))?;
            gsp.SetOffset(v3((bx + (b - gw) / 2.0).round(), (by + (b - gh) / 2.0).round()))?;
            c.Children()?.InsertAtTop(&gsp)?;
            self.power.push((bx, by, b, p));
            bx += b + gap;
        }
        Ok(())
    }

    fn filter(&mut self) {
        self.npins = 0;
        if self.query.trim().is_empty() {
            // Anclados primero (en su orden), después todas las demás (ya en orden A-Z).
            let ix = &self.index;
            let pinned: Vec<usize> = self.pins.iter().filter_map(|p| ix.by_path.get(&p.to_lowercase()).map(|&i| i as usize)).collect();
            let mut is_pin = vec![false; ix.apps.len()];
            for &i in &pinned {
                is_pin[i] = true;
            }
            self.npins = pinned.len();
            self.shown = pinned;
            self.shown.extend((0..ix.apps.len()).filter(|&i| !is_pin[i]));
            self.sel = None;
        } else {
            let mut s = self.index.searcher.lock().unwrap_or_else(|e| e.into_inner());
            self.shown = s.search(&self.query).iter().map(|&i| i as usize).collect();
            // Con búsqueda, el primer resultado queda seleccionado (Enter lo abre).
            self.sel = (!self.shown.is_empty()).then_some(0);
        }
    }

    fn cell_origin(&self, k: usize) -> (f32, f32) {
        let cols = self.cols();
        let (cw, ch) = (self.cell_w(), self.cell_h());
        let total_w = cols as f32 * cw;
        let x0 = self.ox + (self.pw - total_w) / 2.0;
        (x0 + (k % cols) as f32 * cw, self.top() + (k / cols) as f32 * ch)
    }

    /// Celda retenida de la app `ai` (la crea la primera vez que se ve).
    fn cell(&mut self, ai: usize) -> Result<CellVis> {
        let s = self.s;
        let tile = self.icon_px().ceil();
        let path = self.index.apps[ai].path.clone();
        let key = format!("{path}@{}@{}", tile as i32, self.dark as u8);
        if let Some(c) = CELLS.with(|m| m.borrow().get(&key).cloned()) {
            return Ok(c);
        }
        let (cw, ch) = (self.cell_w(), self.cell_h());
        let r = 12.0 * s;
        let root = self.gfx.container()?;
        root.SetSize(v2(cw, ch))?;
        root.SetCenterPoint(Vector3 { X: cw / 2.0, Y: ch * 0.4, Z: 0.0 })?;
        root.SetImplicitAnimations(&self.implicit_scale)?;
        // Fondo suave de anclado (visible sólo cuando corresponde).
        let pin_bg = self.rounded(3.0 * s, 3.0 * s, cw - 6.0 * s, ch - 6.0 * s, r, self.soft(if self.dark { 12 } else { 10 }))?;
        pin_bg.SetIsVisible(false)?;
        root.Children()?.InsertAtTop(&pin_bg)?;
        let icon_y = if self.compact { 12.0 * s } else { 10.0 * s };
        let icon = self.gfx.sprite()?;
        icon.SetSize(v2(tile, tile))?;
        icon.SetOffset(v3(((cw - tile) / 2.0).round(), icon_y))?;
        let shine = self.gfx.sprite()?;
        shine.SetSize(v2(tile, tile))?;
        shine.SetOffset(v3(((cw - tile) / 2.0).round(), icon_y))?;
        root.Children()?.InsertAtTop(&icon)?;
        root.Children()?.InsertAtTop(&shine)?;
        if let Some((c, sh)) = ARTS.with(|a| a.borrow().get(&format!("{path}@{}", tile as i32)).cloned()) {
            icon.SetBrush(&self.gfx.surface_brush(&c)?)?;
            shine.SetBrush(&self.gfx.surface_brush(&sh)?)?;
        }
        let label_px = if self.compact { 11.5 } else { 12.0 } * s;
        let (surf, tw, th) = self.gfx.text_surface(&self.index.apps[ai].name, label_px, DWRITE_FONT_WEIGHT_NORMAL, self.fg(), cw - 12.0 * s)?;
        let label = self.gfx.sprite()?;
        label.SetBrush(&self.gfx.surface_brush(&surf)?)?;
        label.SetSize(v2(tw, th))?;
        label.SetOffset(v3(((cw - tw) / 2.0).round(), (icon_y + 8.0 * s + tile).round()))?;
        root.Children()?.InsertAtTop(&label)?;
        let c = CellVis { root, icon, shine, pin_bg };
        CELLS.with(|m| m.borrow_mut().insert(key, c.clone()));
        Ok(c)
    }

    /// Reacomoda la grilla tras filtrar: tamaño del contenido, scroll arriba, celdas visibles.
    fn build_grid(&mut self) -> Result<()> {
        let s = self.s;
        let (cw, ch) = (self.cell_w(), self.cell_h());
        let r = 12.0 * s;
        self.hl.SetBrush(&self.gfx.color_brush(self.soft(if self.dark { 30 } else { 20 }))?)?;
        self.hl.SetSize(v2(cw - 6.0 * s, ch - 6.0 * s))?;
        self.hl.SetClip(&self.gfx.comp.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, cw - 6.0 * s, ch - 6.0 * s, v2(r, r), v2(r, r), v2(r, r), v2(r, r))?)?;
        let rows = self.shown.len().div_ceil(self.cols());
        self.content_h = rows as f32 * ch + 24.0 * s;
        self.scroll.snap(0.0);
        self.scroll.target = 0.0;
        let _ = self.grid.SetOffset(v3(0.0, 0.0));
        let _ = self.hl.SetOpacity(0.0);
        self.attached = usize::MAX..usize::MAX; // forzar reacomodo
        self.update_visible()?;
        if self.index_view != IndexView::Ready {
            let label = match self.index_view {
                IndexView::Loading => "Cargando apps…",
                IndexView::Failed => "No se pudieron cargar las apps. Presiona R para reintentar.",
                IndexView::Ready => unreachable!(),
            };
            let fg = self.fg();
            let dim = rgba(fg.r, fg.g, fg.b, 0.72);
            let max_w = (self.pw - 64.0 * self.s).max(80.0);
            let (surf, tw, th) = self.gfx.text_surface(label, 15.0 * self.s, DWRITE_FONT_WEIGHT_NORMAL, dim, max_w)?;
            let status = self.gfx.sprite()?;
            status.SetBrush(&self.gfx.surface_brush(&surf)?)?;
            status.SetSize(v2(tw, th))?;
            status.SetOffset(v3((self.ox + (self.pw - tw) / 2.0).round(), (self.top() + (self.view_bottom() - self.top() - th) / 2.0).round()))?;
            self.grid.Children()?.InsertAtTop(&status)?;
        }
        let sel = self.sel.take();
        self.set_sel(sel);
        Ok(())
    }

    /// Cuelga del árbol sólo las celdas de las filas visibles (más una de margen).
    /// Sólo trabaja cuando el scroll cruza el borde de una fila.
    fn update_visible(&mut self) -> Result<()> {
        let cols = self.cols();
        let ch = self.cell_h();
        let view_h = self.view_bottom() - self.top();
        let first_row = ((self.scroll.value / ch).floor().max(0.0) as usize).saturating_sub(1);
        let last_row = ((self.scroll.value + view_h) / ch).ceil() as usize + 1;
        let range = (first_row * cols).min(self.shown.len())..(last_row * cols).min(self.shown.len());
        if range == self.attached {
            return Ok(());
        }
        let kids = self.grid.Children()?;
        kids.RemoveAll()?;
        kids.InsertAtBottom(&self.hl)?;
        for k in range.clone() {
            let ai = self.shown[k];
            let c = self.cell(ai)?;
            let (x, y) = self.cell_origin(k);
            c.root.SetOffset(v3(x.round(), y.round()))?;
            c.pin_bg.SetIsVisible(k < self.npins)?;
            c.root.SetScale(if self.sel == Some(k) { Vector3 { X: 1.07, Y: 1.07, Z: 1.0 } } else { Vector3 { X: 1.0, Y: 1.0, Z: 1.0 } })?;
            kids.InsertAtTop(&c.root)?;
            let path = &self.index.apps[ai].path;
            let tile = self.icon_px().ceil() as i32;
            if !ARTS.with(|a| a.borrow().contains_key(&format!("{path}@{tile}"))) && self.requested.insert(path.clone()) {
                self.loader.request(path.clone(), vec![path.clone()], None, self.fx.clone());
            }
        }
        self.attached = range;
        Ok(())
    }

    /// Visual retenido de la celda `k` si ya existe (sin crearlo).
    fn cell_root(&self, k: usize) -> Option<ContainerVisual> {
        let ai = *self.shown.get(k)?;
        let key = format!("{}@{}@{}", self.index.apps[ai].path, self.icon_px().ceil() as i32, self.dark as u8);
        CELLS.with(|m| m.borrow().get(&key).map(|c| c.root.clone()))
    }

    fn max_scroll(&self) -> f32 {
        (self.content_h - (self.view_bottom() - self.top())).max(0.0)
    }

    /// Mueve el resaltado a la celda `k` (índice de `shown`) y agranda apenas su ícono.
    fn set_sel(&mut self, k: Option<usize>) {
        let k = k.filter(|&k| k < self.shown.len());
        if self.sel == k {
            return;
        }
        if let Some(old) = self.sel.and_then(|o| self.cell_root(o)) {
            let _ = old.SetScale(Vector3 { X: 1.0, Y: 1.0, Z: 1.0 });
        }
        self.sel = k;
        match k {
            Some(k) => {
                let (x, y) = self.cell_origin(k);
                let s = self.s;
                let _ = self.hl.SetOffset(v3((x + 3.0 * s).round(), (y + 3.0 * s).round()));
                let _ = self.hl.SetOpacity(1.0);
                if let Some(c) = self.cell_root(k) {
                    let _ = c.SetScale(Vector3 { X: 1.07, Y: 1.07, Z: 1.0 });
                }
            }
            None => {
                let _ = self.hl.SetOpacity(0.0);
            }
        }
    }

    /// Celda bajo un punto de la ventana (cálculo directo, sin recorrer celdas).
    fn cell_at(&self, x: f32, y: f32) -> Option<usize> {
        if y < self.top() - 8.0 * self.s || y >= self.view_bottom() || (self.compact && !self.inside(x, y)) {
            return None;
        }
        let cols = self.cols();
        let (cw, ch) = (self.cell_w(), self.cell_h());
        let x0 = self.ox + (self.pw - cols as f32 * cw) / 2.0;
        let (fx, fy) = ((x - x0) / cw, (y + self.scroll.value - self.top()) / ch);
        if fx < 0.0 || fy < 0.0 || fx >= cols as f32 {
            return None;
        }
        let k = fy as usize * cols + fx as usize;
        (k < self.shown.len()).then_some(k)
    }

    /// Mouse sobre el panel: resaltado de celda o de botón de energía.
    pub fn on_move(&mut self, x: f32, y: f32) {
        // Fuera de las celdas se apaga el resaltado, salvo con búsqueda (queda el primer resultado).
        match self.cell_at(x, y) {
            Some(k) => self.set_sel(Some(k)),
            None if self.query.is_empty() => self.set_sel(None),
            None => {}
        }
        let ph = self.power.iter().position(|(bx, by, b, _)| x >= *bx && x < bx + b && y >= *by && y < by + b);
        if ph != self.power_hover {
            self.power_hover = ph;
            if let Some(i) = ph {
                let (bx, by, _, _) = self.power[i];
                let _ = self.power_hl.SetOffset(v3(bx, by));
                let _ = self.power_hl.SetOpacity(1.0);
            } else {
                let _ = self.power_hl.SetOpacity(0.0);
            }
        }
    }

    pub fn on_leave(&mut self) {
        if self.query.is_empty() {
            self.set_sel(None);
        }
        self.power_hover = None;
        let _ = self.power_hl.SetOpacity(0.0);
    }

    /// Flechas: mueve la selección por la grilla y desplaza para que quede visible.
    pub fn on_arrow(&mut self, vk: u16) {
        let n = self.shown.len();
        if n == 0 {
            return;
        }
        let cols = self.cols() as isize;
        let cur = self.sel.map(|k| k as isize);
        let next = match (vk, cur) {
            (_, None) => 0,
            (0x25, Some(k)) => k - 1,    // izquierda
            (0x27, Some(k)) => k + 1,    // derecha
            (0x26, Some(k)) => k - cols, // arriba
            (0x28, Some(k)) => k + cols, // abajo
            (_, Some(k)) => k,
        };
        let next = next.clamp(0, n as isize - 1) as usize;
        self.set_sel(Some(next));
        let (_, y) = self.cell_origin(next);
        let ch = self.cell_h();
        let view_h = self.view_bottom() - self.top();
        let rel = y - self.top();
        if rel < self.scroll.target {
            self.scroll.target = rel;
        } else if rel + ch > self.scroll.target + view_h {
            self.scroll.target = (rel + ch - view_h).min(self.max_scroll());
        }
        self.kick_scroll();
    }

    /// Íconos cargados en el hilo de fondo.
    pub fn on_icons(&mut self) {
        let size = self.icon_px().ceil() as i32;
        while let Ok(l) = self.loader.rx.try_recv() {
            let Some(ly) = l.layers else { continue };
            let (Ok(c), Ok(sh)) = (self.gfx.icon_surface(&ly.color, ICON_PX, ICON_PX, size), self.gfx.icon_surface(&ly.shine, ICON_PX, ICON_PX, size)) else { continue };
            let key = format!("{}@{size}@{}", l.key, self.dark as u8);
            if let Some(cell) = CELLS.with(|m| m.borrow().get(&key).cloned()) {
                if let (Ok(b1), Ok(b2)) = (self.gfx.surface_brush(&c), self.gfx.surface_brush(&sh)) {
                    let _ = cell.icon.SetBrush(&b1);
                    let _ = cell.shine.SetBrush(&b2);
                }
            }
            ARTS.with(|a| a.borrow_mut().insert(format!("{}@{size}", l.key), (c, sh)));
        }
    }

    /// Integra el índice publicado por el worker conservando la búsqueda tipeada.
    pub fn on_index_ready(&mut self) {
        if let Some(ix) = INDEX.lock().ok().and_then(|g| g.clone()) {
            self.index = ix;
            self.index_view = IndexView::Ready;
            self.requested.clear();
        } else if INDEX_FAILED.load(Ordering::Acquire) {
            self.index_view = IndexView::Failed;
        } else {
            return;
        }
        self.filter();
        let _ = self.build_search();
        let _ = self.build_grid();
    }

    pub fn retry_index(&mut self) -> bool {
        if self.index_view != IndexView::Failed {
            return false;
        }
        self.index_view = IndexView::Loading;
        self.suppress_retry_char = true;
        let _ = self.build_grid();
        true
    }

    fn rebuild(&mut self) {
        self.filter();
        let _ = self.build_search();
        let _ = self.build_grid();
    }

    pub fn on_char(&mut self, ch: char) {
        if self.suppress_retry_char {
            self.suppress_retry_char = false;
            if ch.eq_ignore_ascii_case(&'r') {
                return;
            }
        }
        if ch.is_control() {
            return;
        }
        self.query.push(ch);
        self.rebuild();
    }

    pub fn on_backspace(&mut self) {
        if self.query.pop().is_some() {
            self.rebuild();
        }
    }

    /// Esc: primero borra la búsqueda; si ya estaba vacía, devuelve true (cerrar).
    pub fn on_escape(&mut self) -> bool {
        if self.query.is_empty() {
            return true;
        }
        self.query.clear();
        self.rebuild();
        false
    }

    pub fn is_compact(&self) -> bool {
        self.compact
    }

    pub fn is_pinned(&self, path: &str) -> bool {
        self.pins.iter().any(|p| p.eq_ignore_ascii_case(path))
    }

    /// Cambia los anclados de Inicio y redibuja (la persistencia la hace main).
    pub fn set_pins(&mut self, pins: Vec<String>) {
        self.pins = pins;
        self.rebuild();
    }

    /// La app seleccionada (flechas / mouse) o, si no hay, la primera.
    pub fn selected(&self) -> Option<App> {
        let k = self.sel.unwrap_or(0);
        self.shown.get(k).map(|&i| self.index.apps[i].clone())
    }

    /// ¿El punto (coords de ventana) está dentro del panel? (siempre true a pantalla completa)
    pub fn inside(&self, x: f32, y: f32) -> bool {
        x >= self.ox && x < self.ox + self.pw && y >= self.oy && y < self.oy + self.ph
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<App> {
        self.cell_at(x, y).map(|k| self.index.apps[self.shown[k]].clone())
    }

    pub fn hit_power(&self, x: f32, y: f32) -> Option<Power> {
        self.power.iter().find(|(bx, by, b, _)| x >= *bx && x < bx + b && y >= *by && y < by + b).map(|p| p.3)
    }

    fn kick_scroll(&mut self) {
        self.last_tick = std::time::Instant::now();
        unsafe {
            SetTimer(Some(self.hwnd), T_ANIM, 8, None);
        }
    }

    pub fn on_wheel(&mut self, delta: i16) {
        let step = if self.compact { 96.0 } else { 120.0 } * self.s;
        self.scroll.target = (self.scroll.target - delta as f32 / 120.0 * step).clamp(0.0, self.max_scroll());
        self.kick_scroll();
    }

    pub fn anim_tick(&mut self) {
        let dt = self.last_tick.elapsed().as_secs_f32().min(0.05);
        self.last_tick = std::time::Instant::now();
        let moving = self.scroll.step(dt);
        let _ = self.grid.SetOffset(v3(0.0, -self.scroll.value.round()));
        let _ = self.update_visible();
        if !moving {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_ANIM);
            }
        }
    }

    pub fn dump(&self) -> String {
        let (cw, ch) = (self.cell_w(), self.cell_h());
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut wr);
        }
        let (wx, wy) = (wr.left as f32, wr.top as f32);
        let cells: Vec<String> = self
            .shown
            .iter()
            .enumerate()
            .take(60)
            .map(|(k, &ai)| {
                let (x, y) = self.cell_origin(k);
                format!("{{\"name\":{:?},\"x\":{},\"y\":{}}}", self.index.apps[ai].name, wx + x + cw / 2.0, wy + y - self.scroll.value + ch * 0.35)
            })
            .collect();
        let power: Vec<String> = self.power.iter().map(|(x, y, b, p)| format!("{{\"power\":\"{:?}\",\"x\":{},\"y\":{}}}", p, wx + x + b / 2.0, wy + y + b / 2.0)).collect();
        format!(
            "{{\"compact\":{},\"apps\":{},\"shown\":{},\"query\":{:?},\"sel\":{},\"power_hover\":{},\"panel\":[{},{},{},{}],\"cells\":[{}],\"power\":[{}]}}",
            self.compact,
            self.index.apps.len(),
            self.shown.len(),
            self.query,
            self.sel.map(|k| k as i64).unwrap_or(-1),
            self.power_hover.map(|k| k as i64).unwrap_or(-1),
            self.ox,
            self.oy,
            self.pw,
            self.ph,
            cells.join(","),
            power.join(",")
        )
    }
}
