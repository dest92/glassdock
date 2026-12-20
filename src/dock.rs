//! El dock: estado, layout con magnificación, animaciones e interacción.

use crate::anim::{FrameClock, Spring};
use crate::config::{Align, AutoHide, Config, Edge, IconStyle, Indicator, MiddleClick, MonitorMode, ThemeMode};
use crate::gfx::glass::{Glass, GlassStyle};
use crate::gfx::*;
use crate::icons::{ICON_PX, IconLoader};
use crate::preview::Preview;
use crate::shell::{self, AppId};
use crate::system;
use std::collections::{HashMap, HashSet};
use windows::UI::Composition::*;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD;
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{Interface, Result};
use windows_numerics::Vector3;

pub const T_RESCAN: usize = 1;
pub const T_PREVIEW: usize = 2;
pub const T_HIDE_PREVIEW: usize = 3;
pub const T_AUTOHIDE: usize = 4;
pub const T_CONFIG: usize = 5;
pub const T_SMART: usize = 6;
pub const T_EDGE: usize = 7;
pub const T_PREFETCH: usize = 8;
pub const T_DOCKLETS: usize = 9;
pub const T_ZORDER: usize = 12;

/// Ruta especial del botón Inicio.
pub const START_PATH: &str = "glassdock:start";

/// Acciones que pueden bombear mensajes: se ejecutan fuera del préstamo del estado.
pub enum Action {
    Activate(HWND),
    Minimize(HWND),
    ItemMenu(usize),
    DockletMenu(usize),
    DockMenu,
    Launchpad,
    StartMenu,
    StartContext,
    Stack(usize),
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

/// Geometría en "espacio dock": `a` a lo largo del borde, `o` hacia afuera del borde.
#[derive(Clone, Copy, Default)]
struct Geo {
    edge: Edge,
    w: f32,
    h: f32,
    along_center: f32,
    along_min: f32,
    along_max: f32,
    s: f32,
    icon: f32,
    pad: f32,
    gap: f32,
    margin: f32,
    thick: f32, // grosor del vidrio (T)
    win: RECT,
    mon: RECT,
}

impl Geo {
    fn to_win(&self, a: f32, o: f32) -> (f32, f32) {
        match self.edge {
            Edge::Bottom => (a, self.h - o),
            Edge::Top => (a, o),
            Edge::Left => (o, a),
            Edge::Right => (self.w - o, a),
        }
    }
    fn from_win(&self, x: f32, y: f32) -> (f32, f32) {
        match self.edge {
            Edge::Bottom => (x, self.h - y),
            Edge::Top => (x, y),
            Edge::Left => (y, x),
            Edge::Right => (y, self.w - x),
        }
    }
    /// Rect en espacio dock → (x, y, w, h) de ventana.
    fn rect(&self, a0: f32, a1: f32, o0: f32, o1: f32) -> (f32, f32, f32, f32) {
        match self.edge {
            Edge::Bottom => (a0, self.h - o1, a1 - a0, o1 - o0),
            Edge::Top => (a0, o0, a1 - a0, o1 - o0),
            Edge::Left => (o0, a0, o1 - o0, a1 - a0),
            Edge::Right => (self.w - o1, a0, o1 - o0, a1 - a0),
        }
    }
    fn vertical(&self) -> bool {
        matches!(self.edge, Edge::Left | Edge::Right)
    }
    /// Coordenadas relativas (0..1) del vidrio para una luz en `u` a lo largo, del lado de afuera.
    fn light_uv(&self, u: f32, out: f32) -> (f32, f32) {
        match self.edge {
            Edge::Bottom => (u, out),
            Edge::Top => (u, 1.0 - out),
            Edge::Left => (1.0 - out, u),
            Edge::Right => (out, u),
        }
    }
    fn unit(&self) -> f32 {
        self.icon + self.gap
    }
}

fn place(v: &Visual, r: (f32, f32, f32, f32)) {
    let _ = v.SetOffset(v3(r.0.round(), r.1.round()));
    let _ = v.SetSize(v2(r.2.max(0.0), r.3.max(0.0)));
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    App,
    /// Botón con el logo de Windows: abre el menú Inicio.
    Start,
    /// Widget del sistema (reloj, volumen, escritorio…), a la derecha.
    Docklet,
}

pub struct Item {
    pub kind: ItemKind,
    pub path: String,
    launch: crate::launcher::LaunchSpec,
    /// Especificación del ícono generado (docklets) ya pedida.
    glyph: String,
    /// PID recién lanzado: su primera ventana corta el rebote.
    pending_pid: Option<(u32, std::time::Instant)>,
    pub id: AppId,
    pub pinned: bool,
    pub name: String,
    pub windows: Vec<HWND>,
    /// Contenedor del ícono, creado al tamaño máximo y escalado con transform.
    /// Capas: sombra, vidrio recortado a la silueta, color, brillo.
    tile: ContainerVisual,
    shadow: SpriteVisual,
    body: SpriteVisual,
    icon: SpriteVisual,
    shine: SpriteVisual,
    /// Brillo que sigue al cursor (máscara = silueta del ícono).
    spec: SpriteVisual,
    spec_brush: Option<CompositionRadialGradientBrush>,
    /// Reflejo invertido bajo el ícono.
    refl: SpriteVisual,
    dot: SpriteVisual,
    dot_clip: RectangleClip,
    has_icon: bool,
    /// Animación de "poof" al desanclar (0..1).
    pub poof: Option<f32>,
    /// La ventana pide atención: saltitos (segundos transcurridos).
    attn: Option<f32>,
    pub presence: Spring,
    press: Spring,
    gap: Spring,
    off_a: Spring,
    off_o: Spring,
    dot_w: Spring,
    dot_a: Spring,
    bounce: Option<f32>,
    pub removing: bool,
    // resultado del layout
    start: f32,
    width: f32,
    size: f32,
    center: f32,
    lift: f32,
}

impl Item {
    /// AUMID de la app (del anclaje o de sus ventanas), con mayúsculas originales si las hay.
    pub fn aumid(&self) -> Option<String> {
        if let Some(rest) = self.path.strip_prefix(shell::APPS_FOLDER) {
            return Some(rest.to_string());
        }
        self.id.aumid.clone()
    }

    /// Ejecutable de la app (del anclaje o del acceso directo).
    pub fn exe(&self) -> Option<String> {
        self.id.exe.clone().or_else(|| match &self.launch {
            crate::launcher::LaunchSpec::Exe { exe, .. } => Some(exe.clone()),
            _ => None,
        })
    }

