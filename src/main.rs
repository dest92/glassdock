#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! GlassDock — dock liviano con estética liquid glass para Windows 11.

mod anim;
mod config;
mod dock;
mod dragdrop;
mod gfx;
mod glyphs;
mod iconfx;
mod iconcache;
mod launcher;
mod launchpad;
mod media;
mod menu;
mod icons;
mod preview;
mod shell;
mod settings;
mod stack;
mod sysinfo;
mod search;
mod system;
mod zorder;
#[cfg(test)]
mod tests;

use config::{AutoHide, Edge, IconStyle};
use dock::{Action, Dock};
use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Storage::FileSystem::{FILE_NOTIFY_CHANGE_LAST_WRITE, FindFirstChangeNotificationW, FindNextChangeNotification};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{IDropTarget, OleInitialize, RegisterDragDrop, RevokeDragDrop};
use windows::Win32::System::Threading::{CreateMutexW, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{HSTRING, PCWSTR, w};

thread_local! {
    static DOCK: RefCell<Option<Dock>> = const { RefCell::new(None) };
    static SETTINGS: RefCell<Option<settings::Settings>> = const { RefCell::new(None) };
    static LAUNCHPAD: RefCell<Option<launchpad::Launchpad>> = const { RefCell::new(None) };
}

fn with_launchpad<R>(f: impl FnOnce(&mut launchpad::Launchpad) -> R) -> Option<R> {
    LAUNCHPAD.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn launchpad_dump() {
    if std::env::var_os("GLASSDOCK_DEBUG").is_some() {
        if let Some(j) = with_launchpad(|l| l.dump()) {
            let _ = std::fs::write(config::dir().join("launchpad.json"), j);
        }
    }
}

pub fn open_launchpad() {
    open_apps(false);
}

/// Menú Inicio propio: panel compacto sobre el botón Inicio.
pub fn open_start_menu() {
    open_apps(true);
}

thread_local! {
    /// Cuándo se cerró el panel por perder el foco: el mismo click en Inicio que lo
    /// cerró no tiene que volver a abrirlo.
    static APPS_CLOSED_AT: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

fn open_apps(compact: bool) {
    if let Some((h, was_compact)) = with_launchpad(|l| (l.hwnd, l.is_compact())) {
        close_launchpad(h);
        if was_compact == compact {
            return;
        }
    }
    if compact && APPS_CLOSED_AT.with(|c| c.get()).is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(300)) {
        return;
    }
    let Some((gfx, fx, anchor, pins)) = DOCK.with(|d| {
        d.try_borrow().ok().and_then(|g| {
            g.as_ref().map(|d| {
                let start = d.items.iter().position(|i| i.kind == dock::ItemKind::Start);
                let anchor = compact.then(|| start.map(|i| d.item_anchor(i)).unwrap_or_else(|| d.item_anchor(0)));
                (d.gfx.clone(), d.cfg.icons.clone(), anchor, d.cfg.start_pins.clone())
            })
        })
    }) else {
        return;
    };
    let hwnd = unsafe {
        let Ok(h) = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("GlassDockLaunchpad"),
            w!("GlassDock Apps"),
            WS_POPUP,
            0,
            0,
            100,
            100,
            Some(dock_hwnd()),
            None,
            Some(GetModuleHandleW(None).unwrap().into()),
            None,
        ) else {
            return;
        };
        let on: i32 = 1;
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(17), &on as *const _ as _, 4);
        h
    };
    let index = launchpad::index_for_open(hwnd);
    match launchpad::Launchpad::new(gfx, hwnd, fx, anchor, pins, index) {
        Ok(l) => {
            LAUNCHPAD.with(|c| *c.borrow_mut() = Some(l));
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            zorder::bring_to_front(hwnd);
            unsafe {
                SetTimer(Some(hwnd), T_FRONT_RETRY, 120, None);
                SetTimer(Some(hwnd), T_FRONT_LAST, 400, None);
            }
            with_dock(|d| {
                d.menu_open = true;
                d.update_autohide(true);
            });
            launchpad_dump();
        }
        Err(e) => {
            log(&format!("launchpad: {e}"));
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

/// Click derecho en el botón Inicio: accesos de Windows y el ícono del botón.
fn start_context_menu() {
    use menu::Entry;
    let Some((logo, custom)) = with_dock(|d| {
        let custom = d.cfg.icons.overrides.keys().any(|k| k.eq_ignore_ascii_case(dock::START_PATH));
        (d.cfg.start_logo.to_lowercase(), custom)
    }) else {
        return;
    };
    let e = vec![
        Entry::item(1, "Abrir el Inicio de Windows"),
        Entry::item(2, "Opciones avanzadas (Win+X)"),
        Entry::item(3, "Buscar en Windows"),
        Entry::Separator,
        Entry::Header("Ícono del botón".into()),
        Entry::Item { id: 10, label: "GlassDock".into(), checked: !custom && logo != "windows", enabled: true },
        Entry::Item { id: 11, label: "Windows".into(), checked: !custom && logo == "windows", enabled: true },
        Entry::Item { id: 12, label: "Imagen propia…".into(), checked: custom, enabled: true },
    ];
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LWIN, VK_S, VK_X};
    match track_menu(e) {
        1 => shell::send_keys(&[VK_LWIN]),
        2 => shell::send_keys(&[VK_LWIN, VK_X]),
        3 => shell::send_keys(&[VK_LWIN, VK_S]),
        id @ (10 | 11) => {
            with_dock(|d| {
                d.cfg.start_logo = if id == 10 { "glassdock".into() } else { "windows".into() };
                crate::icons::WINDOWS_LOGO.store(id == 11, Ordering::Relaxed);
                // set_custom_icon guarda y recarga los íconos.
                d.set_custom_icon(dock::START_PATH, None);
            });
        }
        12 => {
            if let Some(img) = pick_image() {
                with_dock(|d| d.set_custom_icon(dock::START_PATH, Some(img)));
            }
        }
        _ => {}
    }
}

/// Botones de energía del menú Inicio. Reiniciar y apagar piden confirmación.
fn power_action(p: launchpad::Power) {
    use launchpad::Power;
    match p {
        Power::Lock => system::lock_workstation(),
        Power::Sleep => system::suspend(),
        Power::Restart | Power::Shutdown => {
            let (label, flag) = if p == Power::Restart { ("Reiniciar ahora", "/r") } else { ("Apagar ahora", "/s") };
            let e = vec![menu::Entry::item(1, label), menu::Entry::Separator, menu::Entry::item(2, "Cancelar")];
            if track_menu(e) == 1 {
                shell::launch("shutdown.exe", Some(&format!("{flag} /t 0")));
            }
        }
    }
}

fn close_launchpad(hwnd: HWND) {
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

/// Acceso a la ventana de configuración (si está abierta).
pub fn with_settings<R>(f: impl FnOnce(&mut settings::Settings) -> R) -> Option<R> {
    SETTINGS.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn settings_dump() {
    if std::env::var_os("GLASSDOCK_DEBUG").is_some() {
        if let Some(j) = with_settings(|s| s.dump()) {
            let _ = std::fs::write(config::dir().join("settings.json"), j);
        }
    }
}

/// Abre (o trae al frente) la ventana de configuración.
pub fn open_settings() {
    let existing = with_settings(|s| s.hwnd);
    if let Some(h) = existing {
        zorder::bring_to_front(h);
        return;
    }
    let Some((gfx, cfg, names)) = DOCK.with(|d| d.try_borrow().ok().and_then(|g| g.as_ref().map(|d| (d.gfx.clone(), d.cfg.clone(), d.pin_names())))) else { return };
    let hwnd = unsafe {
        let h = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW,
            w!("GlassDockSettings"),
            w!("GlassDock — Configuración"),
            WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU,
            0,
            0,
            100,
            100,
            None,
            None,
            Some(GetModuleHandleW(None).unwrap().into()),
            None,
        );
        let Ok(h) = h else { return };
        let on: i32 = 1;
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(17), &on as *const _ as _, 4);
        h
    };
    match settings::Settings::new(gfx, hwnd, cfg, names) {
        Ok(s) => {
            SETTINGS.with(|c| *c.borrow_mut() = Some(s));
            with_dock(|d| {
                d.editing = true;
                d.update_autohide(true);
            });
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            zorder::bring_to_front(hwnd);
            unsafe {
                SetTimer(Some(hwnd), T_FRONT_RETRY, 120, None);
                SetTimer(Some(hwnd), T_FRONT_LAST, 400, None);
            }
            settings_dump();
        }
        Err(e) => {
            log(&format!("settings: {e}"));
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

static DOCK_HWND: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static SHELLHOOK: AtomicU32 = AtomicU32::new(0);
const WM_APP_CONFIG: u32 = WM_APP + 4;
/// Reintentos de foco de la ventana de configuración.
const T_FRONT_RETRY: usize = 900;
const T_FRONT_LAST: usize = 901;
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Acceso al estado del dock. Devuelve None si ya está prestado (re-entrada).
pub fn with_dock<R>(f: impl FnOnce(&mut Dock) -> R) -> Option<R> {
    let r = DOCK.with(|d| d.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)));
    run_pending();
    r
}

fn dock_hwnd() -> HWND {
    HWND(DOCK_HWND.load(Ordering::Relaxed) as *mut _)
}

/// Ejecuta acciones que pueden bombear mensajes, sin tener el estado prestado.
fn run_pending() {
    loop {
        let actions = DOCK.with(|d| d.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(|d| std::mem::take(&mut d.pending))));
        let Some(actions) = actions else { return };
        if actions.is_empty() {
            return;
        }
        for a in actions {
            match a {
                Action::Activate(h) => shell::activate(h),
                Action::Minimize(h) => shell::minimize(h),
                Action::ItemMenu(i) => item_menu(i),
                Action::DockMenu => dock_menu(),
                Action::DockletMenu(i) => docklet_menu(i),
                Action::Launchpad => open_launchpad(),
                Action::StartMenu => open_start_menu(),
                Action::StartContext => start_context_menu(),
                Action::Stack(i) => open_stack(i),
            }
        }
    }
}

// ---------------------------------------------------------------- menús

/// Muestra un menú de vidrio en el cursor, marcando el dock como "en uso".
fn track_menu(entries: Vec<menu::Entry>) -> u32 {
    let Some((gfx, dark, rim)) = DOCK.with(|d| {
        d.try_borrow_mut().ok().and_then(|mut g| {
            g.as_mut().map(|d| {
                d.menu_open = true;
                d.kick();
                (d.gfx.clone(), system::system_dark(), d.cfg.glass_rim)
            })
        })
    }) else {
        return 0;
    };
    let accent = system::accent_color().map(|(r, g, b)| gfx::color(255, r, g, b)).unwrap_or(gfx::color(255, 74, 163, 255));
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let cmd = menu::show(&gfx, &entries, pt, dark, accent, rim);
    DOCK.with(|d| {
        if let Ok(mut g) = d.try_borrow_mut() {
            if let Some(d) = g.as_mut() {
                d.menu_open = false;
                d.update_autohide(false);
                d.kick();
            }
        }
    });
    cmd
}

fn item_menu(i: usize) {
    use menu::Entry;
    let Some((name, path, pinned, windows, has_custom, aumid)) = DOCK.with(|d| {
        d.try_borrow().ok().and_then(|g| {
            g.as_ref().and_then(|d| {
                d.items.get(i).map(|it| {
                    let custom = d.cfg.icons.overrides.keys().any(|k| k.eq_ignore_ascii_case(&it.path));
                    (it.name.clone(), it.path.clone(), it.pinned, it.windows.clone(), custom, (it.aumid(), it.exe()))
                })
            })
        })
    }) else {
        return;
    };
    let (aumid, exe) = aumid;
    let mut recents = aumid.as_deref().map(|a| shell::recent_docs(a, 8)).unwrap_or_default();
    if recents.is_empty() {
        if let Some(e) = exe.as_deref() {
            recents = shell::recent_for_exe(e, 8);
        }
    }
    let mut e = vec![Entry::Header(name)];
    if !recents.is_empty() {
        e.push(Entry::Header("Recientes".into()));
        for (k, (n, _)) in recents.iter().enumerate() {
            e.push(Entry::item(100 + k as u32, n.clone()));
        }
        e.push(Entry::Separator);
    }
    for (k, w) in windows.iter().enumerate().take(12) {
        let mut t = shell::window_title(*w);
        if t.chars().count() > 60 {
            t = t.chars().take(57).collect::<String>() + "…";
        }
        e.push(Entry::item(10 + k as u32, t));
    }
    if !windows.is_empty() {
        e.push(Entry::Separator);
    }
    e.push(Entry::item(1, if windows.is_empty() { "Abrir" } else { "Nueva ventana" }));
    e.push(Entry::item(2, if pinned { "Quitar del dock" } else { "Mantener en el dock" }));
    e.push(Entry::item(3, "Mostrar en el Explorador"));
    e.push(Entry::item(5, "Cambiar ícono…"));
    e.push(Entry::Item { id: 6, label: "Restaurar ícono original".into(), checked: false, enabled: has_custom });
    if !windows.is_empty() {
        e.push(Entry::Separator);
        e.push(Entry::item(4, if windows.len() > 1 { "Cerrar todas las ventanas" } else { "Cerrar ventana" }));
    }
    let cmd = track_menu(e);
    match cmd {
        1 => {
            with_dock(|d| d.launch(i, true));
        }
        2 => {
            with_dock(|d| {
                if let Some(it) = d.items.get_mut(i) {
                    it.pinned = !it.pinned;
                    if !it.pinned && it.windows.is_empty() {
                        it.removing = true;
                        it.presence.target = 0.0;
                        it.poof = Some(0.0);
                    }
                    if !it.pinned && !it.windows.is_empty() {
                        let it = d.items.remove(i);
                        d.items.push(it);
                    } else if it.pinned {
                        let it = d.items.remove(i);
                        let n = d.items.iter().filter(|x| x.pinned).count();
                        d.items.insert(n, it);
                    }
                }
                d.save_pins();
                d.rescan();
            });
        }
        3 => shell::open_location(&path),
        5 => {
            if let Some(img) = pick_image() {
                with_dock(|d| d.set_custom_icon(&path, Some(img)));
            }
        }
        6 => {
            with_dock(|d| d.set_custom_icon(&path, None));
        }
        4 => windows.iter().for_each(|w| shell::close(*w)),
        c if c >= 100 => {
            if let Some((_, p)) = recents.get((c - 100) as usize) {
                shell::launch(p, None);
            }
        }
        c if c >= 10 => {
            if let Some(w) = windows.get((c - 10) as usize) {
                shell::activate(*w);
            }
        }
        _ => {}
    }
}

/// Diálogo para elegir una imagen de ícono (.png, .ico, .exe, .dll…).
fn pick_image() -> Option<String> {
    pick_file("Elegí un ícono", "Imágenes e íconos", "*.png;*.ico;*.jpg;*.jpeg;*.bmp;*.svg;*.exe;*.dll;*.lnk")
}

/// Diálogo para elegir una carpeta.
pub fn pick_folder(title: &str) -> Option<String> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::{FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dlg.SetOptions(dlg.GetOptions().ok()? | FOS_PICKFOLDERS);
        let _ = dlg.SetTitle(&HSTRING::from(title));
        dlg.Show(Some(dock_hwnd())).ok()?;
        let item = dlg.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// Diálogo "Abrir" genérico.
pub fn pick_file(title: &str, filter_name: &str, spec: &str) -> Option<String> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let (fname, fspec, t) = (HSTRING::from(filter_name), HSTRING::from(spec), HSTRING::from(title));
        let filters = [
            COMDLG_FILTERSPEC { pszName: PCWSTR(fname.as_ptr()), pszSpec: PCWSTR(fspec.as_ptr()) },
            COMDLG_FILTERSPEC { pszName: w!("Todos los archivos"), pszSpec: w!("*.*") },
        ];
        let _ = dlg.SetFileTypes(&filters);
        let _ = dlg.SetTitle(&t);
        dlg.Show(Some(dock_hwnd())).ok()?;
        let item = dlg.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

fn open_stack(i: usize) {
    let Some((gfx, dir, anchor, fx)) = DOCK.with(|d| {
        d.try_borrow_mut().ok().and_then(|mut g| {
            g.as_mut().and_then(|d| {
                let it = d.items.get(i)?;
                let dir = dock::stack_dir(it.path.trim_start_matches("glassdock:"));
                d.menu_open = true;
                d.kick();
                Some((d.gfx.clone(), dir, d.item_anchor(i), d.cfg.icons.clone()))
            })
        })
    }) else {
        return;
    };
    let chosen = stack::show(&gfx, &dir, anchor, system::system_dark(), fx);
    with_dock(|d| {
        d.menu_open = false;
        d.update_autohide(false);
    });
    if let Some(p) = chosen {
        if p == dir {
            shell::launch("explorer.exe", Some(&format!("\"{p}\"")));
        } else {
            shell::launch(&p, None);
        }
    }
}

fn docklet_menu(i: usize) {
    use menu::Entry;
    let Some((name, path)) = DOCK.with(|d| d.try_borrow().ok().and_then(|g| g.as_ref().and_then(|d| d.items.get(i).map(|it| (it.name.clone(), it.path.clone()))))) else { return };
    let key = path.trim_start_matches("glassdock:").to_string();
    let mut e = vec![Entry::Header(name)];
    match key.as_str() {
        "volume" => {
            e.push(Entry::item(2, "Silenciar / activar sonido"));
            e.push(Entry::item(3, "Configuración de sonido"));
        }
        "clock" => e.push(Entry::item(4, "Configuración de fecha y hora")),
        "trash" => {
            e.push(Entry::item(5, "Abrir papelera"));
            e.push(Entry::item(6, "Vaciar papelera"));
        }
        _ => {}
    }
    e.push(Entry::Separator);
    e.push(Entry::item(1, "Quitar del dock"));
    match track_menu(e) {
        1 => {
            with_dock(|d| {
                d.cfg.docklets.retain(|x| !x.eq_ignore_ascii_case(&key));
                d.save_config();
                let _ = d.apply_config(false);
            });
        }
        2 => {
            sysinfo::toggle_mute();
            with_dock(|d| d.refresh_docklets());
        }
        3 => shell::launch("ms-settings:sound", None),
        4 => shell::launch("ms-settings:dateandtime", None),
        5 => shell::launch("shell:RecycleBinFolder", None),
        6 => system::empty_recycle_bin(),
        _ => {}
    }
}

fn dock_menu() {
    use menu::Entry;
    let Some(cfg) = DOCK.with(|d| d.try_borrow().ok().and_then(|g| g.as_ref().map(|d| d.cfg.clone()))) else { return };
    let e = vec![
        Entry::item(150, "Configuración…"),
        Entry::Separator,
        Entry::Header("Ocultar automáticamente".into()),
        Entry::check(100, "Nunca", cfg.autohide == AutoHide::Off),
        Entry::check(101, "Siempre", cfg.autohide == AutoHide::Always),
        Entry::check(102, "Inteligente (si una ventana lo tapa)", cfg.autohide == AutoHide::Smart),
        Entry::Header("Posición".into()),
        Entry::check(120, "Abajo", cfg.edge == Edge::Bottom),
        Entry::check(123, "Arriba", cfg.edge == Edge::Top),
        Entry::check(121, "Izquierda", cfg.edge == Edge::Left),
        Entry::check(122, "Derecha", cfg.edge == Edge::Right),
        Entry::Separator,
        Entry::check(140, "Íconos de vidrio líquido", cfg.icons.style == IconStyle::Glass),
        Entry::check(112, "Vista previa de ventanas", cfg.previews),
        Entry::check(110, "Ocultar la barra de tareas de Windows", cfg.hide_taskbar),
        Entry::check(111, "Iniciar con Windows", cfg.start_with_windows),
        Entry::Separator,
        Entry::item(130, "Editar config.toml…"),
        Entry::item(199, "Salir de GlassDock"),
    ];
    let cmd = track_menu(e);
    if cmd == 0 {
        return;
    }
    if cmd == 130 {
        system::edit_config();
        return;
    }
    if cmd == 150 {
        open_settings();
        return;
    }
    if cmd == 199 {
        unsafe {
            let _ = DestroyWindow(dock_hwnd());
        }
        return;
    }
    with_dock(|d| {
        match cmd {
            100 => d.cfg.autohide = AutoHide::Off,
            101 => d.cfg.autohide = AutoHide::Always,
            102 => d.cfg.autohide = AutoHide::Smart,
            120 => d.cfg.edge = Edge::Bottom,
            121 => d.cfg.edge = Edge::Left,
            122 => d.cfg.edge = Edge::Right,
            123 => d.cfg.edge = Edge::Top,
            140 => d.cfg.icons.style = if d.cfg.icons.style == IconStyle::Glass { IconStyle::Native } else { IconStyle::Glass },
            110 => d.cfg.hide_taskbar = !d.cfg.hide_taskbar,
            111 => d.cfg.start_with_windows = !d.cfg.start_with_windows,
            112 => d.cfg.previews = !d.cfg.previews,
            113 => d.cfg.minimize_on_click = !d.cfg.minimize_on_click,
            114 => d.cfg.start_button = !d.cfg.start_button,
            _ => return,
        }
        d.save_config();
        let _ = d.apply_config(false);
    });
}

// ---------------------------------------------------------------- ventanas

extern "system" fn dock_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            with_dock(|d| d.on_mouse_move(lp));
        }
        WM_MOUSELEAVE => {
            with_dock(|d| d.on_mouse_leave());
        }
        WM_LBUTTONDOWN => {
            with_dock(|d| d.on_button_down(lp));
        }
        WM_LBUTTONUP => {
            with_dock(|d| d.on_button_up(lp, false));
        }
        WM_MBUTTONUP => {
            with_dock(|d| d.on_button_up(lp, true));
        }
        WM_RBUTTONUP => {
            with_dock(|d| d.on_right_click(lp));
        }
        WM_CAPTURECHANGED => {}
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let shift = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) } < 0;
            if with_dock(|d| d.on_key(wp.0 as u16, shift)) == Some(true) {
                return LRESULT(0);
            }
        }
        WM_ACTIVATE if (wp.0 & 0xffff) == 0 => {
            // El dock perdió el foco: salir del modo teclado (salvo que sea por nuestro menú).
            let fg = unsafe { GetForegroundWindow() };
            if !shell::class_name(fg).starts_with("GlassDock") {
                with_dock(|d| d.exit_keyboard(false));
            }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xffff) as i16;
            with_dock(|d| d.on_wheel(delta));
        }
        WM_HOTKEY => {
            if with_dock(|d| d.on_hotkey(wp.0)) == Some(true) {
                open_settings();
            }
        }
        anim::WM_APP_FRAME => {
            with_dock(|d| d.tick());
        }
        icons::WM_APP_ICON => {
            with_dock(|d| d.on_icons());
            with_settings(|s| s.icons_updated());
        }
        launcher::WM_APP_LAUNCHED => {
            with_dock(|d| d.on_launched());
        }
        media::WM_APP_MEDIA => {
            with_dock(|d| d.on_media());
        }
        system::WM_APP_APPBAR => {
            with_dock(|d| d.on_appbar_notify(wp, lp));
        }
        WM_APP_CONFIG => unsafe {
            SetTimer(Some(hwnd), dock::T_CONFIG, 200, None);
        },
        WM_TIMER => {
            let id = wp.0;
            unsafe {
                if id == dock::T_RESCAN || id == dock::T_CONFIG || id == dock::T_SMART || id == dock::T_ZORDER {
                    let _ = KillTimer(Some(hwnd), id);
                }
            }
            match id {
                dock::T_RESCAN => {
                    with_dock(|d| {
                        d.rescan();
                        d.update_autohide(false);
                    });
                }
                dock::T_SMART => {
                    with_dock(|d| d.update_autohide(false));
                }
                dock::T_ZORDER => {
                    with_dock(|d| d.assert_front());
                }
                dock::T_EDGE => {
                    with_dock(|d| d.edge_poll());
                }
                dock::T_PREFETCH => {
                    with_dock(|d| d.prefetch_timer());
                }
                dock::T_DOCKLETS => {
                    with_dock(|d| d.refresh_docklets());
                }
                dock::T_PREVIEW => {
                    with_dock(|d| d.preview_timer());
                }
                dock::T_HIDE_PREVIEW => {
                    with_dock(|d| d.hide_preview_timer());
                }
                dock::T_AUTOHIDE => {
                    with_dock(|d| d.autohide_timer());
                }
                dock::T_CONFIG => {
                    if let Some(cfg) = with_dock(|d| {
                        d.reload_config();
                        d.cfg.clone()
                    }) {
                        with_settings(|s| s.sync_from(&cfg));
                    }
                }
                _ => {}
            }
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            with_dock(|d| {
                d.position_window();
                let _ = d.rebuild_visuals();
                d.kick();
            });
            return LRESULT(0);
        }
        WM_SETTINGCHANGE => {
            let name = if lp.0 != 0 { unsafe { PCWSTR(lp.0 as *const u16).to_string().unwrap_or_default() } } else { String::new() };
            with_dock(|d| {
                if name == "ImmersiveColorSet" {
                    d.set_theme();
                }
                if wp.0 == SPI_SETWORKAREA.0 as usize {
                    d.position_window();
                    d.kick();
                }
            });
        }
        WM_ENDSESSION => {
            system::restore_taskbar();
        }
        WM_DESTROY => {
            with_dock(|d| d.shutdown());
            unsafe {
                let _ = RevokeDragDrop(hwnd);
                PostQuitMessage(0);
            }
            return LRESULT(0);
        }
        m if m != 0 && m == SHELLHOOK.load(Ordering::Relaxed) => {
            const HSHELL_FLASH: usize = 0x8006;
            if std::env::var_os("GLASSDOCK_DEBUG").is_some() && wp.0 & 0x7fff == 6 {
                log(&format!("shellhook {:#x}", wp.0));
            }
            if wp.0 == HSHELL_FLASH {
                let h = HWND(lp.0 as *mut _);
                with_dock(|d| d.on_flash(h));
            }
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            // Explorer se reinició: volver a registrar todo.
            with_dock(|d| {
                let _ = d.apply_config(false);
            });
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

extern "system" fn settings_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp.0 & 0xffff) as i16 as f32;
    let y = ((lp.0 >> 16) & 0xffff) as i16 as f32;
    match msg {
        WM_NCHITTEST => {
            let mut pt = POINT { x: x as i32, y: y as i32 };
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
            }
            if with_settings(|s| s.hit_caption(pt.x as f32, pt.y as f32)) == Some(true) {
                return LRESULT(HTCAPTION as isize);
            }
            return LRESULT(HTCLIENT as isize);
        }
        WM_LBUTTONDOWN => {
            if with_settings(|s| s.on_down(x, y)) == Some(true) {
                close_settings(hwnd);
                return LRESULT(0);
            }
            settings_dump();
        }
        WM_MOUSEMOVE => {
            with_settings(|s| s.on_move(x, y));
        }
        WM_LBUTTONUP => {
            with_settings(|s| s.on_up());
            settings_dump();
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xffff) as i16;
            with_settings(|s| s.on_wheel(delta));
        }
        WM_KEYDOWN if wp.0 == 0x1B => { close_settings(hwnd); return LRESULT(0); }
        WM_CLOSE => { close_settings(hwnd); return LRESULT(0); }
        WM_KEYDOWN if matches!(wp.0 as u32, 0x09 | 0x20 | 0x0D | 0x25 | 0x26 | 0x27 | 0x28 | 0x2E) => {
            let shift = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) } < 0;
            if with_settings(|s| s.on_key(wp.0 as u32, shift)) == Some(true) {
                settings_dump();
                return LRESULT(0);
            }
        }
        WM_TIMER => {
            match wp.0 {
                settings::T_APPLY => {
                    with_settings(|s| s.apply_now());
                }
                settings::T_SAVE => {
                    with_settings(|s| s.save_now());
                    settings_dump();
                }
                settings::T_ANIM => {
                    with_settings(|s| s.anim_tick());
                    settings_dump();
                }
                T_FRONT_RETRY..=T_FRONT_LAST => unsafe {
                    // Windows le devuelve el foco a la app anterior al cerrarse el menú: reintentar.
                    let _ = KillTimer(Some(hwnd), wp.0);
                    if GetForegroundWindow() != hwnd {
                        zorder::bring_to_front(hwnd);
                    }
                },
                _ => {}
            }
            run_pending();
        }
        WM_DESTROY => {
            with_settings(|s| s.save_now());
            let taken = SETTINGS.with(|c| c.borrow_mut().take());
            drop(taken);
            let _ = std::fs::remove_file(config::dir().join("settings.json"));
            with_dock(|d| {
                d.editing = false;
                d.update_autohide(false);
            });
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn close_settings(hwnd: HWND) {
    let can_close = with_settings(|s| {
        s.finish_onboarding();
        s.save_now()
    }).unwrap_or(true);
    if can_close {
        unsafe { let _ = DestroyWindow(hwnd); }
    }
}

extern "system" fn launchpad_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp.0 & 0xffff) as i16 as f32;
    let y = ((lp.0 >> 16) & 0xffff) as i16 as f32;
    match msg {
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT {
                    cbSize: size_of::<windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT>() as u32,
                    dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent(&mut tme);
            }
            with_launchpad(|l| l.on_move(x, y));
            return LRESULT(0);
        }
        0x02A3 => {
            // WM_MOUSELEAVE
            with_launchpad(|l| l.on_leave());
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(Some(p)) = with_launchpad(|l| l.hit_power(x, y)) {
                close_launchpad(hwnd);
                power_action(p);
                return LRESULT(0);
            }
            match with_launchpad(|l| (l.hit(x, y), l.inside(x, y))) {
                Some((Some(app), _)) => {
                    launchpad::record_launch(&app.path);
                    with_dock(|d| d.launch_path(&app.path));
                    close_launchpad(hwnd);
                }
                // En el menú compacto un click en zona vacía del panel no cierra.
                Some((None, true)) if with_launchpad(|l| l.is_compact()) == Some(true) => {}
                _ => close_launchpad(hwnd),
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            if let Some(Some(app)) = with_launchpad(|l| l.hit(x, y)) {
                let mut e = vec![menu::Entry::Header(app.name.clone()), menu::Entry::item(1, "Abrir"), menu::Entry::item(2, "Anclar al dock")];
                let start_pinned = with_launchpad(|l| l.is_pinned(&app.path)).unwrap_or(false);
                e.push(menu::Entry::item(3, if start_pinned { "Desanclar de Inicio" } else { "Anclar en Inicio" }));
                match track_menu(e) {
                    3 => {
                        let pins = with_dock(|d| {
                            if start_pinned {
                                d.cfg.start_pins.retain(|p| !p.eq_ignore_ascii_case(&app.path));
                            } else {
                                d.cfg.start_pins.push(app.path.clone());
                            }
                            d.save_config();
                            d.cfg.start_pins.clone()
                        });
                        if let Some(p) = pins {
                            with_launchpad(|l| l.set_pins(p));
                            launchpad_dump();
                        }
                    }
                    1 => {
                        launchpad::record_launch(&app.path);
                        with_dock(|d| d.launch_path(&app.path));
                        close_launchpad(hwnd);
                    }
                    2 => {
                        with_dock(|d| {
                            if !d.cfg.pinned.iter().any(|p| p.eq_ignore_ascii_case(&app.path)) {
                                d.cfg.pinned.push(app.path.clone());
                                d.save_config();
                                let _ = d.apply_config(false);
                            }
                        });
                    }
                    _ => {}
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xffff) as i16;
            with_launchpad(|l| l.on_wheel(delta));
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp.0 as u32) {
                with_launchpad(|l| l.on_char(c));
                launchpad_dump();
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            match wp.0 as u16 {
                0x1B => {
                    // Esc borra la búsqueda; con la búsqueda vacía, cierra.
                    if with_launchpad(|l| l.on_escape()) != Some(false) {
                        close_launchpad(hwnd);
                    } else {
                        launchpad_dump();
                    }
                }
                0x0D => {
                    if let Some(Some(app)) = with_launchpad(|l| l.selected()) {
                        launchpad::record_launch(&app.path);
                        with_dock(|d| d.launch_path(&app.path));
                        close_launchpad(hwnd);
                    }
                }
                vk @ 0x25..=0x28 => {
                    with_launchpad(|l| l.on_arrow(vk));
                    launchpad_dump();
                }
                0x08 => {
                    with_launchpad(|l| l.on_backspace());
                    launchpad_dump();
                }
                0x52 => {
                    if with_launchpad(|l| l.retry_index()) == Some(true) {
                        launchpad::retry_index(hwnd);
                    }
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_ACTIVATE if (wp.0 & 0xffff) == 0 => {
            // Perdió el foco (click en otra app, Alt+Tab): cerrar, salvo que sea nuestro menú.
            let fg = unsafe { GetForegroundWindow() };
            if shell::class_name(fg) != "GlassDockMenu" {
                APPS_CLOSED_AT.with(|c| c.set(Some(std::time::Instant::now())));
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
        WM_TIMER if wp.0 == T_FRONT_RETRY || wp.0 == T_FRONT_LAST => unsafe {
            let _ = KillTimer(Some(hwnd), wp.0);
            if GetForegroundWindow() != hwnd {
                zorder::bring_to_front(hwnd);
            }
            if wp.0 == T_FRONT_LAST && GetForegroundWindow() != hwnd {
                log("launchpad: no se pudo tomar el foco");
            }
        },
        WM_TIMER if wp.0 == launchpad::T_ANIM => {
            with_launchpad(|l| l.anim_tick());
            launchpad_dump();
        }
        icons::WM_APP_ICON => {
            with_launchpad(|l| l.on_icons());
        }
        launchpad::WM_APP_INDEX_READY => {
            with_launchpad(|l| {
                if l.hwnd == hwnd {
                    l.on_index_ready();
                }
            });
        }
        WM_DESTROY => {
            launchpad::cancel_index_waiter(hwnd);
            let taken = LAUNCHPAD.with(|c| c.borrow_mut().take());
            drop(taken);
            let _ = std::fs::remove_file(config::dir().join("launchpad.json"));
            with_dock(|d| {
                d.menu_open = false;
                d.update_autohide(false);
            });
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

extern "system" fn preview_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp.0 & 0xffff) as i16 as i32;
    let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            with_dock(|d| {
                d.preview.on_mouse_move(x, y);
                unsafe {
                    let _ = KillTimer(Some(d.hwnd), dock::T_HIDE_PREVIEW);
                }
            });
        }
        WM_MOUSELEAVE => {
            with_dock(|d| {
                d.preview.on_mouse_leave();
                unsafe { SetTimer(Some(d.hwnd), dock::T_HIDE_PREVIEW, 350, None) };
            });
        }
        WM_LBUTTONUP => {
            if let Some(Some(h)) = with_dock(|d| d.preview.on_click(x, y)) {
                shell::activate(h);
            }
        }
        WM_MBUTTONUP => {
            with_dock(|d| d.preview.on_middle(x, y));
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

unsafe extern "system" fn win_event(_hook: HWINEVENTHOOK, event: u32, hwnd: HWND, id_object: i32, id_child: i32, _thread: u32, _time: u32) {
    const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
    const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
    if id_object != 0 || id_child != 0 {
        return;
    }
    let dock = dock_hwnd();
    unsafe {
        // La taskbar se re-sube sola al mostrarse o al cambiar el foco.
        if event == EVENT_SYSTEM_FOREGROUND || zorder::is_taskbar(hwnd) {
            SetTimer(Some(dock), dock::T_ZORDER, 30, None);
        }
        if event == EVENT_OBJECT_LOCATIONCHANGE {
            if hwnd == GetForegroundWindow() {
                SetTimer(Some(dock), dock::T_SMART, 120, None);
            }
            return;
        }
        let delay = if event == EVENT_SYSTEM_FOREGROUND { 15 } else { 30 };
        SetTimer(Some(dock), dock::T_RESCAN, delay, None);
    }
}

fn register_class(name: PCWSTR, proc_: WNDPROC) {
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: proc_,
            hInstance: GetModuleHandleW(None).unwrap().into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: name,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
}

fn create_popup(class: PCWSTR) -> HWND {
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class,
            w!("GlassDock"),
            WS_POPUP,
            0,
            0,
            100,
            100,
            None,
            None,
            Some(GetModuleHandleW(None).unwrap().into()),
            None,
        )
        .expect("CreateWindowEx");
        // Sin esto el HostBackdropBrush de composición se ve negro.
        let on: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(17), &on as *const _ as _, 4);
        hwnd
    }
}

/// Log de diagnóstico en %APPDATA%\GlassDock\debug.log
pub fn log(msg: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(config::dir().join("debug.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

fn watch_config(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = std::fs::create_dir_all(config::dir());
        let dir = HSTRING::from(config::dir().as_os_str());
        let Ok(h) = FindFirstChangeNotificationW(&dir, false, FILE_NOTIFY_CHANGE_LAST_WRITE) else { return };
        loop {
            WaitForSingleObject(h, INFINITE);
            let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_APP_CONFIG, WPARAM(0), LPARAM(0));
            if FindNextChangeNotification(h).is_err() {
                return;
            }
        }
    });
}

fn main() {
    if std::env::args().any(|a| a == "--bench-search") {
        // Benchmark del buscador sobre las apps reales (no abre UI ni toca el singleton).
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let t = std::time::Instant::now();
        let names: Vec<String> = launchpad::list_apps().into_iter().map(|a| a.name).collect();
        let r = format!("enumerar AppsFolder: {:?}
{}", t.elapsed(), search::bench(&names));
        let _ = std::fs::create_dir_all(config::dir());
        let _ = std::fs::write(config::dir().join("bench.txt"), r);
        return;
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _mutex = CreateMutexW(None, true, w!("Local\\GlassDock.Singleton"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let _ = OleInitialize(None);
    }
    // Si un crash anterior dejó la taskbar oculta, restaurarla.
    system::restore_taskbar();
    std::panic::set_hook(Box::new(|info| {
        system::restore_taskbar();
        let _ = std::fs::write(config::dir().join("crash.log"), format!("{info}"));
    }));

    register_class(w!("GlassDock"), Some(dock_proc));
    register_class(w!("GlassDockPreview"), Some(preview_proc));
    register_class(w!("GlassDockSettings"), Some(settings_proc));
    register_class(w!("GlassDockLaunchpad"), Some(launchpad_proc));
    if std::env::args().any(|a| a == "--launchpad") {
        unsafe {
            let _ = PostMessageW(None, WM_APP + 10, WPARAM(0), LPARAM(0));
        }
    }
    if std::env::args().any(|a| a == "--settings") {
        // Abrir la configuración al arrancar (útil para E2E y accesos directos).
        unsafe {
            let _ = PostMessageW(None, WM_APP + 9, WPARAM(0), LPARAM(0));
        }
    }
    let hwnd = create_popup(w!("GlassDock"));
    let preview = create_popup(w!("GlassDockPreview"));
    // El preview es owned por el dock: siempre queda encima de él.
    zorder::set_owner(preview, hwnd);
    DOCK_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
    TASKBAR_CREATED.store(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }, Ordering::Relaxed);
    SHELLHOOK.store(unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) }, Ordering::Relaxed);
    unsafe {
        let _ = RegisterShellHookWindow(hwnd);
    }

    let dock = match Dock::new(hwnd, preview) {
        Ok(d) => d,
        Err(e) => {
            unsafe {
                MessageBoxW(None, &HSTRING::from(format!("No se pudo iniciar GlassDock:\n{e}")), w!("GlassDock"), MB_ICONERROR);
            }
            system::restore_taskbar();
            return;
        }
    };
    DOCK.with(|d| *d.borrow_mut() = Some(dock));
    // Indexar las apps ya, así el menú Inicio abre sin esperar a enumerar AppsFolder.
    launchpad::prewarm();

    unsafe {
        let target: IDropTarget = dragdrop::DropTarget::new().into();
        let _ = RegisterDragDrop(hwnd, &target);
    }
    watch_config(hwnd);
    if DOCK.with(|d| d.borrow().as_ref().is_some_and(|d| !d.cfg.onboarding_complete)) {
        open_settings();
    }

    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    let hooks: Vec<HWINEVENTHOOK> = unsafe {
        vec![
            SetWinEventHook(0x0003, 0x0003, None, Some(win_event), 0, 0, flags), // FOREGROUND
            SetWinEventHook(0x0020, 0x0020, None, Some(win_event), 0, 0, flags), // DESKTOPSWITCH (escritorios virtuales)
            SetWinEventHook(0x0016, 0x0017, None, Some(win_event), 0, 0, flags), // MINIMIZESTART/END
            SetWinEventHook(0x8001, 0x8003, None, Some(win_event), 0, 0, flags), // DESTROY/SHOW/HIDE
            SetWinEventHook(0x800B, 0x800B, None, Some(win_event), 0, 0, flags), // LOCATIONCHANGE
            SetWinEventHook(0x8017, 0x8018, None, Some(win_event), 0, 0, flags), // CLOAKED/UNCLOAKED
        ]
    };

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.hwnd.is_invalid() && msg.message == WM_APP + 9 {
                open_settings();
                continue;
            }
            if msg.hwnd.is_invalid() && msg.message == WM_APP + 10 {
                open_launchpad();
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for h in hooks {
            let _ = UnhookWinEvent(h);
        }
    }
    DOCK.with(|d| {
        if let Some(mut dock) = d.borrow_mut().take() {
            dock.shutdown();
        }
    });
}