    fn icon_key(&self) -> String {
        self.path.to_lowercase()
    }
    fn icon_candidates(&self) -> Vec<String> {
        if self.kind == ItemKind::Docklet {
            return vec![self.glyph.clone()];
        }
        let mut v = vec![self.path.clone()];
        if let Some(a) = &self.id.aumid {
            v.push(format!("{}{}", shell::APPS_FOLDER, a));
        }
        if let Some(e) = &self.id.exe {
            v.push(e.clone());
        }
        v.dedup();
        v
    }
}

/// Ícono ya procesado para el estilo actual.
struct IconArt {
    mask: CompositionDrawingSurface,
    color: CompositionDrawingSurface,
    shine: CompositionDrawingSurface,
    shadow: CompositionDrawingSurface,
    name: String,
    last_used: u64,
}

const ORPHAN_KEEP: usize = 8;

/// Claves de caché que deben quitarse, dada la recencia viejo→nuevo.
pub(super) fn orphans_to_evict(cache_keys_by_recency: &[String], live: &HashSet<String>, keep: usize) -> Vec<String> {
    let orphan_count = cache_keys_by_recency.iter().filter(|key| !live.contains(*key)).count();
    let evict_count = orphan_count.saturating_sub(keep);
    cache_keys_by_recency.iter().filter(|key| !live.contains(*key)).take(evict_count).cloned().collect()
}

/// Da una marca de uso nueva a cada entrada cuyo ícono sigue asociado a un ítem.
pub(super) fn touch_live(entries: &mut [(String, u64)], live: &HashSet<String>, next: &mut u64) {
    for (key, last_used) in entries {
        if live.contains(key) {
            *next = next.saturating_add(1);
            *last_used = *next;
        }
    }
}

/// Evita retener resultados tardíos del worker si el ítem ya desapareció.
pub(super) fn should_cache_icon_result(key: &str, live: &HashSet<String>) -> bool {
    live.contains(key)
}

struct Drag {
    idx: usize,
    grab_a: f32,
    grab_o: f32,
    remove: bool,
}

struct Tooltip {
    root: ContainerVisual,
    glass: Glass,
    text: SpriteVisual,
    label: String,
    alpha: Spring,
    tw: f32,
    th: f32,
    pad: f32,
}

pub struct Dock {
    pub hwnd: HWND,
    pub gfx: Gfx,
    _target: DesktopWindowTarget,
    stage: ContainerVisual,
    layer_glass: ContainerVisual,
    layer_icons: ContainerVisual,
    layer_top: ContainerVisual,
    glass: Glass,
    sep: SpriteVisual,
    sep_presence: Spring,
    sep2: SpriteVisual,
    sep2_presence: Spring,
    tooltip: Option<Tooltip>,
    dot_surface: CompositionDrawingSurface,
    glow_surface: CompositionDrawingSurface,
    ripple: SpriteVisual,
    ripple_t: Option<(f32, f32, f32, f32)>,
    pub items: Vec<Item>,
    pub cfg: Config,
    pub last_saved: String,
    clock: FrameClock,
    last_qpc: i64,
    qpf: f64,
    geo: Geo,
    dark: bool,
    hover: Spring,
    mouse: Option<(f32, f32)>,
    last_a: f32,
    tracking: bool,
    pill_l: Spring,
    pill_r: Spring,
    light: Spring,
    end_gap: Spring,
    hidden: Spring,
    fullscreen: bool,
    appbar: bool,
    region: RECT,
    press_idx: Option<usize>,
    press_pt: (f32, f32),
    drag: Option<Drag>,
    ext_drag: Option<f32>,
    hover_idx: Option<usize>,
    pub preview: Preview,
    pub icons: IconLoader,
    launcher: crate::launcher::Launcher,
    media: Option<crate::media::Media>,
    now_playing: crate::media::NowPlaying,
    icon_cache: HashMap<String, IconArt>,
    icon_use_counter: u64,
    art_key: String,
    win_cache: HashMap<isize, AppId>,
    pub menu_open: bool,
    peek_until: Option<std::time::Instant>,
    /// Navegación por teclado: ítem enfocado y ventana que tenía el foco antes.
    kb: Option<usize>,
    kb_prev: HWND,
    focus_ring: SpriteVisual,
    /// Ahorro de energía activo (menos efectos).
    saver: bool,
    stats: Option<(SpriteVisual, u32, std::time::Instant, f32)>,
    /// Monitor elegido en modo "follow".
    monitor_pin: Option<windows::Win32::Graphics::Gdi::HMONITOR>,
    wall_tint: Option<[f32; 3]>,
    /// La ventana de configuración está abierta: el dock queda visible.
    pub editing: bool,
    debug: bool,
    pub pending: Vec<Action>,
    first_layout: bool,
}

impl Dock {
    pub fn new(hwnd: HWND, preview_hwnd: HWND) -> Result<Dock> {
        let gfx = Gfx::new()?;
        let target = gfx.target(hwnd)?;
        let root = gfx.container()?;
        target.SetRoot(&root)?;
        let stage = gfx.container()?;
        root.Children()?.InsertAtTop(&stage)?;
        let layer_glass = gfx.container()?;
        let layer_icons = gfx.container()?;
        let layer_top = gfx.container()?;
        for l in [&layer_glass, &layer_icons, &layer_top] {
            stage.Children()?.InsertAtTop(l)?;
        }
        let cfg = Config::load();
        let last_saved = cfg.to_toml();
        let dark = system::system_dark();
        system::enable_dark_menus(dark);
        let mon = system::primary_monitor();
        let glass = Glass::new(&gfx, 20.0, mon.scale, GlassStyle::plain(dark))?;
        let sep = gfx.sprite()?;
        let sep2 = gfx.sprite()?;
        let dot_surface = gfx.surface(8, 8)?;
        let glow_surface = gfx.surface(8, 8)?;
        let ripple = gfx.sprite()?;
        ripple.SetOpacity(0.0)?;
        let gfx_focus_ring = gfx.sprite()?;
        gfx_focus_ring.SetOpacity(0.0)?;
        let mut qpf = 0i64;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut qpf);
        }
        let preview = Preview::new(&gfx, preview_hwnd)?;
        let mut dock = Dock {
            hwnd,
            _target: target,
            stage,
            layer_glass,
            layer_icons,
            layer_top,
            glass,
            sep,
            sep_presence: Spring::new(0.0, 18.0, 1.0),
            sep2,
            sep2_presence: Spring::new(0.0, 18.0, 1.0),
            tooltip: None,
            dot_surface,
            glow_surface,
            ripple,
            ripple_t: None,
            items: Vec::new(),
            cfg,
            last_saved,
            clock: FrameClock::new(hwnd),
            last_qpc: 0,
            qpf: qpf as f64,
            geo: Geo::default(),
            dark,
            hover: Spring::new(0.0, 16.0, 0.95),
            mouse: None,
            last_a: 0.0,
            tracking: false,
            pill_l: Spring::new(0.0, 34.0, 0.62),
            pill_r: Spring::new(0.0, 34.0, 0.62),
            light: Spring::new(0.3, 10.0, 0.9),
            end_gap: Spring::new(0.0, 26.0, 0.85),
            hidden: Spring::new(0.0, 16.0, 0.9),
            fullscreen: false,
            appbar: false,
            region: RECT::default(),
            press_idx: None,
            press_pt: (0.0, 0.0),
            drag: None,
            ext_drag: None,
            hover_idx: None,
            preview,
            icons: IconLoader::new(hwnd),
            launcher: crate::launcher::Launcher::new(hwnd),
            media: None,
            now_playing: Default::default(),
            icon_cache: HashMap::new(),
            icon_use_counter: 0,
            art_key: String::new(),
            win_cache: HashMap::new(),
            menu_open: false,
            peek_until: None,
            kb: None,
            kb_prev: HWND::default(),
            focus_ring: gfx_focus_ring,
            saver: false,
            stats: None,
            monitor_pin: None,
            wall_tint: None,
            editing: false,
            debug: std::env::var_os("GLASSDOCK_DEBUG").is_some(),
            pending: Vec::new(),
            first_layout: true,
            gfx,
        };
        dock.apply_config(true)?;
        dock.rescan();
        Ok(dock)
    }

    // ------------------------------------------------------------ config

    /// Aplica la configuración actual (geometría, vidrio, anclajes, sistema).
    pub fn apply_config(&mut self, first: bool) -> Result<()> {
        crate::icons::WINDOWS_LOGO.store(self.cfg.start_logo.eq_ignore_ascii_case("windows"), std::sync::atomic::Ordering::Relaxed);
        let mut sys_anim = windows_core::BOOL(1);
        unsafe {
            let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut sys_anim as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        }
        self.saver = self.cfg.power_saver && system::battery_saver_on();
        crate::anim::REDUCED_MOTION.store(!self.cfg.animations || !sys_anim.as_bool() || self.saver, std::sync::atomic::Ordering::Relaxed);
        let t = match self.cfg.theme {
            ThemeMode::System => 0,
            ThemeMode::Light => 1,
            ThemeMode::Dark => 2,
        };
        system::THEME_OVERRIDE.store(t, std::sync::atomic::Ordering::Relaxed);
        let dark = system::system_dark();
        if dark != self.dark {
            self.dark = dark;
            system::enable_dark_menus(dark);
        }
        unsafe {
            SetTimer(Some(self.hwnd), T_DOCKLETS, 10_000, None);
        }
        if self.media.is_none() && self.cfg.docklets.iter().any(|d| d.eq_ignore_ascii_case("media")) {
            self.media = Some(crate::media::Media::start(self.hwnd));
        }
        self.register_hotkeys();
        unsafe {
            if self.cfg.autohide == AutoHide::Off {
                let _ = KillTimer(Some(self.hwnd), T_EDGE);
            } else {
                SetTimer(Some(self.hwnd), T_EDGE, 100, None);
            }
        }
        system::set_autostart(self.cfg.start_with_windows);
        if self.cfg.hide_taskbar {
            system::hide_taskbar();
        } else {
            system::restore_taskbar();
        }
        let want_appbar = self.cfg.autohide == AutoHide::Off;
        if want_appbar && !self.appbar {
            system::appbar_register(self.hwnd);
            self.appbar = true;
        } else if !want_appbar && self.appbar {
            system::appbar_remove(self.hwnd);
            self.appbar = false;
        }
        self.sync_pins();
        self.position_window();
        self.rebuild_visuals()?;
        if !first {
            self.preview.hide();
        }
        self.first_layout = true;
        self.update_autohide(true);
        self.kick();
        Ok(())
    }

    fn sync_pins(&mut self) {
        let pins = self.cfg.pinned.clone();
        // Desanclar los que ya no están.
        for it in self.items.iter_mut().filter(|i| i.kind == ItemKind::App) {
            if it.pinned && !pins.iter().any(|p| p.eq_ignore_ascii_case(&it.path)) {
                it.pinned = false;
                if it.windows.is_empty() {
                    it.removing = true;
                    it.presence.target = 0.0;
                }
            }
        }
        let mut ordered: Vec<Item> = Vec::new();
        let mut invalid = false;
        for p in &pins {
            if let Some(i) = self.items.iter().position(|it| it.path.eq_ignore_ascii_case(p)) {
                let mut it = self.items.remove(i);
                it.pinned = true;
                it.removing = false;
                it.presence.target = 1.0;
                ordered.push(it);
            } else if !pin_valid(p) {
                crate::log(&format!("anclaje inválido descartado: {p}"));
                invalid = true;
            } else if let Ok(it) = self.make_item(p.clone(), shell::resolve_pin(p), true) {
                ordered.push(it);
            }
        }
        // Botón Inicio al principio (o se va si se desactivó).
        let start = self.items.iter().position(|i| i.kind == ItemKind::Start).map(|i| self.items.remove(i));
        match (self.cfg.start_button, start) {
            (true, Some(mut st)) => {
                st.removing = false;
                st.presence.target = 1.0;
                ordered.insert(0, st);
            }
            (true, None) => {
                if let Ok(st) = self.make_item(START_PATH.into(), AppId::default(), true) {
                    ordered.insert(0, st);
                }
            }
            (false, Some(mut st)) => {
                st.removing = true;
                st.presence.target = 0.0;
                ordered.insert(0, st);
            }
            (false, None) => {}
        }
        ordered.append(&mut self.items);
        // Docklets al final, en el orden de la config.
        let wanted: Vec<String> = self.cfg.docklets.iter().map(|d| format!("glassdock:{}", d.to_lowercase())).collect();
        for it in ordered.iter_mut().filter(|i| i.kind == ItemKind::Docklet) {
            if !wanted.contains(&it.path) {
                it.removing = true;
                it.presence.target = 0.0;
            }
        }
        for w in &wanted {
            if docklet_spec(w).is_none() {
                continue;
            }
            match ordered.iter().position(|i| &i.path == w) {
                Some(i) => {
                    let mut it = ordered.remove(i);
                    it.removing = false;
                    it.presence.target = 1.0;
                    ordered.push(it);
                }
                None => {
                    if let Ok(it) = self.make_item(w.clone(), AppId::default(), true) {
                        ordered.push(it);
                    }
                }
            }
        }
        // Grupos: [Inicio + ancladas] [abiertas] [docklets]
        let group = |i: &Item| match i.kind {
            ItemKind::Docklet => 2,
            _ if i.pinned => 0,
            _ => 1,
        };
        ordered.sort_by_key(|i| group(i));
        self.items = ordered;
        if invalid {
            self.save_pins();
        }
    }

    pub fn save_pins(&mut self) {
        self.cfg.pinned = self.items.iter().filter(|i| i.kind == ItemKind::App && i.pinned && !i.removing).map(|i| i.path.clone()).collect();
        self.save_config();
    }

    pub fn save_config(&mut self) -> bool {
        match self.cfg.save() {
            Ok(()) => {
                self.last_saved = self.cfg.to_toml();
                true
            }
            Err(e) => {
                crate::log(&format!("no se pudo guardar config.toml: {e}"));
                false
            }
        }
    }

    pub fn reload_config(&mut self) {
        let Ok(text) = std::fs::read_to_string(crate::config::path()) else { return };
        if text == self.last_saved {
            return;
        }
        self.cfg = Config::load();
        self.last_saved = text;
        let _ = self.apply_config(false);
    }

    // ------------------------------------------------------------ geometry

    pub fn position_window(&mut self) {
        let mon = match self.monitor_pin {
            Some(h) if self.cfg.monitor == MonitorMode::Follow => system::monitor_info(h),
            _ => system::primary_monitor(),
        };
        let s = mon.scale;
        let icon = self.cfg.icon_size * s;
        let pad = (icon * 0.17).round();
        let gap = (icon * 0.12).round();
        let margin = (6.0 * s).round();
        let thick = icon + pad * 2.0;
        let out = margin + thick + icon * (self.cfg.max_zoom - 1.0).max(0.55) + 46.0 * s;
        let out = out.ceil() as i32;
        let edge = self.cfg.edge;
        let reserve = (margin + thick + 4.0 * s).round() as i32;
        let edge_pos = if self.appbar {
            // Con la taskbar auto-oculta el sistema no la descuenta: apoyarse encima igual.
            let intr = system::taskbar_intrusion(&mon.rect, edge);
            let mut area = mon.rect;
            match edge {
                Edge::Bottom => area.bottom -= intr,
                Edge::Top => area.top += intr,
                Edge::Left => area.left += intr,
                Edge::Right => area.right -= intr,
            }
            let rc = system::appbar_set(self.hwnd, &area, edge, reserve);
            match edge {
                Edge::Bottom => rc.bottom.min(area.bottom),
                Edge::Top => rc.top.max(area.top),
                Edge::Left => rc.left.max(area.left),
                Edge::Right => rc.right.min(area.right),
            }
        } else {
            // Oculto por defecto: flota sobre las apps y la barra de tareas, pegado
            // al borde físico, así llevar el mouse abajo de todo lo despliega.
            // La taskbar de Win11 queda siempre por encima: apoyarse sobre ella.
            let intr = system::taskbar_intrusion(&mon.rect, edge);
            match edge {
                Edge::Bottom => mon.rect.bottom - intr,
                Edge::Top => mon.rect.top + intr,
                Edge::Left => mon.rect.left + intr,
                Edge::Right => mon.rect.right - intr,
            }
        };
        let win = match edge {
            Edge::Bottom => RECT { left: mon.rect.left, top: edge_pos - out, right: mon.rect.right, bottom: edge_pos },
            Edge::Top => RECT { left: mon.rect.left, top: edge_pos, right: mon.rect.right, bottom: edge_pos + out },
            Edge::Left => RECT { left: edge_pos, top: mon.work.top, right: edge_pos + out, bottom: mon.work.bottom },
            Edge::Right => RECT { left: edge_pos - out, top: mon.work.top, right: edge_pos, bottom: mon.work.bottom },
        };
        let (w, h) = ((win.right - win.left) as f32, (win.bottom - win.top) as f32);
        let along_len = if matches!(edge, Edge::Bottom | Edge::Top) { w } else { h };
        self.geo = Geo {
            edge,
            w,
            h,
            along_center: along_len / 2.0,
            along_min: 0.0,
            along_max: along_len,
            s,
            icon,
            pad,
            gap,
            margin,
            thick,
            win,
            mon: mon.rect,
        };
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), win.left, win.top, win.right - win.left, win.bottom - win.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        self.region = RECT::default();
        self.first_layout = true;
    }

    fn glass_style(&self, shadow: bool) -> GlassStyle {
        GlassStyle {
            blur: self.cfg.glass_blur,
            saturation: self.cfg.glass_saturation,
            tint: self.cfg.glass_tint,
            dark: self.dark,
            shadow,
            vertical: self.geo.vertical(),
            rim: self.cfg.glass_rim,
            tree: false,
            tint_rgb: if self.cfg.adaptive_tint { self.wall_tint } else { None },
        }
    }

    /// Recrea todo lo que depende de escala / tema.
    pub fn rebuild_visuals(&mut self) -> Result<()> {
        let g = self.geo;
        self.wall_tint = if self.cfg.adaptive_tint { system::wallpaper_tint(self.cfg.edge) } else { None };
        let radius = (g.thick * 0.40).round();
        let glass = Glass::new(&self.gfx, radius, g.s, self.glass_style(true))?;
        self.layer_glass.Children()?.RemoveAll()?;
        self.layer_glass.Children()?.InsertAtTop(&glass.root)?;
        self.glass = glass;

        let sep_c = if self.dark { color(70, 255, 255, 255) } else { color(60, 0, 0, 0) };
        self.sep.SetBrush(&self.gfx.color_brush(sep_c)?)?;
        self.layer_glass.Children()?.InsertAtTop(&self.sep)?;
        self.sep2.SetBrush(&self.gfx.color_brush(sep_c)?)?;
        self.layer_glass.Children()?.InsertAtTop(&self.sep2)?;

        // Punto indicador: círculo nítido, estirable con nine-grid.
        let d = (5.0 * g.s).round().max(4.0);
        self.dot_surface = self.gfx.surface(d as i32, d as i32)?;
        let dot_c = if self.dark { rgba(1.0, 1.0, 1.0, 0.92) } else { rgba(0.0, 0.0, 0.0, 0.72) };
        self.gfx.draw(&self.dot_surface, |dc| unsafe {
            if let Ok(b) = dc.CreateSolidColorBrush(&dot_c, None) {
                dc.FillEllipse(&windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE { point: v2(d / 2.0, d / 2.0), radiusX: d / 2.0, radiusY: d / 2.0 }, &b);
            }
        })?;
        // Glow: núcleo + halo suave (no se estira).
        let gd = (d * 3.2).round();
        self.glow_surface = self.gfx.surface(gd as i32, gd as i32)?;
        let glow_rgb = if self.dark { (1.0, 1.0, 1.0) } else { (0.0, 0.0, 0.0) };
        self.gfx.draw(&self.glow_surface, |dc| unsafe {
            for k in 0..8 {
                let t = k as f32 / 8.0;
                let r = gd / 2.0 * (1.0 - t);
                let a = 0.06 + 0.5 * t * t;
                if let Ok(b) = dc.CreateSolidColorBrush(&rgba(glow_rgb.0, glow_rgb.1, glow_rgb.2, a), None) {
                    dc.FillEllipse(&windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE { point: v2(gd / 2.0, gd / 2.0), radiusX: r, radiusY: r }, &b);
                }
            }
        })?;
        // Ondita del click: aro fino.
        let rs = (g.icon * 1.6).round();
        let ring = self.gfx.surface(rs as i32, rs as i32)?;
        self.gfx.draw(&ring, |dc| unsafe {
            if let Ok(b) = dc.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 0.9), None) {
                dc.DrawEllipse(&windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE { point: v2(rs / 2.0, rs / 2.0), radiusX: rs / 2.0 - 2.0 * g.s, radiusY: rs / 2.0 - 2.0 * g.s }, &b, 2.0 * g.s, None);
            }
        })?;
        self.ripple.SetBrush(&self.gfx.surface_brush(&ring)?)?;
        self.focus_ring.SetBrush(&self.gfx.surface_brush(&ring)?)?;
        let ng_inset = d / 2.0 - 0.5;
        for it in &self.items {
            it.dot.SetBrush(&self.dot_brush(ng_inset)?)?;
        }
        self.refresh_icons();

        // Tooltip
        self.layer_top.Children()?.RemoveAll()?;
        self.stats = None;
        let pad = (10.0 * g.s).round();
        let th = (13.0 * g.s * 1.33).ceil() + pad;
        let tip_glass = Glass::new(&self.gfx, th / 2.0, g.s, GlassStyle { vertical: false, ..self.glass_style(true) })?;
        let root = self.gfx.container()?;
        root.Children()?.InsertAtTop(&tip_glass.root)?;
        let text = self.gfx.sprite()?;
        root.Children()?.InsertAtTop(&text)?;
        root.SetOpacity(0.0)?;
        self.layer_top.Children()?.InsertAtTop(&root)?;
        self.layer_top.Children()?.InsertAtTop(&self.ripple)?;
        self.layer_top.Children()?.InsertAtTop(&self.focus_ring)?;
        self.tooltip = Some(Tooltip { root, glass: tip_glass, text, label: String::new(), alpha: Spring::new(0.0, 22.0, 1.0), tw: 0.0, th, pad });
        self.first_layout = true;
        Ok(())
    }

    pub fn set_theme(&mut self) {
        let dark = system::system_dark();
        if dark != self.dark {
            self.dark = dark;
            system::enable_dark_menus(dark);
            let _ = self.rebuild_visuals();
            self.preview.hide();
            self.kick();
        }
    }

    // ------------------------------------------------------------ items

    fn make_item(&mut self, path: String, id: AppId, pinned: bool) -> Result<Item> {
        let tile = self.gfx.container()?;
        let (shadow, body, icon, shine) = (self.gfx.sprite()?, self.gfx.sprite()?, self.gfx.sprite()?, self.gfx.sprite()?);
        let spec = self.gfx.sprite()?;
        for v in [&shadow, &body, &icon, &shine, &spec] {
            v.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
            tile.Children()?.InsertAtTop(v)?;
        }
        spec.SetOpacity(0.0)?;
        let refl = self.gfx.sprite()?;
        refl.SetOpacity(0.0)?;
        let dot = self.gfx.sprite()?;
        dot.SetOpacity(0.0)?;
        let d = (5.0 * self.geo.s).round().max(4.0);
        dot.SetBrush(&self.dot_brush(d / 2.0 - 0.5)?)?;
        let dot_clip = self.gfx.comp.CreateRectangleClip()?;
        dot.SetClip(&dot_clip)?;
        self.layer_icons.Children()?.InsertAtTop(&refl)?;
        self.layer_icons.Children()?.InsertAtTop(&tile)?;
        self.layer_icons.Children()?.InsertAtTop(&dot)?;
        let name = if path == START_PATH { "Inicio".to_string() } else { std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() };
        let kind = if path == START_PATH {
            ItemKind::Start
        } else if path.starts_with("glassdock:") {
            ItemKind::Docklet
        } else {
            ItemKind::App
        };
        let launch = if kind == ItemKind::App { crate::launcher::resolve(&path) } else { crate::launcher::LaunchSpec::Shell(String::new()) };
        let mut it = Item {
            kind,
            launch,
            glyph: String::new(),
            pending_pid: None,
            path,
            id,
            pinned,
            name,
            windows: Vec::new(),
            tile,
            shadow,
            body,
            icon,
            shine,
            spec,
            spec_brush: None,
            refl,
            dot,
            dot_clip,
            has_icon: false,
            poof: None,
            attn: None,
            presence: Spring::new(0.0, 18.0, 0.9),
            press: Spring::new(1.0, 30.0, 0.7),
            gap: Spring::new(0.0, 26.0, 0.85),
            off_a: Spring::new(0.0, 20.0, 0.8),
            off_o: Spring::new(0.0, 20.0, 0.8),
            dot_w: Spring::new(0.0, 20.0, 0.8),
            dot_a: Spring::new(0.0, 14.0, 1.0),
            bounce: None,
            removing: false,
            start: 0.0,
            width: 0.0,
            size: 0.0,
            center: 0.0,
            lift: 0.0,
        };
        it.presence.target = 1.0;
        if self.first_layout {
            it.presence.snap(1.0);
        }
        let _ = it.tile.SetSize(v2(self.tile_px(), self.tile_px()));
        if it.kind == ItemKind::Docklet {
            if let Some((spec, tip)) = docklet_spec(&it.path) {
                it.glyph = spec;
                it.name = tip;
            }
        }
        let key = it.icon_key();
        if self.icon_cache.contains_key(&key) {
            let used = self.next_icon_use();
            if let Some(art) = self.icon_cache.get_mut(&key) {
                art.last_used = used;
            }
        }
        if let Some(art) = self.icon_cache.get(&key) {
            self.apply_art(&mut it, art);
            it.has_icon = true;
            it.name = art.name.clone();
        } else {
            self.request_icon(&it);
        }
        Ok(it)
    }

    /// Lado del ícono en px con el zoom máximo (se dibuja una vez a ese tamaño).
    fn tile_px(&self) -> f32 {
        (self.geo.icon * self.cfg.max_zoom).ceil()
    }

    /// Parámetros efectivos del efecto (en modo nativo, sólo la sombra).
    fn fx(&self) -> crate::config::IconGlass {
        let mut fx = self.cfg.icons.clone();
        fx.overrides.clear();
        if fx.style == IconStyle::Native {
            fx.color_opacity = 1.0;
            fx.saturation = 1.0;
            fx.bevel = 0.0;
            fx.specular = 0.0;
            fx.gloss = 0.0;
            fx.glass_body = 0.0;
        }
        fx
    }

    fn request_icon(&self, it: &Item) {
        let custom = self.cfg.icons.overrides.iter().find(|(k, _)| k.eq_ignore_ascii_case(&it.path)).map(|(_, v)| v.clone()).or_else(|| self.icon_pack_lookup(it));
        self.icons.request(it.icon_key(), it.icon_candidates(), custom, self.fx());
    }

    /// Busca el ícono de un ítem en la carpeta de pack (si hay una configurada).
    fn icon_pack_lookup(&self, it: &Item) -> Option<String> {
        if self.cfg.icon_pack.is_empty() || it.kind != ItemKind::App {
            return None;
        }
        let dir = std::path::Path::new(&self.cfg.icon_pack);
        let mut names = Vec::new();
        if let Some(e) = it.exe() {
            if let Some(stem) = std::path::Path::new(&e).file_stem() {
                names.push(stem.to_string_lossy().to_lowercase());
            }
        }
        if let Some(a) = it.aumid() {
            names.push(a.to_lowercase().replace('!', "_"));
            if let Some((pfn, _)) = a.split_once('!') {
                names.push(pfn.split('_').next().unwrap_or(pfn).to_lowercase());
            }
        }
        names.push(it.name.to_lowercase());
        let rd = std::fs::read_dir(dir).ok()?;
        let files: Vec<std::path::PathBuf> = rd.flatten().map(|e| e.path()).collect();
        for n in names {
            for ext in ["png", "ico", "jpg", "svg"] {
                if let Some(f) = files.iter().find(|f| f.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == n) && f.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext))) {
                    return Some(f.to_string_lossy().into_owned());
                }
            }
        }
        None
    }

    fn apply_art(&self, it: &mut Item, art: &IconArt) {
        let g = &self.gfx;
        // Luz dinámica: gradiente radial recortado a la silueta.
        if self.cfg.dynamic_light && !self.saver && self.cfg.icons.style == IconStyle::Glass {
            let rb = g.comp.CreateRadialGradientBrush();
            if let (Ok(rb), Ok(mask), Ok(m)) = (rb, g.surface_brush(&art.mask), g.comp.CreateMaskBrush()) {
                let _ = rb.SetEllipseRadius(v2(0.55, 0.55));
                if let Ok(stops) = rb.ColorStops() {
                    for (o, a) in [(0.0f32, 150u8), (0.5, 40), (1.0, 0)] {
                        if let Ok(st) = g.comp.CreateColorGradientStopWithOffsetAndColor(o, color(a, 255, 255, 255)) {
                            let _ = stops.Append(&st);
                        }
                    }
                }
                let _ = m.SetSource(&rb);
                let _ = m.SetMask(&mask);
                let _ = it.spec.SetBrush(&m);
                it.spec_brush = Some(rb);
            }
        } else {
            it.spec_brush = None;
            let _ = it.spec.SetOpacity(0.0);
        }
        if let Ok(b) = g.surface_brush(&art.color) {
            let _ = it.refl.SetBrush(&b);
        }
        if let Ok(b) = g.surface_brush(&art.shadow) {
            let _ = it.shadow.SetBrush(&b);
        }
        if let Ok(b) = g.surface_brush(&art.color) {
            let _ = it.icon.SetBrush(&b);
        }
        if let Ok(b) = g.surface_brush(&art.shine) {
            let _ = it.shine.SetBrush(&b);
        }
        // Vidrio real dentro de la silueta: fondo desenfocado recortado con la máscara.
        let body = self.cfg.icons.glass_body;
        if body > 0.01 && self.cfg.icons.style == IconStyle::Glass {
            let tint = if self.dark { [1.0, 1.0, 1.0, 0.06] } else { [1.0, 1.0, 1.0, 0.18] };
            let brush = g.glass_brush(self.cfg.glass_blur * self.geo.s * 0.5, self.cfg.glass_saturation, tint);
            if let (Ok(src), Ok(mask), Ok(m)) = (brush, g.surface_brush(&art.mask), g.comp.CreateMaskBrush()) {
                let _ = m.SetSource(&src);
                let _ = m.SetMask(&mask);
                let _ = it.body.SetBrush(&m);
            }
            let _ = it.body.SetOpacity(body);
        } else {
            let _ = it.body.SetOpacity(0.0);
        }
    }

    fn make_art(&self, l: &crate::iconfx::Layers) -> Option<IconArt> {
        let size = self.tile_px() as i32;
        let mk = |px: &[u8]| self.gfx.icon_surface(px, ICON_PX, ICON_PX, size);
        match (mk(&l.mask), mk(&l.color), mk(&l.shine), mk(&l.shadow)) {
            (Ok(mask), Ok(color), Ok(shine), Ok(shadow)) => Some(IconArt { mask, color, shine, shadow, name: String::new(), last_used: 0 }),
            _ => {
                crate::log("icon_surface: error creando capas");
                None
            }
        }
    }

    /// Estilo / tema / escala / perillas cambiaron: volver a procesar los íconos.
    fn refresh_icons(&mut self) {
        let key = format!("{:?}|{}|{}|{}|{}|{}|{}|{}", self.cfg.icons, self.dark, self.tile_px(), self.cfg.glass_blur, self.cfg.glass_saturation, self.cfg.icon_pack, self.cfg.dynamic_light, self.saver);
        if key == self.art_key {
            return;
        }
        self.art_key = key;
        self.icon_cache.clear();
        let st = self.tile_px();
        for it in &self.items {
            let _ = it.tile.SetSize(v2(st, st));
            self.request_icon(it);
        }
    }

    fn next_icon_use(&mut self) -> u64 {
        self.icon_use_counter = self.icon_use_counter.saturating_add(1);
        self.icon_use_counter
    }

    fn touch_live_icon_cache(&mut self) {
        let live: HashSet<String> = self.items.iter().map(Item::icon_key).collect();
        let mut entries: Vec<(String, u64)> = self.icon_cache.iter().map(|(key, art)| (key.clone(), art.last_used)).collect();
        touch_live(&mut entries, &live, &mut self.icon_use_counter);
        for (key, last_used) in entries {
            if live.contains(&key) {
                if let Some(art) = self.icon_cache.get_mut(&key) {
                    art.last_used = last_used;
                }
            }
        }
    }

    /// Quita las superficies de caché que ya no usa ningún ítem, salvo las ocho más recientes.
    fn prune_icon_cache(&mut self) {
        self.touch_live_icon_cache();
        let live: HashSet<String> = self.items.iter().map(Item::icon_key).collect();
        let mut by_recency: Vec<(u64, String)> = self.icon_cache.iter().map(|(key, art)| (art.last_used, key.clone())).collect();
        by_recency.sort_by_key(|(used, _)| *used);
        let keys: Vec<String> = by_recency.into_iter().map(|(_, key)| key).collect();
        for key in orphans_to_evict(&keys, &live, ORPHAN_KEEP) {
            self.icon_cache.remove(&key);
        }
    }

    /// Resultados del hilo de íconos.
    pub fn on_icons(&mut self) {
        let live: HashSet<String> = self.items.iter().map(Item::icon_key).collect();
        while let Ok(l) = self.icons.rx.try_recv() {
            if !should_cache_icon_result(&l.key, &live) {
                continue;
            }
            let art = l.layers.as_ref().and_then(|ly| self.make_art(ly));
            if l.layers.is_none() {
                crate::log(&format!("sin pixels: {}", l.key));
            }
            for it in self.items.iter_mut().filter(|i| i.icon_key() == l.key) {
                if !l.name.is_empty() && it.kind != ItemKind::Docklet {
                    it.name = l.name.clone();
                }
            }
            if let Some(mut art) = art {
                art.last_used = self.next_icon_use();
                let mut items = std::mem::take(&mut self.items);
                for it in items.iter_mut().filter(|i| i.icon_key() == l.key) {
                    self.apply_art(it, &art);
                }
                self.items = items;
                for it in self.items.iter_mut().filter(|i| i.icon_key() == l.key) {
                    it.has_icon = true;
                }
                art.name = l.name;
                self.icon_cache.insert(l.key, art);
            }
        }
        self.prune_icon_cache();
        self.kick();
    }

    /// Capas ya procesadas (máscara, color, brillo, sombra) de los primeros íconos,
    /// para el preview de la ventana de configuración.
    pub fn preview_arts(&self, max: usize) -> Vec<[CompositionDrawingSurface; 4]> {
        self.items
            .iter()
            .filter(|i| !i.removing)
            .filter_map(|i| self.icon_cache.get(&i.icon_key()))
            .take(max)
            .map(|a| [a.mask.clone(), a.color.clone(), a.shine.clone(), a.shadow.clone()])
            .collect()
    }

    /// Nombres visibles de las apps ancladas (ruta → nombre).
    pub fn pin_names(&self) -> std::collections::HashMap<String, String> {
        self.items.iter().filter(|i| i.kind == ItemKind::App).map(|i| (i.path.to_lowercase(), i.name.clone())).collect()
    }

    pub fn tile_size(&self) -> f32 {
        self.tile_px()
    }

    /// Ícono personalizado para una app (None = volver al original).
    pub fn set_custom_icon(&mut self, path: &str, image: Option<String>) {
        self.cfg.icons.overrides.retain(|k, _| !k.eq_ignore_ascii_case(path));
        if let Some(img) = image {
            self.cfg.icons.overrides.insert(path.to_string(), img);
        }
        self.save_config();
        self.art_key.clear();
        self.refresh_icons();
    }

    /// Re-enumera las ventanas abiertas y las agrupa por app.
    pub fn rescan(&mut self) {
        let own = [self.hwnd, self.preview.hwnd];
        let mut wins: Vec<HWND> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(enum_proc), LPARAM(&mut wins as *mut _ as isize));
        }
        wins.retain(|w| !own.contains(w) && shell::is_app_window(*w));
        if self.cfg.current_desktop_only {
            wins.retain(|w| shell::on_current_desktop(*w));
        }

        let mut cache = std::mem::take(&mut self.win_cache);
        let mut next_cache = HashMap::new();
        for it in &mut self.items {
            it.windows.clear();
        }
        for w in wins {
            let id = cache.remove(&(w.0 as isize)).unwrap_or_else(|| shell::window_app(w));
            next_cache.insert(w.0 as isize, id.clone());
            let exe_name = id.exe.as_deref().and_then(|e| e.rsplit('\\').next()).unwrap_or("").to_string();
            if self.cfg.exclude.iter().any(|x| x.eq_ignore_ascii_case(&exe_name)) {
                continue;
            }
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
            let by_pid = self.items.iter().position(|it| it.pending_pid.is_some_and(|(p, t)| p == pid && pid != 0 && t.elapsed().as_secs() < 10));
            if let Some(i) = by_pid {
                self.items[i].pending_pid = None;
            }
            let idx = by_pid
                .or_else(|| self.items.iter().position(|it| !it.removing && it.id.aumid.is_some() && it.id.aumid == id.aumid))
                .or_else(|| self.items.iter().position(|it| !it.removing && it.id.exe.is_some() && it.id.exe == id.exe))
                // Misma app empaquetada con otro nombre de app (p. ej. Xbox: "…!App" vs "…!Appl").
                .or_else(|| {
                    let pfn = id.aumid.as_deref().and_then(|a| a.split_once('!')).map(|(p, _)| p)?;
                    self.items.iter().position(|it| !it.removing && it.id.aumid.as_deref().and_then(|a| a.split_once('!')).is_some_and(|(p, _)| p == pfn))
                });
            let idx = match idx {
                Some(i) => i,
                None => {
                    if !self.cfg.show_running {
                        continue;
                    }
                    let Some(path) = unpinned_path(&id) else { continue };
                    let Ok(it) = self.make_item(path, id.clone(), false) else { continue };
                    let at = self.first_docklet();
                    self.items.insert(at, it);
                    at
                }
            };
            self.items[idx].windows.push(w);
        }
        self.win_cache = next_cache;
        if std::env::var_os("GLASSDOCK_DEBUG").is_some() {
            for it in &self.items {
                crate::log(&format!("item {:?} pinned={} win={} icon={} rm={} p={:.2} id={:?}", it.path, it.pinned, it.windows.len(), it.has_icon, it.removing, it.presence.value, it.id));
            }
            crate::log("--");
        }

        let fg = shell::foreground_root();
        let start_open = shell::start_menu_open() || crate::launchpad::START_OPEN.load(std::sync::atomic::Ordering::Relaxed);
        let d = (5.0 * self.geo.s).round().max(4.0);
        for it in &mut self.items {
            let running = !it.windows.is_empty();
            // Red de seguridad: todo lo que se está quitando tiene que tender a 0.
            if !running && !it.pinned && (!it.removing || it.presence.target > 0.0) {
                it.removing = true;
                it.presence.target = 0.0;
            }
            if running && it.removing {
                it.removing = false;
                it.presence.target = 1.0;
            }
            if running && it.bounce.is_some() {
                // se detiene al terminar el salto en curso (ver tick)
            }
            if it.kind == ItemKind::Start {
                it.dot_a.target = if start_open { 1.0 } else { 0.0 };
                it.dot_w.target = d * 2.6;
                continue;
            }
            it.dot_a.target = if running { 1.0 } else { 0.0 };
            it.dot_w.target = if it.windows.contains(&fg) { d * 2.6 } else { d };
        }
        if self.preview.visible() {
            let key = self.preview.app_key.clone();
            if let Some(i) = self.items.iter().position(|it| it.path == key) {
                if self.items[i].windows.is_empty() {
                    self.preview.hide();
                } else if self.items[i].windows != self.preview.windows() {
                    self.show_preview(i);
                }
            }
        }
        self.kick();
    }

    // ------------------------------------------------------------ frame loop

    pub fn kick(&mut self) {
        self.clock.start();
    }

    pub fn tick(&mut self) {
        self.clock.ack();
        let mut now = 0i64;
        unsafe {
            let _ = QueryPerformanceCounter(&mut now);
        }
        let mut dt = if self.last_qpc == 0 { 1.0 / 60.0 } else { ((now - self.last_qpc) as f64 / self.qpf) as f32 };
        self.last_qpc = now;
        dt = dt.clamp(0.0, 1.0 / 20.0);

        let mut anim = false;
        self.hover.target = if self.mouse_active() { 1.0 } else { 0.0 };
        anim |= self.hover.step(dt);
        anim |= self.hidden.step(dt);
        anim |= self.end_gap.step(dt);
        anim |= self.sep_presence.step(dt);
        anim |= self.light.step(dt);
        anim |= self.preview.step(dt);

        let has_unpinned = self.items.iter().any(|i| !i.pinned && !i.removing);
        let has_pinned = self.items.iter().any(|i| i.pinned && i.kind != ItemKind::Docklet && !i.removing);
        let has_docklets = self.items.iter().any(|i| i.kind == ItemKind::Docklet && !i.removing);
        self.sep_presence.target = if has_unpinned && has_pinned { 1.0 } else { 0.0 };
        self.sep2_presence.target = if has_docklets && (has_pinned || has_unpinned) { 1.0 } else { 0.0 };
        anim |= self.sep2_presence.step(dt);

        for it in &mut self.items {
            anim |= it.presence.step(dt);
            anim |= it.press.step(dt);
            anim |= it.gap.step(dt);
            anim |= it.off_a.step(dt);
            anim |= it.off_o.step(dt);
            anim |= it.dot_w.step(dt);
            anim |= it.dot_a.step(dt);
            if let Some(t) = it.poof.as_mut() {
                *t += dt / 0.32;
                if *t >= 1.0 {
                    it.poof = None;
                    it.presence.snap(0.0);
                }
                anim = true;
            }
            if let Some(t) = it.attn.as_mut() {
                *t += dt;
                if *t > 1.8 {
                    it.attn = None;
                    it.lift = 0.0;
                } else if it.bounce.is_none() {
                    let hop = 0.45;
                    it.lift = ((*t % hop) / hop * std::f32::consts::PI).sin() * self.geo.icon * 0.22;
                }
                anim = true;
            }
            if let Some(t) = it.bounce.as_mut() {
                let hop = 0.62;
                let prev = (*t / hop).floor();
                *t += dt;
                let cur = (*t / hop).floor();
                if cur > prev && (!it.windows.is_empty() || *t > 5.0) {
                    it.bounce = None;
                    it.lift = 0.0;
                } else {
                    let ph = (*t % hop) / hop;
                    it.lift = (ph * std::f32::consts::PI).sin().powf(0.9) * self.geo.icon * 0.42;
                }
                anim = true;
            }
        }
        // Quitar los que terminaron de desaparecer.
        let removing_final = self.items.iter().any(|it| it.removing && it.poof.is_none() && it.presence.value < 0.01 && it.presence.target == 0.0);
        if removing_final {
            // Actualizar mientras los ítems que salen aún forman parte de `self.items`.
            self.touch_live_icon_cache();
        }
        let mut removed = false;
        self.items.retain(|it| {
            let keep = !(it.removing && it.poof.is_none() && it.presence.value < 0.01 && it.presence.target == 0.0);
            if !keep {
                if let (Ok(p1), Ok(p2)) = (it.tile.Parent(), it.dot.Parent()) {
                    let _ = p1.Children().and_then(|c| c.Remove(&it.tile));
                    let _ = p2.Children().and_then(|c| c.Remove(&it.dot));
                }
                removed = true;
            }
            keep
        });
        if removed {
            self.prune_icon_cache();
            self.hover_idx = None;
            self.press_idx = None;
            if let Some(d) = &self.drag {
                if d.idx >= self.items.len() {
                    self.drag = None;
                }
            }
        }

        if let Some((t, _, _, _)) = self.ripple_t.as_mut() {
            *t += dt / 0.45;
            anim = true;
        }
        anim |= self.layout(dt);
        self.update_stats(dt, anim);
        self.update_region();
        if !anim {
            self.clock.stop();
            self.gfx.trim();
            if self.debug {
                self.dump_state();
            }
        }
    }

    /// Estado para pruebas E2E (sólo con GLASSDOCK_DEBUG): %APPDATA%/GlassDock/state.json
    fn dump_state(&self) {
        let g = &self.geo;
        let tip = self.tooltip.as_ref().filter(|t| t.alpha.value > 0.5).map(|t| t.label.clone()).unwrap_or_default();
        let (px, py, pw, ph) = g.rect(self.pill_l.value, self.pill_r.value, g.margin, g.margin + g.thick);
        let items: Vec<String> = self
            .items
            .iter()
            .map(|it| {
                let (x, y) = g.to_win(it.center, g.margin + g.pad + it.size / 2.0);
                format!(
                    "{{\"name\":{:?},\"path\":{:?},\"kind\":\"{:?}\",\"pinned\":{},\"windows\":{},\"icon\":{},\"size\":{:.1},\"bouncing\":{},\"attn\":{},\"x\":{},\"y\":{}}}",
                    it.name, it.path, it.kind, it.pinned, it.windows.len(), it.has_icon, it.size, it.bounce.is_some(), it.attn.is_some(), g.win.left + x as i32, g.win.top + y as i32
                )
            })
            .collect();
        let s = format!(
            "{{\"indicator\":\"{:?}\",\"mouse\":{},\"last_a\":{:.1},\"hover_idx\":{},\"hidden\":{},\"fullscreen\":{},\"hover\":{:.2},\"preview\":{},\"preview_app\":{:?},\"preview_cards\":{},\"menu_open\":{},\"tooltip\":{:?},\"pill\":[{},{},{},{}],\"region\":[{},{},{},{}],\"items\":[{}]}}",
            self.cfg.indicator,
            self.mouse.map(|(a, o)| format!("[{},{}]", a as i32, o as i32)).unwrap_or("null".into()),
            self.last_a,
            self.hover_idx.map(|i| i.to_string()).unwrap_or("null".into()),
            self.hidden.value > 0.5,
            self.fullscreen,
            self.hover.value,
            self.preview.visible(),
            self.preview.app_key,
            self.preview.windows().len(),
            self.menu_open,
            tip,
            g.win.left + px as i32,
            g.win.top + py as i32,
            pw as i32,
            ph as i32,
            g.win.left + self.region.left,
            g.win.top + self.region.top,
            g.win.left + self.region.right,
            g.win.top + self.region.bottom,
            items.join(",")
        );
        let _ = std::fs::write(crate::config::dir().join("state.json"), s);
    }

    fn mouse_active(&self) -> bool {
        if self.drag.is_some() || self.ext_drag.is_some() || self.kb.is_some() {
            return true;
        }
        if self.hidden.target > 0.5 || self.menu_open {
            return false;
        }
        let Some((a, o)) = self.mouse else { return false };
        let g = &self.geo;
        let top = g.margin + g.thick + g.icon * (self.cfg.max_zoom - 1.0) * self.hover.value;
        a >= self.pill_l.value && a <= self.pill_r.value && o >= 0.0 && o <= top
    }

    /// Posición de inserción (en índices de `items`) para un punto a lo largo del dock.
    fn insertion(&self, a: f32, skip: Option<usize>) -> usize {
        let min = if self.items.first().is_some_and(|i| i.kind == ItemKind::Start) { 1 } else { 0 };
        self.insertion_raw(a, skip).max(min).min(self.first_docklet())
    }

    fn first_docklet(&self) -> usize {
        self.items.iter().position(|i| i.kind == ItemKind::Docklet).unwrap_or(self.items.len())
    }

    /// Actualiza los íconos generados de los docklets (hora, volumen, batería…).
    pub fn refresh_docklets(&mut self) {
        let saver = self.cfg.power_saver && system::battery_saver_on();
        if saver != self.saver {
            let _ = self.apply_config(false);
        }
        let mut changed = Vec::new();
        for it in self.items.iter_mut().filter(|i| i.kind == ItemKind::Docklet && !i.removing) {
            if let Some((spec, tip)) = docklet_spec(&it.path) {
                it.name = tip;
                if spec != it.glyph {
                    it.glyph = spec;
                    changed.push(it.icon_key());
                }
            }
        }
        for key in changed {
            self.icon_cache.remove(&key);
            if let Some(it) = self.items.iter().find(|i| i.icon_key() == key) {
                self.request_icon(it);
            }
        }
    }

    /// Cambió lo que se está reproduciendo.
    pub fn on_media(&mut self) {
        if let Some(m) = &self.media {
            while let Ok(np) = m.rx.try_recv() {
                self.now_playing = np;
            }
        }
        MEDIA_STATE.with(|s| *s.borrow_mut() = self.now_playing.clone());
        self.refresh_docklets();
        self.kick();
    }

    fn docklet_click(&mut self, i: usize) {
        let name = self.items[i].path.trim_start_matches("glassdock:").to_string();
        match name.as_str() {
            "desktop" => shell::send_keys(&[VK_LWIN, VIRTUAL_KEY(b'D' as u16)]),
            "clock" => shell::send_keys(&[VK_LWIN, VIRTUAL_KEY(b'N' as u16)]),
            "volume" => {
                crate::sysinfo::toggle_mute();
                self.refresh_docklets();
            }
            "battery" => shell::launch("ms-settings:batterysaver", None),
            "trash" => shell::launch("shell:RecycleBinFolder", None),
            "media" => {
                if let Some(m) = &self.media {
                    m.send(crate::media::Cmd::PlayPause);
                }
            }
            "launchpad" => self.pending.push(Action::Launchpad),
            n if n.starts_with("stack:") => self.pending.push(Action::Stack(i)),
            _ => {}
        }
    }

    fn insertion_raw(&self, a: f32, skip: Option<usize>) -> usize {
        let mut idx = self.items.len();
        for (i, it) in self.items.iter().enumerate() {
            if Some(i) == skip || it.removing {
                continue;
            }
            if a < it.center {
                idx = i;
                break;
            }
        }
        idx
    }

    fn layout(&mut self, dt: f32) -> bool {
        let g = self.geo;
        let unit = g.unit();
        let z = self.cfg.max_zoom;
        let range = self.cfg.zoom_range * unit;
        let h = self.hover.value;
        if let Some((a, _)) = self.mouse {
            if self.hidden.target < 0.5 {
                self.last_a = a;
            }
        }
        if let Some(a) = self.ext_drag {
            self.last_a = a;
        }
        if let Some(i) = self.kb {
            if let Some(it) = self.items.get(i) {
                self.last_a = it.start + it.width / 2.0;
                self.hover_idx = Some(i);
            }
        }
        let dragging = self.drag.as_ref().map(|d| d.idx);

        // Gaps de inserción (drag interno o archivos arrastrados)
        let insert_at = match (&self.drag, self.ext_drag) {
            (Some(d), _) if !d.remove => Some(self.insertion(self.last_a, Some(d.idx))),
            (None, Some(a)) => Some(self.insertion(a, None)),
            _ => None,
        };
        let mut end_gap_target = 0.0;
        for (i, it) in self.items.iter_mut().enumerate() {
            it.gap.target = if insert_at == Some(i) { unit } else { 0.0 };
        }
        if insert_at == Some(self.items.len()) {
            end_gap_target = unit;
        }
        self.end_gap.target = end_gap_target;

        // Slots base (sin zoom)
        let n_pinned = self.items.iter().filter(|i| i.pinned && i.kind != ItemKind::Docklet).count();
        let first_dock = self.first_docklet();
        let sep_unit = g.gap * 2.0 + g.s;
        struct Slot {
            item: Option<usize>,
            base: f32,
            gap: f32,
        }
        let mut slots: Vec<Slot> = Vec::with_capacity(self.items.len() + 1);
        for (i, it) in self.items.iter().enumerate() {
            if i == n_pinned {
                slots.push(Slot { item: None, base: sep_unit * self.sep_presence.value, gap: 0.0 });
            }
            if i == first_dock && i > 0 {
                slots.push(Slot { item: None, base: sep_unit * self.sep2_presence.value, gap: -1.0 });
            }
            let base = if Some(i) == dragging { 0.0 } else { unit * it.presence.value };
            slots.push(Slot { item: Some(i), base, gap: it.gap.value });
        }
        if n_pinned == self.items.len() {
            slots.push(Slot { item: None, base: sep_unit * self.sep_presence.value, gap: 0.0 });
        }
        // gap -1 marca el segundo separador (antes de los docklets).
        let is_sep2: Vec<bool> = slots.iter().map(|s| s.gap < 0.0).collect();
        for s in slots.iter_mut() {
            if s.gap < 0.0 {
                s.gap = 0.0;
            }
        }
        let total: f32 = slots.iter().map(|s| s.base + s.gap).sum::<f32>() + self.end_gap.value;
        let off = self.cfg.offset * g.s;
        let edge_gap = 16.0 * g.s + g.pad;
        let a0 = match self.cfg.align {
            Align::Center => g.along_center - total / 2.0 + off,
            Align::Start => g.along_min + edge_gap + off,
            Align::End => g.along_max - edge_gap - total + off,
        }
        .clamp(g.along_min + g.pad, (g.along_max - g.pad - total).max(g.along_min + g.pad));

        // Magnificación (coseno elevado)
        let mut widths = Vec::with_capacity(slots.len());
        let mut scales = Vec::with_capacity(slots.len());
        let mut cursor = a0;
        for s in &slots {
            let c = cursor + s.gap + s.base / 2.0;
            let sc = if s.item.is_some() && h > 0.001 {
                let d = ((self.last_a - c).abs() / range).min(1.0);
                1.0 + (z - 1.0) * h * (0.5 + 0.5 * (std::f32::consts::PI * d).cos())
            } else {
                1.0
            };
            scales.push(sc);
            widths.push(s.gap + s.base * sc);
            cursor += s.gap + s.base;
        }
        // Anclar el punto bajo el cursor para que no "patine".
        let mut delta = 0.0;
        if h > 0.001 && total > 0.0 {
            let ac = self.last_a.clamp(a0, a0 + total);
            let (mut b, mut m) = (a0, a0);
            for (s, w) in slots.iter().zip(&widths) {
                let bw = s.gap + s.base;
                if ac <= b + bw || bw <= 0.0 && false {
                    let t = if bw > 0.0 { (ac - b) / bw } else { 0.0 };
                    delta = ac - (m + t * w);
                    break;
                }
                b += bw;
                m += w;
            }
        }

        let mut m = a0 + delta;
        let mut first = f32::MAX;
        let mut last = f32::MIN;
        let mut sep_at = None;
        let mut sep2_at = None;
        for (k, ((s, w), sc)) in slots.iter().zip(&widths).zip(&scales).enumerate() {
            match s.item {
                Some(i) => {
                    let it = &mut self.items[i];
                    it.start = m;
                    it.width = *w;
                    it.size = g.icon * sc * it.presence.value.clamp(0.0, 1.0);
                    it.center = m + s.gap + s.base * sc / 2.0;
                    if Some(i) != dragging && s.base > 0.5 {
                        first = first.min(m + s.gap);
                        last = last.max(m + w);
                    }
                }
                None => {
                    if s.base > 0.1 {
                        if is_sep2[k] {
                            sep2_at = Some((m + w / 2.0, self.sep2_presence.value));
                        } else {
                            sep_at = Some((m + w / 2.0, self.sep_presence.value));
                        }
                    }
                }
            }
            m += w;
        }
        if first > last {
            first = g.along_center - unit / 2.0;
            last = g.along_center + unit / 2.0;
        }
        first = first.min(m - self.end_gap.value);
        last = last.max(m);

        // Pill "gelatina"
        let (tl, tr) = (first - g.pad + g.gap / 2.0, last + g.pad - g.gap / 2.0);
        self.pill_l.target = tl;
        self.pill_r.target = tr;
        if self.first_layout {
            self.pill_l.snap(tl);
            self.pill_r.snap(tr);
            for it in &mut self.items {
                if !it.removing {
                    it.presence.snap(1.0);
                }
            }
            self.first_layout = false;
        }
        let mut anim = self.pill_l.step(dt) | self.pill_r.step(dt);

        let slide = self.hidden.value * (g.margin + g.thick + 12.0 * g.s);
        let (sx, sy) = g.to_win(0.0, -slide);
        let (bx, by) = g.to_win(0.0, 0.0);
        let _ = self.stage.SetOffset(v3(sx - bx, sy - by));

        let (pl, pr) = (self.pill_l.value, self.pill_r.value);
        let r = g.rect(pl, pr, g.margin, g.margin + g.thick);
        self.glass.set_bounds(r.0, r.1, r.2, r.3);
        let u = if self.hover.value > 0.01 { ((self.last_a - pl) / (pr - pl).max(1.0)).clamp(0.0, 1.0) } else { 0.3 };
        self.light.target = u;
        let lu = self.light.value;
        let (lx, ly) = g.light_uv(lu, 0.0);
        self.glass.set_light(lx, ly);

        match sep2_at {
            Some((a, p)) => {
                let len = g.thick * 0.5 * p;
                let o = g.margin + g.thick / 2.0;
                place(&self.sep2.cast().unwrap(), g.rect(a - g.s / 2.0, a + g.s / 2.0, o - len / 2.0, o + len / 2.0));
                let _ = self.sep2.SetOpacity(p);
            }
            None => {
                let _ = self.sep2.SetOpacity(0.0);
            }
        }
        match sep_at {
            Some((a, p)) => {
                let len = g.thick * 0.5 * p;
                let o = g.margin + g.thick / 2.0;
                place(&self.sep.cast().unwrap(), g.rect(a - g.s / 2.0, a + g.s / 2.0, o - len / 2.0, o + len / 2.0));
                let _ = self.sep.SetOpacity(p);
            }
            None => {
                let _ = self.sep.SetOpacity(0.0);
            }
        }

        // Íconos
        let d = (5.0 * g.s).round().max(4.0);
        let base_o = g.margin + g.pad;
        let mouse = self.mouse;
        let tile_px = self.tile_px();
        for (i, it) in self.items.iter_mut().enumerate() {
            let mut size = it.size * it.press.value;
            let mut ca = it.center + it.off_a.value;
            let mut o = base_o + it.lift + it.off_o.value + (it.size - size) / 2.0;
            let mut opacity = it.presence.value.clamp(0.0, 1.0);
            if Some(i) == dragging {
                if let (Some(dr), Some((ma, mo))) = (&self.drag, mouse) {
                    size = g.icon * (1.0 + (z - 1.0) * h);
                    ca = ma - dr.grab_a;
                    o = (mo - dr.grab_o).max(base_o * 0.5);
                    if dr.remove {
                        opacity = 0.45;
                    }
                }
            }
            if let Some(t) = it.poof {
                let e = 1.0 - (1.0 - t).powi(2);
                let grow = 1.0 + 0.6 * e;
                o -= size * (grow - 1.0) / 2.0;
                size *= grow;
                opacity = (1.0 - e).max(0.0);
            }
            let (x, y, _, _) = g.rect(ca - size / 2.0, ca + size / 2.0, o, o + size);
            let k = size / tile_px;
            let _ = it.tile.SetOffset(v3(x, y));
            let _ = it.tile.SetScale(Vector3 { X: k, Y: k, Z: 1.0 });
            let _ = it.tile.SetOpacity(opacity);
            let _ = it.tile.SetIsVisible(it.has_icon);

            // Luz dinámica: el brillo se corre hacia el cursor.
            if let Some(rb) = &it.spec_brush {
                let lu = ((self.last_a - (ca - size / 2.0)) / size.max(1.0)).clamp(-0.6, 1.6);
                let (lx, ly) = g.light_uv(lu, 0.05);
                let _ = rb.SetEllipseCenter(v2(lx, ly));
                let _ = it.spec.SetOpacity(0.25 + 0.55 * h);
            }
            // Reflejo: el color invertido apoyado en el borde del dock.
            if self.cfg.reflection && g.edge == Edge::Bottom {
                let _ = it.refl.SetSize(v2(size, size));
                let _ = it.refl.SetScale(Vector3 { X: 1.0, Y: -1.0, Z: 1.0 });
                let (_, ybot, _, _) = g.rect(0.0, 1.0, o - 2.0 * g.s, o - 2.0 * g.s);
                let _ = it.refl.SetOffset(v3(x, ybot + size));
                let _ = it.refl.SetOpacity(0.22 * opacity);
            } else {
                let _ = it.refl.SetOpacity(0.0);
            }

            let style = if it.kind == ItemKind::Start && self.cfg.indicator == Indicator::None { Indicator::None } else { self.cfg.indicator };
            let (dw, dh) = match style {
                Indicator::Bar => (if it.dot_a.value > 0.01 { (g.icon * 0.42).max(it.dot_w.value) } else { 0.0 }, d),
                Indicator::Glow => ((d * 3.2).round(), (d * 3.2).round()),
                _ => (it.dot_w.value.max(0.0), d),
            };
            let dy = g.margin + g.pad * 0.45;
            let dot_v: Visual = it.dot.cast().unwrap();
            let dr = g.rect(it.center - dw / 2.0, it.center + dw / 2.0, dy - dh / 2.0, dy + dh / 2.0);
            place(&dot_v, dr);
            // Píldora exacta a cualquier tamaño: color sólido + clip redondeado.
            let rad = if style == Indicator::Glow { 0.0 } else { dr.2.min(dr.3) / 2.0 };
            let _ = it.dot_clip.SetRight(dr.2);
            let _ = it.dot_clip.SetBottom(dr.3);
            for c in [&it.dot_clip] {
                let rv = v2(rad, rad);
                let _ = c.SetTopLeftRadius(rv);
                let _ = c.SetTopRightRadius(rv);
                let _ = c.SetBottomLeftRadius(rv);
                let _ = c.SetBottomRightRadius(rv);
            }
            let vis = if style == Indicator::None { 0.0 } else { 1.0 };
            let _ = it.dot.SetOpacity(vis * it.dot_a.value.clamp(0.0, 1.0) * opacity * if Some(i) == dragging { 0.0 } else { 1.0 });
        }

        // Ondita del click
        match self.ripple_t {
            Some((t, x, y, sz)) if t < 1.0 => {
                let e = 1.0 - (1.0 - t).powi(3);
                let s = sz * (0.5 + 0.9 * e);
                let _ = self.ripple.SetSize(v2(s, s));
                let _ = self.ripple.SetOffset(v3(x - s / 2.0, y - s / 2.0));
                let _ = self.ripple.SetOpacity(0.55 * (1.0 - e));
            }
            Some(_) => {
                self.ripple_t = None;
                let _ = self.ripple.SetOpacity(0.0);
            }
            None => {}
        }

        // Anillo de foco del teclado
        match self.kb.and_then(|i| self.items.get(i)) {
            Some(it) => {
                let s = it.size * 1.22;
                let (x, y) = g.to_win(it.center + it.off_a.value, g.margin + g.pad + it.size / 2.0 + it.lift);
                let _ = self.focus_ring.SetSize(v2(s, s));
                let _ = self.focus_ring.SetOffset(v3((x - s / 2.0).round(), (y - s / 2.0).round()));
                let _ = self.focus_ring.SetOpacity(0.8);
            }
            None => {
                let _ = self.focus_ring.SetOpacity(0.0);
            }
        }

        anim |= self.layout_tooltip(dt);
        anim
    }

    // ------------------------------------------------------------ teclado / accesibilidad

    /// Ctrl+Alt+D: enfocar el dock para navegarlo con el teclado.
    pub fn toggle_keyboard(&mut self) {
        if self.kb.is_some() {
            self.exit_keyboard(true);
            return;
        }
        if self.items.is_empty() {
            return;
        }
        // No guardar como "anterior" una ventana propia (p. ej. tras cerrar un menú el foco queda en el dock).
        let fg = unsafe { GetForegroundWindow() };
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(fg, Some(&mut pid));
        }
        if !fg.is_invalid() && pid != std::process::id() {
            self.kb_prev = fg;
        }
        let first = self.items.iter().position(|i| i.kind == ItemKind::App).unwrap_or(0);
        self.kb = Some(first);
        self.hidden.target = 0.0;
        crate::zorder::raise_topmost(self.hwnd);
        shell::activate(self.hwnd);
        self.announce();
        self.kick();
    }

    pub fn exit_keyboard(&mut self, restore_focus: bool) {
        if self.kb.take().is_none() {
            return;
        }
        self.hover_idx = None;
        unsafe {
            let _ = SetWindowTextW(self.hwnd, windows_core::w!("GlassDock"));
        }
        if restore_focus {
            let prev = self.kb_prev;
            if !prev.is_invalid() && unsafe { IsWindow(Some(prev)).as_bool() } {
                shell::activate(prev);
            } else {
                // La anterior ya no existe: soltar el foco al escritorio.
                let desk = unsafe { GetShellWindow() };
                if !desk.is_invalid() {
                    shell::activate(desk);
                }
            }
        }
        self.update_autohide(false);
        self.kick();
    }

    /// Nombre del ícono enfocado como título de la ventana: los lectores de pantalla lo leen.
    fn announce(&self) {
        use windows::Win32::UI::Accessibility::NotifyWinEvent;
        if let Some(it) = self.kb.and_then(|i| self.items.get(i)) {
            let running = if it.windows.is_empty() { "" } else { ", abierta" };
            let t = windows_core::HSTRING::from(format!("GlassDock: {}{running}", it.name));
            unsafe {
                let _ = SetWindowTextW(self.hwnd, &t);
                NotifyWinEvent(0x800C, self.hwnd, 0, 0); // EVENT_OBJECT_NAMECHANGE
            }
        }
    }

    /// Tecla con el dock enfocado. Devuelve true si la usó.
    pub fn on_key(&mut self, vk: u16, shift: bool) -> bool {
        let Some(i) = self.kb else { return false };
        let n = self.items.len();
        let vertical = self.geo.vertical();
        let (prev, next) = if vertical { (0x26, 0x28) } else { (0x25, 0x27) };
        match vk {
            v if v == prev || (!vertical && v == 0x26) || (vertical && v == 0x25) => self.kb = Some((i + n - 1) % n),
            v if v == next || (!vertical && v == 0x28) || (vertical && v == 0x27) => self.kb = Some((i + 1) % n),
            0x24 => self.kb = Some(0),
            0x23 => self.kb = Some(n - 1),
            0x0D | 0x20 => {
                self.exit_keyboard(false);
                self.start_ripple(i);
                self.click(i, shift);
                return true;
            }
            0x5D => self.open_menu_for(i),
            0x79 if shift => self.open_menu_for(i),
            0x1B => {
                self.exit_keyboard(true);
                return true;
            }
            _ => return false,
        }
        self.announce();
        self.kick();
        true
    }

    fn open_menu_for(&mut self, i: usize) {
        match self.items[i].kind {
            ItemKind::Start => self.pending.push(Action::StartContext),
            ItemKind::Docklet => self.pending.push(Action::DockletMenu(i)),
            ItemKind::App => self.pending.push(Action::ItemMenu(i)),
        }
    }

    /// GLASSDOCK_STATS=1: fps, tiempo de frame, ítems y RAM sobre el dock.
    fn update_stats(&mut self, dt: f32, animating: bool) {
        if std::env::var_os("GLASSDOCK_STATS").is_none() {
            return;
        }
        if self.stats.is_none() {
            if let Ok(sp) = self.gfx.sprite() {
                let _ = self.layer_top.Children().and_then(|c| c.InsertAtTop(&sp));
                self.stats = Some((sp, 0, std::time::Instant::now(), 0.0));
            }
        }
        let Some((sp, frames, since, worst)) = self.stats.as_mut() else { return };
        *frames += 1;
        *worst = worst.max(dt * 1000.0);
        let el = since.elapsed().as_secs_f32();
        if el < 0.5 && animating {
            return;
        }
        let text = format!("{:.0} fps · peor {:.1} ms · {} ítems · {:.1} MB", *frames as f32 / el, worst, self.items.len(), system::private_mb());
        *frames = 0;
        *worst = 0.0;
        *since = std::time::Instant::now();
        let g = self.geo;
        if let Ok((surf, tw, th)) = self.gfx.text_surface(&text, 11.0 * g.s, DWRITE_FONT_WEIGHT_SEMI_BOLD, rgba(1.0, 1.0, 1.0, 0.95), 600.0 * g.s) {
            if let Ok(b) = self.gfx.surface_brush(&surf) {
                let _ = sp.SetBrush(&b);
            }
            let _ = sp.SetSize(v2(tw, th));
            let (x, y) = g.to_win(self.pill_l.value + 12.0 * g.s, g.margin + g.thick + 6.0 * g.s + th);
            let _ = sp.SetOffset(v3(x.round(), y.round()));
        }
    }

    fn dot_brush(&self, _inset: f32) -> Result<CompositionBrush> {
        if self.cfg.indicator == Indicator::Glow {
            self.gfx.surface_brush(&self.glow_surface)?.cast()
        } else {
            let c = if self.dark { color(235, 255, 255, 255) } else { color(185, 0, 0, 0) };
            self.gfx.color_brush(c)?.cast()
        }
    }

    fn start_ripple(&mut self, i: usize) {
        if crate::anim::REDUCED_MOTION.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        if let Some(it) = self.items.get(i) {
            let g = self.geo;
            let (x, y) = g.to_win(it.center + it.off_a.value, g.margin + g.pad + it.size / 2.0 + it.lift);
            self.ripple_t = Some((0.0, x, y, it.size * 1.3));
            self.kick();
        }
    }

    // ------------------------------------------------------------ atajos y eventos del shell

    fn register_hotkeys(&mut self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
        unsafe {
            for id in 1..=12 {
                let _ = UnregisterHotKey(Some(self.hwnd), id);
            }
            if !self.cfg.hotkeys {
                return;
            }
            // Win+Alt+número y Win+Alt+D ya los usa Windows 11.
            let m = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
            for n in 1..=9u32 {
                let _ = RegisterHotKey(Some(self.hwnd), n as i32, m, 0x30 + n);
            }
            let _ = RegisterHotKey(Some(self.hwnd), 10, m, 'D' as u32);
            let _ = RegisterHotKey(Some(self.hwnd), 11, m, 'S' as u32);
            let _ = RegisterHotKey(Some(self.hwnd), 12, m, 'A' as u32);
        }
    }

    /// Devuelve true si hay que abrir la configuración.
    pub fn on_hotkey(&mut self, id: usize) -> bool {
        match id {
            1..=9 => {
                let apps: Vec<usize> = self.items.iter().enumerate().filter(|(_, i)| i.kind == ItemKind::App && !i.removing).map(|(k, _)| k).collect();
                if let Some(&i) = apps.get(id - 1) {
                    self.start_ripple(i);
                    self.click(i, false);
                }
                false
            }
            10 => {
                self.toggle_keyboard();
                false
            }
            110 => {
                // Mostrar/ocultar el dock a mano (4 s de gracia).
                if self.hidden.target > 0.5 {
                    self.peek_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(4));
                    self.hidden.target = 0.0;
                    unsafe {
                        crate::zorder::raise_topmost(self.hwnd);
                        SetTimer(Some(self.hwnd), T_AUTOHIDE, 4000, None);
                    }
                } else {
                    self.peek_until = None;
                    self.hidden.target = 1.0;
                }
                self.kick();
                false
            }
            11 => true,
            12 => {
                self.pending.push(Action::Launchpad);
                false
            }
            _ => false,
        }
    }

    /// Ventana pidiendo atención (HSHELL_FLASH): el ícono salta.
    pub fn on_flash(&mut self, hwnd: HWND) {
        if self.debug {
            crate::log(&format!("flash {:?} match={}", hwnd.0, self.items.iter().any(|i| i.windows.contains(&hwnd))));
        }
        if let Some(it) = self.items.iter_mut().find(|i| i.windows.contains(&hwnd)) {
            if it.attn.is_none() {
                it.attn = Some(0.0);
                self.kick();
            }
        }
    }

    /// Rueda sobre un ícono: recorrer sus ventanas.
    pub fn on_wheel(&mut self, delta: i16) {
        if !self.cfg.scroll_cycles && self.hover_idx.and_then(|i| self.items.get(i)).is_none_or(|it| it.path != "glassdock:volume" && it.path != "glassdock:media") {
            return;
        }
        let Some(i) = self.hover_idx else { return };
        if self.items[i].path == "glassdock:media" {
            if let Some(m) = &self.media {
                m.send(if delta < 0 { crate::media::Cmd::Next } else { crate::media::Cmd::Prev });
            }
            return;
        }
        if self.items[i].path == "glassdock:volume" {
            crate::sysinfo::change_volume(delta as f32 / 120.0 * 0.04);
            self.refresh_docklets();
            return;
        }
        let wins = self.items[i].windows.clone();
        if wins.is_empty() {
            return;
        }
        let fg = shell::foreground_root();
        let pos = wins.iter().position(|w| *w == fg);
        let next = match pos {
            None => 0,
            Some(p) if delta < 0 => (p + 1) % wins.len(),
            Some(p) => (p + wins.len() - 1) % wins.len(),
        };
        // `windows` está en orden Z: la última activada queda primera; rotar desde el final.
        let target = if pos.is_some() && wins.len() > 1 && delta < 0 { *wins.last().unwrap() } else { wins[next] };
        self.pending.push(Action::Activate(target));
    }

    fn layout_tooltip(&mut self, dt: f32) -> bool {
        let g = self.geo;
        let show = self.hover_idx.filter(|_| self.drag.is_none() && !self.preview.visible() && self.hover.value > 0.4 && !self.menu_open);
        let label = show.and_then(|i| self.items.get(i)).map(|it| it.name.clone());
        let Some(tip) = self.tooltip.as_mut() else { return false };
        if let Some(l) = &label {
            if *l != tip.label {
                let c: D2D1_COLOR_F = if self.dark { rgba(1.0, 1.0, 1.0, 0.95) } else { rgba(0.0, 0.0, 0.0, 0.85) };
                if let Ok((surf, tw, th)) = self.gfx.text_surface(l, 13.0 * g.s, DWRITE_FONT_WEIGHT_SEMI_BOLD, c, 360.0 * g.s) {
                    if let Ok(b) = self.gfx.surface_brush(&surf) {
                        let _ = tip.text.SetBrush(&b);
                    }
                    let _ = tip.text.SetSize(v2(tw, th));
                    tip.tw = tw + tip.pad * 2.4;
                    let _ = tip.text.SetOffset(v3(((tip.tw - tw) / 2.0).round(), ((tip.th - th) / 2.0).round()));
                    tip.glass.set_bounds(0.0, 0.0, tip.tw, tip.th);
                    let _ = tip.root.SetSize(v2(tip.tw, tip.th));
                }
                tip.label = l.clone();
            }
        }
        tip.alpha.target = if label.is_some() { 1.0 } else { 0.0 };
        let anim = tip.alpha.step(dt);
        let _ = tip.root.SetOpacity(tip.alpha.value.clamp(0.0, 1.0));
        if let Some(it) = show.and_then(|i| self.items.get(i)) {
            let o0 = g.margin + g.pad + it.size + it.lift + 10.0 * g.s;
            let (along_len, out_len) = if g.vertical() { (tip.th, tip.tw) } else { (tip.tw, tip.th) };
            let a0 = (it.center - along_len / 2.0).clamp(g.along_min + 4.0, g.along_max - along_len - 4.0);
            let r = g.rect(a0, a0 + along_len, o0, o0 + out_len);
            let _ = tip.root.SetOffset(v3(r.0.round(), r.1.round()));
        }
        anim
    }

    /// Región de hit-test = lo que se ve. Fuera de eso los clics pasan de largo.
    fn update_region(&mut self) {
        let g = self.geo;
        let r = if self.drag.is_some() {
            RECT { left: 0, top: 0, right: g.w as i32, bottom: g.h as i32 }
        } else if self.hidden.target > 0.5 && self.hidden.value > 0.98 {
            if self.fullscreen {
                RECT::default()
            } else {
                let (x, y, w, h) = g.rect(self.pill_l.value, self.pill_r.value, 0.0, 2.0);
                RECT { left: x as i32, top: y as i32, right: (x + w) as i32, bottom: (y + h) as i32 }
            }
        } else {
            let mut top = g.margin + g.thick + 6.0 * g.s;
            if self.stats.is_some() {
                top = top.max(g.margin + g.thick + 30.0 * g.s);
            }
            for it in &self.items {
                top = top.max(g.margin + g.pad + it.size + it.lift + 4.0 * g.s);
            }
            let (mut a0, mut a1) = (self.pill_l.value - 4.0 * g.s, self.pill_r.value + 4.0 * g.s);
            if let Some(t) = &self.tooltip {
                if t.alpha.value > 0.02 {
                    if let Some(it) = self.hover_idx.and_then(|i| self.items.get(i)) {
                        let (al, ol) = if g.vertical() { (t.th, t.tw) } else { (t.tw, t.th) };
                        top = top.max(g.margin + g.pad + it.size + it.lift + 10.0 * g.s + ol + 2.0);
                        a0 = a0.min(it.center - al / 2.0);
                        a1 = a1.max(it.center + al / 2.0);
                    }
                }
            }
            let (x, y, w, h) = g.rect(a0, a1, 0.0, top);
            RECT { left: x.floor() as i32, top: y.floor() as i32, right: (x + w).ceil() as i32, bottom: (y + h).ceil() as i32 }
        };
        if r != self.region {
            self.region = r;
            unsafe {
                let rgn = CreateRectRgn(r.left, r.top, r.right, r.bottom);
                SetWindowRgn(self.hwnd, Some(rgn), false);
            }
        }
    }

    // ------------------------------------------------------------ input

    fn item_at(&self, a: f32, o: f32) -> Option<usize> {
        let g = &self.geo;
        self.items.iter().position(|it| {
            !it.removing && a >= it.start && a < it.start + it.width && o >= 0.0 && o <= g.margin + g.pad + it.size.max(g.thick - g.pad) + it.lift
        })
    }

    fn client_to_dock(&self, lp: LPARAM) -> (f32, f32) {
        let x = (lp.0 & 0xffff) as i16 as f32;
        let y = ((lp.0 >> 16) & 0xffff) as i16 as f32;
        self.geo.from_win(x, y)
    }

    pub fn screen_to_dock(&self, x: i32, y: i32) -> (f32, f32) {
        self.geo.from_win((x - self.geo.win.left) as f32, (y - self.geo.win.top) as f32)
    }

    pub fn on_mouse_move(&mut self, lp: LPARAM) {
        if !self.tracking {
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking = true;
        }
        let (a, o) = self.client_to_dock(lp);
        self.mouse = Some((a, o));
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_HIDE_PREVIEW);
        }

        if let Some(pi) = self.press_idx.filter(|&i| self.items.get(i).is_some_and(|it| it.kind == ItemKind::App)) {
            if self.drag.is_none() && ((a - self.press_pt.0).powi(2) + (o - self.press_pt.1).powi(2)).sqrt() > 6.0 * self.geo.s {
                if let Some(it) = self.items.get(pi) {
                    let base_o = self.geo.margin + self.geo.pad;
                    self.drag = Some(Drag { idx: pi, grab_a: self.press_pt.0 - it.center, grab_o: self.press_pt.1 - base_o, remove: false });
                    let _ = self.layer_icons.Children().and_then(|c| {
                        c.Remove(&it.tile)?;
                        c.InsertAtTop(&it.tile)
                    });
                    self.items[pi].press.target = 1.0;
                    self.preview.hide();
                }
            }
        }
        if let Some(dr) = self.drag.as_mut() {
            let g = &self.geo;
            dr.remove = o > g.margin + g.thick + g.icon * 1.1 && self.items.get(dr.idx).is_some_and(|i| i.pinned || i.windows.is_empty());
        }

        let hit = if self.drag.is_none() && self.mouse_active_raw(a, o) { self.item_at(a, o) } else { None };
        if hit != self.hover_idx {
            self.hover_idx = hit;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_PREVIEW);
            }
            if let Some(i) = hit {
                if self.items[i].windows.is_empty() {
                    unsafe { SetTimer(Some(self.hwnd), T_PREFETCH, 250, None) };
                }
                if !self.items[i].windows.is_empty() && self.cfg.previews {
                    if self.preview.visible() {
                        self.show_preview(i);
                    } else {
                        unsafe { SetTimer(Some(self.hwnd), T_PREVIEW, 480, None) };
                    }
                } else if self.preview.visible() {
                    self.preview.hide();
                }
            }
        }
        self.update_autohide(false);
        self.kick();
    }

    fn mouse_active_raw(&self, a: f32, o: f32) -> bool {
        let g = &self.geo;
        let top = g.margin + g.thick + g.icon * (self.cfg.max_zoom - 1.0) * self.hover.value.max(0.0);
        a >= self.pill_l.value && a <= self.pill_r.value && o <= top && self.hidden.target < 0.5
    }

    pub fn on_mouse_leave(&mut self) {
        self.tracking = false;
        if self.drag.is_some() {
            return;
        }
        self.mouse = None;
        self.hover_idx = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_PREVIEW);
            if self.preview.visible() {
                SetTimer(Some(self.hwnd), T_HIDE_PREVIEW, 350, None);
            }
        }
        if let Some(i) = self.press_idx.take() {
            if let Some(it) = self.items.get_mut(i) {
                it.press.target = 1.0;
            }
        }
        self.update_autohide(false);
        self.kick();
    }

    pub fn on_button_down(&mut self, lp: LPARAM) {
        let (a, o) = self.client_to_dock(lp);
        if self.debug {
            let spans: Vec<String> = self.items.iter().map(|it| format!("{}:{:.0}-{:.0}", it.name.chars().take(6).collect::<String>(), it.start, it.start + it.width)).collect();
            crate::log(&format!("down a={a:.0} o={o:.0} hit={:?} hidden={:.2} hover={:.2} spans={}", self.item_at(a, o), self.hidden.value, self.hover.value, spans.join(" ")));
        }
        if let Some(i) = self.item_at(a, o) {
            self.press_idx = Some(i);
            self.press_pt = (a, o);
            self.items[i].press.target = 0.86;
            unsafe { SetCapture(self.hwnd) };
            self.kick();
        }
    }

    pub fn on_button_up(&mut self, lp: LPARAM, middle: bool) {
        unsafe {
            let _ = ReleaseCapture();
        }
        let (a, o) = self.client_to_dock(lp);
        if let Some(dr) = self.drag.take() {
            self.finish_drag(dr, a, o);
            self.press_idx = None;
            self.kick();
            return;
        }
        let pressed = self.press_idx.take();
        if let Some(i) = pressed {
            if let Some(it) = self.items.get_mut(i) {
                it.press.target = 1.0;
            }
        }
        let hit = self.item_at(a, o);
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        if middle {
            if let Some(i) = hit {
                if self.items[i].kind == ItemKind::Start {
                    shell::send_keys(&[VK_LWIN, VK_S]);
                } else {
                    match self.cfg.middle_click {
                        MiddleClick::NewWindow => self.launch(i, true),
                        MiddleClick::Close => self.items[i].windows.iter().for_each(|w| shell::close(*w)),
                        MiddleClick::Minimize => self.items[i].windows.iter().for_each(|w| shell::minimize(*w)),
                    }
                }
            }
        } else if let (Some(p), Some(h)) = (pressed, hit) {
            if p == h {
                self.start_ripple(h);
                self.click(h, shift);
            }
        }
        self.kick();
    }

    pub fn on_right_click(&mut self, lp: LPARAM) {
        let (a, o) = self.client_to_dock(lp);
        self.preview.hide();
        match self.item_at(a, o) {
            Some(i) if self.items[i].kind == ItemKind::Start => self.pending.push(Action::StartContext),
            Some(i) if self.items[i].kind == ItemKind::Docklet => self.pending.push(Action::DockletMenu(i)),
            Some(i) => self.pending.push(Action::ItemMenu(i)),
            None => self.pending.push(Action::DockMenu),
        }
    }

    pub fn launch(&mut self, i: usize, force_new: bool) {
        let Some(it) = self.items.get_mut(i) else { return };
        if it.kind == ItemKind::Start {
            // Shift+click (o la opción apagada) abre el Inicio de Windows.
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            if self.cfg.start_menu_glass && !shift {
                self.pending.push(Action::StartMenu);
            } else {
                shell::send_keys(&[VK_LWIN]);
            }
            return;
        }
        if (it.windows.is_empty() || force_new) && self.cfg.bounce && !crate::anim::REDUCED_MOTION.load(std::sync::atomic::Ordering::Relaxed) {
            it.bounce = Some(0.0);
        }
        self.launcher.launch(it.path.clone(), it.launch.clone());
        self.kick();
    }

    /// Punto de pantalla sobre un ítem (para anclar paneles emergentes).
    pub fn item_anchor(&self, i: usize) -> POINT {
        let g = self.geo;
        let it = &self.items[i];
        let (x, y) = g.to_win(it.center, g.margin + g.thick + 4.0 * g.s);
        POINT { x: g.win.left + x as i32, y: g.win.top + y as i32 }
    }

    /// Abre una app por ruta (desde el Launchpad): si está en el dock, rebota.
    pub fn launch_path(&mut self, path: &str) {
        if let Some(i) = self.items.iter().position(|i| i.path.eq_ignore_ascii_case(path)) {
            self.launch(i, false);
        } else {
            self.launcher.launch(path.to_string(), crate::launcher::resolve(path));
        }
    }

    /// El hilo lanzador devolvió el PID de una app.
    pub fn on_launched(&mut self) {
        while let Ok((key, pid)) = self.launcher.rx.try_recv() {
            if pid != 0 {
                if let Some(it) = self.items.iter_mut().find(|i| i.path == key) {
                    it.pending_pid = Some((pid, std::time::Instant::now()));
                }
            }
        }
    }

    /// Precalentar el exe de la app bajo el mouse (tras una pausa corta).
    pub fn prefetch_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_PREFETCH);
        }
        if let Some(it) = self.hover_idx.and_then(|i| self.items.get(i)) {
            if it.windows.is_empty() && it.kind == ItemKind::App {
                let spec = it.launch.clone();
                self.launcher.prefetch(&spec);
            }
        }
    }

    fn click(&mut self, i: usize, shift: bool) {
        self.preview.hide();
        let it = &self.items[i];
        if it.kind == ItemKind::Start {
            self.launch(i, false);
            return;
        }
        if it.kind == ItemKind::Docklet {
            self.docklet_click(i);
            return;
        }
        if it.windows.is_empty() || shift {
            self.launch(i, true);
            return;
        }
        let fg = shell::foreground_root();
        if self.debug {
            crate::log(&format!("click {} fg={:?} ({}) windows={:?}", it.name, fg.0, shell::class_name(fg), it.windows.iter().map(|w| w.0).collect::<Vec<_>>()));
        }
        if it.windows.contains(&fg) {
            if it.windows.len() > 1 {
                // Rotar entre las ventanas de la app.
                let w = *it.windows.last().unwrap();
                self.pending.push(Action::Activate(w));
            } else if self.cfg.minimize_on_click {
                self.pending.push(Action::Minimize(fg));
            }
        } else {
            self.pending.push(Action::Activate(it.windows[0]));
        }
    }

    fn finish_drag(&mut self, dr: Drag, _a: f32, o: f32) {
        if self.debug {
            crate::log(&format!("drop idx={} remove={} o={o:.0} mouse={:?}", dr.idx, dr.remove, self.mouse));
        }
        let g = self.geo;
        if dr.idx >= self.items.len() {
            return;
        }
        let from_center = self.items[dr.idx].center;
        let (ma, mo) = self.mouse.unwrap_or((from_center, o));
        if dr.remove {
            let it = &mut self.items[dr.idx];
            it.pinned = false;
            if it.windows.is_empty() {
                it.removing = true;
                it.presence.target = 0.0;
                it.poof = Some(0.0);
            } else {
                // sigue abierta: vuelve a la zona de no ancladas
                let it = self.items.remove(dr.idx);
                self.items.push(it);
            }
            self.save_pins();
            return;
        }
        let to = self.insertion(ma, Some(dr.idx));
        let n_pinned_other = self.items.iter().enumerate().filter(|(i, it)| *i != dr.idx && it.pinned).count();
        let mut it = self.items.remove(dr.idx);
        let to = if to > dr.idx { to - 1 } else { to };
        let pinned_zone = {
            // posición relativa dentro de los ítems restantes
            let pinned_before = self.items.iter().take(to).filter(|i| i.pinned).count();
            pinned_before == to && to <= n_pinned_other
        };
        it.pinned = pinned_zone || (it.windows.is_empty());
        // animar desde donde se soltó hasta su lugar
        let base_o = g.margin + g.pad;
        let cur_a = ma - dr.grab_a;
        it.off_o.value = (mo - dr.grab_o).max(base_o * 0.5) - base_o;
        let to = if it.pinned { to.min(n_pinned_other) } else { to.max(n_pinned_other) };
        it.off_a.value = 0.0;
        self.items.insert(to, it);
        for x in &mut self.items {
            x.gap.snap(0.0);
        }
        self.end_gap.snap(0.0);
        // Recalcular el layout para conocer el destino y fijar el desplazamiento.
        self.layout(0.0);
        let it = &mut self.items[to];
        it.off_a.value = cur_a - it.center;
        it.off_a.target = 0.0;
        it.off_o.target = 0.0;
        self.save_pins();
    }

    // ------------------------------------------------------------ OLE drop

    pub fn ext_drag_over(&mut self, pt: Option<(i32, i32)>) {
        self.ext_drag = pt.map(|(x, y)| self.screen_to_dock(x, y).0);
        if pt.is_some() {
            self.hidden.target = 0.0;
        } else {
            self.update_autohide(false);
        }
        self.kick();
    }

    pub fn ext_drop(&mut self, files: Vec<String>, x: i32, y: i32) {
        let (a, o) = self.screen_to_dock(x, y);
        // Soltar sobre la papelera: borrar (a la papelera) en lugar de anclar.
        if let Some(i) = self.item_at(a, o) {
            if self.items[i].path == "glassdock:trash" {
                self.ext_drag = None;
                let real: Vec<String> = files.into_iter().filter(|f| std::path::Path::new(f).exists()).collect();
                system::delete_to_recycle_bin(&real);
                self.refresh_docklets();
                self.kick();
                return;
            }
        }
        let n_pinned = self.items.iter().filter(|i| i.pinned && i.kind != ItemKind::Docklet).count();
        let mut at = self.insertion(a, None).min(n_pinned);
        self.ext_drag = None;
        for f in files.into_iter().filter(|f| pin_valid(f)) {
            if self.items.iter().any(|i| i.pinned && i.path.eq_ignore_ascii_case(&f)) {
                continue;
            }
            let id = shell::resolve_pin(&f);
            // ¿ya está abierta como no anclada? → anclarla
            if let Some(i) = self.items.iter().position(|i| !i.pinned && ((i.id.exe.is_some() && i.id.exe == id.exe) || (i.id.aumid.is_some() && i.id.aumid == id.aumid))) {
                let mut it = self.items.remove(i);
                it.pinned = true;
                it.path = f;
                self.items.insert(at.min(self.items.len()), it);
            } else if let Ok(mut it) = self.make_item(f, id, true) {
                it.presence.snap(0.0);
                it.presence.target = 1.0;
                self.items.insert(at.min(self.items.len()), it);
            }
            at += 1;
        }
        for x in &mut self.items {
            x.gap.snap(0.0);
        }
        self.end_gap.snap(0.0);
        self.save_pins();
        self.rescan();
    }

    // ------------------------------------------------------------ preview

    pub fn show_preview(&mut self, i: usize) {
        let Some(it) = self.items.get(i) else { return };
        if it.windows.is_empty() {
            return;
        }
        let g = self.geo;
        let top_o = g.margin + g.thick + 4.0 * g.s;
        let (x, y) = g.to_win(it.center, top_o);
        let anchor = POINT { x: g.win.left + x as i32, y: g.win.top + y as i32 };
        let edge = self.cfg.edge;
        let style = self.glass_style(true);
        let style = GlassStyle { vertical: false, ..style };
        let windows = it.windows.clone();
        let key = it.path.clone();
        let _ = self.preview.show(&self.gfx, key, windows, anchor, edge, g.s, style);
        self.kick();
    }

    pub fn preview_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_PREVIEW);
        }
        if let Some(i) = self.hover_idx {
            if self.drag.is_none() && !self.menu_open {
                self.show_preview(i);
            }
        }
    }

    pub fn hide_preview_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_HIDE_PREVIEW);
        }
        if !self.preview.mouse_inside && self.mouse.is_none() {
            self.preview.hide();
            self.update_autohide(false);
            self.kick();
        }
    }

    // ------------------------------------------------------------ autohide

    fn engaged(&self) -> bool {
        self.kb.is_some()
            || self.peek_until.is_some_and(|t| std::time::Instant::now() < t)
            || self.mouse.is_some() || self.drag.is_some() || self.ext_drag.is_some() || self.menu_open || self.editing || self.preview.visible() || (self.hidden.target < 0.5 && shell::start_menu_open())
    }

    fn overlapped(&self) -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_invalid() || fg == self.hwnd || IsIconic(fg).as_bool() {
                return false;
            }
            let class = shell::class_name(fg);
            if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
                return false;
            }
            let mut r = RECT::default();
            if DwmGetWindowAttribute(fg, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, size_of::<RECT>() as u32).is_err() {
                let _ = GetWindowRect(fg, &mut r);
            }
            let g = &self.geo;
            let (x, y, w, h) = g.rect(self.pill_l.value, self.pill_r.value, 0.0, g.margin + g.thick);
            let d = RECT { left: g.win.left + x as i32, top: g.win.top + y as i32, right: g.win.left + (x + w) as i32, bottom: g.win.top + (y + h) as i32 };
            r.left < d.right && r.right > d.left && r.top < d.bottom && r.bottom > d.top
        }
    }

    fn detect_fullscreen(&self) -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_invalid() || fg == self.hwnd {
                return false;
            }
            let class = shell::class_name(fg);
            if matches!(class.as_str(), "Progman" | "WorkerW") {
                return false;
            }
            // Maximizada o con barra de título = ventana normal, no pantalla completa.
            let style = WINDOW_STYLE(GetWindowLongW(fg, GWL_STYLE) as u32);
            if IsZoomed(fg).as_bool() || style.contains(WS_CAPTION) {
                return false;
            }
            let mut r = RECT::default();
            let _ = GetWindowRect(fg, &mut r);
            let mon = system::primary_monitor().rect;
            r.left <= mon.left && r.top <= mon.top && r.right >= mon.right && r.bottom >= mon.bottom
        }
    }

    pub fn set_fullscreen(&mut self, fs: bool) {
        self.fullscreen = fs;
        self.update_autohide(true);
        self.kick();
    }

    /// Recalcula si el dock debe esconderse. `immediate` evita la demora.
    /// Visible y no en pantalla completa: la taskbar no puede quedar encima.
    pub fn assert_front(&self) {
        if self.hidden.target < 0.5 && !self.fullscreen && crate::zorder::assert_above_taskbar(self.hwnd) {
            crate::log("zorder: dock re-subido sobre la taskbar");
        }
    }

    pub fn update_autohide(&mut self, immediate: bool) {
        if self.cfg.autohide != AutoHide::Off {
            self.fullscreen = self.detect_fullscreen();
        }
        let engaged = self.engaged();
        let want = self.fullscreen
            || match self.cfg.autohide {
                AutoHide::Off => false,
                AutoHide::Always => !engaged,
                AutoHide::Smart => !engaged && self.overlapped(),
            };
        unsafe {
            if want && self.hidden.target < 0.5 {
                if immediate || self.fullscreen {
                    self.hidden.target = 1.0;
                    let _ = KillTimer(Some(self.hwnd), T_AUTOHIDE);
                } else {
                    SetTimer(Some(self.hwnd), T_AUTOHIDE, 650, None);
                }
            } else if !want {
                let _ = KillTimer(Some(self.hwnd), T_AUTOHIDE);
                if self.hidden.target > 0.5 {
                    // Encima de la taskbar (ambas son topmost: gana la última traída al frente).
                    crate::zorder::raise_topmost(self.hwnd);
                }
                self.hidden.target = 0.0;
            }
        }
        self.kick();
    }

    /// Sondeo liviano del cursor mientras hay auto-ocultado: despliega el dock al
    /// tocar el borde (aunque otra ventana tapara la franja) y detecta la salida.
    pub fn edge_poll(&mut self) {
        if self.cfg.autohide == AutoHide::Off {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_EDGE);
            }
            return;
        }
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        if self.cfg.monitor == MonitorMode::Follow && self.hidden.target > 0.5 {
            let (h, m) = system::monitor_at(pt);
            let r = m.rect;
            let at_edge = match self.cfg.edge {
                Edge::Bottom => pt.y >= r.bottom - 2,
                Edge::Top => pt.y <= r.top + 1,
                Edge::Left => pt.x <= r.left + 1,
                Edge::Right => pt.x >= r.right - 2,
            };
            if at_edge && r != self.geo.mon {
                self.monitor_pin = Some(h);
                self.position_window();
                let _ = self.rebuild_visuals();
            }
        }
        let (a, o) = self.screen_to_dock(pt.x, pt.y);
        let g = self.geo;
        if self.hidden.target > 0.5 {
            // Tocar el borde dentro del ancho del dock (con algo de margen).
            let slack = g.icon;
            // Borde físico del monitor (aunque la taskbar esté en medio).
            let at_edge = match self.cfg.edge {
                Edge::Bottom => pt.y >= g.mon.bottom - 2,
                Edge::Top => pt.y <= g.mon.top + 1,
                Edge::Left => pt.x <= g.mon.left + 1,
                Edge::Right => pt.x >= g.mon.right - 2,
            };
            if !self.fullscreen && (at_edge || o <= 1.5) && a >= self.pill_l.value - slack && a <= self.pill_r.value + slack {
                self.mouse = Some((a, o));
                self.tracking = false;
                self.update_autohide(true);
            }
        } else {
            let r = self.region;
            let (x, y) = (pt.x - g.win.left, pt.y - g.win.top);
            let (a0, a1) = (self.pill_l.value - g.icon, self.pill_r.value + g.icon);
            // La franja entre el dock y el borde físico (taskbar) también cuenta como adentro.
            let gap_band = a >= a0 && a <= a1 && o < 0.0;
            let inside = (x >= r.left && x < r.right && y >= r.top && y < r.bottom) || gap_band;
            // La taskbar se vuelve a poner encima al cambiar el foco: recuperar el frente.
            if inside {
                let under = unsafe { WindowFromPoint(pt) };
                let root = unsafe { GetAncestor(under, GA_ROOT) };
                if root != self.hwnd && root != self.preview.hwnd {
                    crate::zorder::raise_topmost(self.hwnd);
                }
            }
            if self.mouse.is_none() || self.drag.is_some() || self.menu_open {
                return;
            }
            if !inside && !self.preview.mouse_inside {
                self.on_mouse_leave();
            }
        }
    }

    pub fn autohide_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_AUTOHIDE);
        }
        // Venció el "mostrar a mano" (Ctrl+Alt+D).
        self.peek_until = None;
        self.update_autohide(true);
    }

    pub fn on_appbar_notify(&mut self, wp: WPARAM, lp: LPARAM) {
        const ABN_POSCHANGED: usize = 1;
        const ABN_FULLSCREENAPP: usize = 2;
        match wp.0 {
            ABN_POSCHANGED => {
                self.position_window();
                self.kick();
            }
            ABN_FULLSCREENAPP => self.set_fullscreen(lp.0 != 0),
            _ => {}
        }
    }

    pub fn shutdown(&mut self) {
        self.preview.hide();
        if self.appbar {
            system::appbar_remove(self.hwnd);
            self.appbar = false;
        }
        system::restore_taskbar();
    }
}

/// Un anclaje tiene que ser una app del shell o una ruta que exista.
fn pin_valid(p: &str) -> bool {
    p.to_lowercase().starts_with(&shell::APPS_FOLDER.to_lowercase()) || std::path::Path::new(p).exists()
}

thread_local! {
    static MEDIA_STATE: std::cell::RefCell<crate::media::NowPlaying> = std::cell::RefCell::new(Default::default());
}

const DIAS: [&str; 7] = ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"];
const MESES: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
const MESES_LARGO: [&str; 12] = ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];

/// (especificación del ícono, tooltip) de un docklet. None si no aplica en este equipo.
fn docklet_spec(path: &str) -> Option<(String, String)> {
    let name = path.strip_prefix("glassdock:")?;
    match name {
        "desktop" => Some(("glassdock:desktop".into(), "Mostrar escritorio".into())),
        "clock" => {
            let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            let spec = format!("glassdock:clock:{:02}:{:02}|{} {}", t.wHour, t.wMinute, t.wDay, MESES[(t.wMonth as usize).saturating_sub(1) % 12]);
            let tip = format!("{} {} de {}, {:02}:{:02}", DIAS[t.wDayOfWeek as usize % 7], t.wDay, MESES_LARGO[(t.wMonth as usize).saturating_sub(1) % 12], t.wHour, t.wMinute);
            Some((spec, tip))
        }
        "volume" => {
            let (v, m) = crate::sysinfo::volume().unwrap_or((0, false));
            Some((format!("glassdock:volume:{}:{}", v, m as u8), if m { "Volumen: silenciado".into() } else { format!("Volumen: {v}%") }))
        }
        "battery" => {
            let (v, c) = crate::sysinfo::battery()?;
            Some((format!("glassdock:battery:{}:{}", v, c as u8), format!("Batería: {v}%{}", if c { " (cargando)" } else { "" })))
        }
        "trash" => {
            let full = system::recycle_bin_full();
            Some((format!("shell:RecycleBinFolder#{}", full as u8), if full { "Papelera (con elementos)".into() } else { "Papelera (vacía)".into() }))
        }
        "launchpad" => Some(("glassdock:launchpad".into(), "Todas las apps".into())),
        n if n.starts_with("stack:") => {
            let dir = stack_dir(n);
            if !std::path::Path::new(&dir).is_dir() {
                return None;
            }
            let name = shell::display_name(&dir);
            Some((dir, format!("{name} (pila)")))
        }
        "media" => {
            let np = MEDIA_STATE.with(|s| s.borrow().clone());
            let tip = if np.title.is_empty() {
                "Nada en reproducción".to_string()
            } else if np.artist.is_empty() {
                np.title.clone()
            } else {
                format!("{} — {}", np.artist, np.title)
            };
            Some((format!("glassdock:media:{}", np.playing as u8), tip))
        }
        _ => None,
    }
}

/// Carpeta de un docklet "stack:<carpeta>", con %VARIABLES% expandidas.
pub fn stack_dir(name: &str) -> String {
    let raw = name.trim_start_matches("stack:");
    let mut out = String::new();
    let mut rest = raw;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) => {
                let var = &after[..j];
                out.push_str(&std::env::var(var).unwrap_or_default());
                rest = &after[j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn unpinned_path(id: &AppId) -> Option<String> {
    let exe = id.exe.clone();
    let packaged = exe.as_deref().is_some_and(|e| e.contains("\\windowsapps\\") || e.ends_with("applicationframehost.exe"));
    match (&id.aumid, exe) {
        (Some(a), _) if packaged => Some(format!("{}{}", shell::APPS_FOLDER, a)),
        (_, Some(e)) => Some(e),
        (Some(a), None) => Some(format!("{}{}", shell::APPS_FOLDER, a)),
        _ => None,
    }
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lp: LPARAM) -> windows_core::BOOL {
    let v = unsafe { &mut *(lp.0 as *mut Vec<HWND>) };
    v.push(hwnd);
    true.into()
}


