//! Ventana de configuración: UI nativa sobre composición, con el mismo vidrio que
//! el dock, previsualización en vivo (mini dock sobre fondos de muestra) y
//! aplicación inmediata al dock real. Se guarda sola; se puede deshacer.

use crate::anim::Spring;
use crate::config::{Align, AutoHide, Config, Edge, IconStyle, Indicator, MiddleClick, MonitorMode, PerformanceProfile, ThemeMode};
use crate::gfx::glass::{Glass, GlassStyle};
use crate::gfx::*;
use std::collections::HashMap;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_RESIZETOFIT};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{HSTRING, Interface, Result};
use windows_numerics::Vector3;

pub const T_APPLY: usize = 1;
pub const T_SAVE: usize = 2;
pub const T_ANIM: usize = 3;

type GetF = fn(&Config) -> f32;
type SetF = fn(&mut Config, f32);
type GetB = fn(&Config) -> bool;
type SetB = fn(&mut Config, bool);
type GetC = fn(&Config) -> usize;
type SetC = fn(&mut Config, usize);

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Undo,
    Defaults,
    OpenToml,
    AddApp,
    IconPack,
    NoIconPack,
    FinishOnboarding,
    ExportDiagnostics,
}

#[derive(Clone)]
enum Kind {
    Header(&'static str),
    Note(&'static str),
    Slider { label: &'static str, min: f32, max: f32, get: GetF, set: SetF, fmt: fn(f32) -> String },
    Toggle { label: &'static str, get: GetB, set: SetB },
    Choice { label: &'static str, options: &'static [&'static str], get: GetC, set: SetC },
    Button { label: &'static str, act: Act },
    Pin(usize),
}

struct Row {
    kind: Kind,
    y: f32,
    h: f32,
    root: ContainerVisual,
    /// Zonas clickeables en coordenadas de contenido (x0, x1) con un valor asociado.
    hits: Vec<(f32, f32, i32)>,
}

const PAGES: [&str; 8] = ["Apariencia", "Íconos", "Dock", "Comportamiento", "Apps ancladas", "Sistema", "Rendimiento", "Primeros pasos"];
const BGS: [&str; 4] = ["Escritorio", "Claro", "Oscuro", "Colorido"];

fn pct(v: f32) -> String {
    format!("{:.0}%", v * 100.0)
}
fn px(v: f32) -> String {
    format!("{v:.0} px")
}
fn times(v: f32) -> String {
    format!("{v:.2}×")
}
fn num(v: f32) -> String {
    format!("{v:.1}")
}
fn deg(v: f32) -> String {
    format!("{v:.0}°")
}

fn performance_settings_changed(a: &Config, b: &Config) -> bool {
    a.max_zoom != b.max_zoom
        || a.animations != b.animations
        || a.bounce != b.bounce
        || a.previews != b.previews
        || a.dynamic_light != b.dynamic_light
        || a.reflection != b.reflection
        || a.glass_blur != b.glass_blur
        || a.glass_saturation != b.glass_saturation
        || a.icons != b.icons
}

fn page_rows(page: usize, cfg: &Config) -> Vec<Kind> {
    use Kind::*;
    match page {
        0 => vec![
            Header("Presets"),
            Choice {
                label: "Estilo general",
                options: &["Liquid Glass", "Frutiger Aero", "Minimal", "OLED"],
                get: |_| usize::MAX,
                set: |c, i| apply_preset(c, i),
            },
            Header("Vidrio del dock"),
            Slider { label: "Desenfoque", min: 0.0, max: 60.0, get: |c| c.glass_blur, set: |c, v| c.glass_blur = v, fmt: px },
            Slider { label: "Saturación del fondo", min: 0.0, max: 2.0, get: |c| c.glass_saturation, set: |c, v| c.glass_saturation = v, fmt: times },
            Slider { label: "Tinte", min: 0.0, max: 0.6, get: |c| c.glass_tint, set: |c, v| c.glass_tint = v, fmt: pct },
            Slider { label: "Borde brillante", min: 0.0, max: 1.0, get: |c| c.glass_rim, set: |c, v| c.glass_rim = v, fmt: pct },
            Toggle { label: "Tinte adaptado al fondo de pantalla", get: |c| c.adaptive_tint, set: |c, v| c.adaptive_tint = v },
            Choice {
                label: "Tema",
                options: &["Como Windows", "Claro", "Oscuro"],
                get: |c| match c.theme {
                    ThemeMode::System => 0,
                    ThemeMode::Light => 1,
                    ThemeMode::Dark => 2,
                },
                set: |c, i| c.theme = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark][i],
            },
        ],
        1 => vec![
            Choice { label: "Estilo de íconos", options: &["Vidrio líquido", "Windows"], get: |c| (c.icons.style == IconStyle::Native) as usize, set: |c, i| c.icons.style = if i == 0 { IconStyle::Glass } else { IconStyle::Native } },
            Header("Cuerpo"),
            Slider { label: "Vidrio interior", min: 0.0, max: 1.0, get: |c| c.icons.glass_body, set: |c, v| c.icons.glass_body = v, fmt: pct },
            Slider { label: "Opacidad del color", min: 0.0, max: 1.0, get: |c| c.icons.color_opacity, set: |c, v| c.icons.color_opacity = v, fmt: pct },
            Slider { label: "Saturación", min: 0.0, max: 2.5, get: |c| c.icons.saturation, set: |c, v| c.icons.saturation = v, fmt: times },
            Header("Luz"),
            Slider { label: "Bisel", min: 0.0, max: 2.0, get: |c| c.icons.bevel, set: |c, v| c.icons.bevel = v, fmt: num },
            Slider { label: "Ancho del bisel", min: 1.0, max: 30.0, get: |c| c.icons.bevel_width, set: |c, v| c.icons.bevel_width = v, fmt: px },
            Slider { label: "Especular", min: 0.0, max: 2.0, get: |c| c.icons.specular, set: |c, v| c.icons.specular = v, fmt: num },
            Slider { label: "Dureza del reflejo", min: 4.0, max: 200.0, get: |c| c.icons.shininess, set: |c, v| c.icons.shininess = v, fmt: num },
            Slider { label: "Gloss (Aero)", min: 0.0, max: 1.0, get: |c| c.icons.gloss, set: |c, v| c.icons.gloss = v, fmt: pct },
            Slider { label: "Altura del gloss", min: 0.1, max: 1.0, get: |c| c.icons.gloss_height, set: |c, v| c.icons.gloss_height = v, fmt: pct },
            Slider { label: "Dirección de la luz", min: 0.0, max: 360.0, get: |c| c.icons.light_angle, set: |c, v| c.icons.light_angle = v, fmt: deg },
            Slider { label: "Sombra", min: 0.0, max: 1.0, get: |c| c.icons.shadow, set: |c, v| c.icons.shadow = v, fmt: pct },
            Note("Clic derecho sobre un ícono del dock → \"Cambiar ícono…\" para usar una imagen propia."),
        ],
        2 => vec![
            Header("Tamaño"),
            Slider { label: "Tamaño de íconos", min: 32.0, max: 96.0, get: |c| c.icon_size, set: |c, v| c.icon_size = v.round(), fmt: px },
            Slider { label: "Magnificación", min: 1.0, max: 2.5, get: |c| c.max_zoom, set: |c, v| c.max_zoom = v, fmt: times },
            Slider { label: "Alcance del zoom", min: 1.0, max: 6.0, get: |c| c.zoom_range, set: |c, v| c.zoom_range = v, fmt: num },
            Header("Ubicación"),
            Choice {
                label: "Posición",
                options: &["Abajo", "Arriba", "Izquierda", "Derecha"],
                get: |c| match c.edge {
                    Edge::Bottom => 0,
                    Edge::Top => 1,
                    Edge::Left => 2,
                    Edge::Right => 3,
                },
                set: |c, i| c.edge = [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right][i],
            },
            Choice {
                label: "Alineación",
                options: &["Inicio", "Centro", "Fin"],
                get: |c| match c.align {
                    Align::Start => 0,
                    Align::Center => 1,
                    Align::End => 2,
                },
                set: |c, i| c.align = [Align::Start, Align::Center, Align::End][i],
            },
            Slider { label: "Desplazamiento", min: -600.0, max: 600.0, get: |c| c.offset, set: |c, v| c.offset = (v / 10.0).round() * 10.0, fmt: px },
            Choice {
                label: "Monitor",
                options: &["Principal", "Donde esté el mouse"],
                get: |c| (c.monitor == MonitorMode::Follow) as usize,
                set: |c, i| c.monitor = if i == 0 { MonitorMode::Primary } else { MonitorMode::Follow },
            },
            Toggle { label: "Botón Inicio (logo de Windows)", get: |c| c.start_button, set: |c, v| c.start_button = v },
            Toggle { label: "Menú Inicio propio (de vidrio)", get: |c| c.start_menu_glass, set: |c, v| c.start_menu_glass = v },
            Header("Detalles"),
            Choice {
                label: "Indicador de app abierta",
                options: &["Punto", "Barra", "Brillo", "Ninguno"],
                get: |c| match c.indicator {
                    Indicator::Dot => 0,
                    Indicator::Bar => 1,
                    Indicator::Glow => 2,
                    Indicator::None => 3,
                },
                set: |c, i| c.indicator = [Indicator::Dot, Indicator::Bar, Indicator::Glow, Indicator::None][i],
            },
            Toggle { label: "Luz que sigue al cursor en los íconos", get: |c| c.dynamic_light, set: |c, v| c.dynamic_light = v },
            Toggle { label: "Reflejo de los íconos", get: |c| c.reflection, set: |c, v| c.reflection = v },
            Toggle { label: "Rebote al abrir apps", get: |c| c.bounce, set: |c, v| c.bounce = v },
            Toggle { label: "Animaciones", get: |c| c.animations, set: |c, v| c.animations = v },
            Header("Docklets"),
            Toggle { label: "Reloj", get: |c| has_docklet(c, "clock"), set: |c, v| set_docklet(c, "clock", v) },
            Toggle { label: "Volumen (rueda para ajustar)", get: |c| has_docklet(c, "volume"), set: |c, v| set_docklet(c, "volume", v) },
            Toggle { label: "Batería (si el equipo tiene)", get: |c| has_docklet(c, "battery"), set: |c, v| set_docklet(c, "battery", v) },
            Toggle { label: "Mostrar escritorio", get: |c| has_docklet(c, "desktop"), set: |c, v| set_docklet(c, "desktop", v) },
            Toggle { label: "Papelera", get: |c| has_docklet(c, "trash"), set: |c, v| set_docklet(c, "trash", v) },
            Toggle { label: "Reproducción (música/video)", get: |c| has_docklet(c, "media"), set: |c, v| set_docklet(c, "media", v) },
            Toggle { label: "Todas las apps (Launchpad)", get: |c| has_docklet(c, "launchpad"), set: |c, v| set_docklet(c, "launchpad", v) },
            Toggle { label: "Pila de Descargas", get: |c| has_docklet(c, "stack:%USERPROFILE%\\Downloads"), set: |c, v| set_docklet(c, "stack:%USERPROFILE%\\Downloads", v) },
            Toggle { label: "Pila de Documentos", get: |c| has_docklet(c, "stack:%USERPROFILE%\\Documents"), set: |c, v| set_docklet(c, "stack:%USERPROFILE%\\Documents", v) },
        ],
        3 => vec![
            Choice {
                label: "Ocultar automáticamente",
                options: &["Nunca", "Siempre", "Inteligente"],
                get: |c| match c.autohide {
                    AutoHide::Off => 0,
                    AutoHide::Always => 1,
                    AutoHide::Smart => 2,
                },
                set: |c, i| c.autohide = [AutoHide::Off, AutoHide::Always, AutoHide::Smart][i],
            },
            Note("Siempre: aparece al llevar el mouse al borde. Inteligente: sólo se oculta si una ventana lo tapa."),
            Toggle { label: "Vista previa de ventanas", get: |c| c.previews, set: |c, v| c.previews = v },
            Toggle { label: "Minimizar al hacer clic en la app activa", get: |c| c.minimize_on_click, set: |c, v| c.minimize_on_click = v },
            Choice {
                label: "Click del medio",
                options: &["Nueva ventana", "Cerrar", "Minimizar"],
                get: |c| match c.middle_click {
                    MiddleClick::NewWindow => 0,
                    MiddleClick::Close => 1,
                    MiddleClick::Minimize => 2,
                },
                set: |c, i| c.middle_click = [MiddleClick::NewWindow, MiddleClick::Close, MiddleClick::Minimize][i],
            },
            Toggle { label: "La rueda del mouse recorre las ventanas de la app", get: |c| c.scroll_cycles, set: |c, v| c.scroll_cycles = v },
            Toggle { label: "Mostrar apps abiertas no ancladas", get: |c| c.show_running, set: |c, v| c.show_running = v },
            Toggle { label: "Sólo ventanas del escritorio virtual actual", get: |c| c.current_desktop_only, set: |c, v| c.current_desktop_only = v },
            Toggle { label: "Atajos: Ctrl+Alt+1…9 apps, D teclado, S configuración, A todas las apps", get: |c| c.hotkeys, set: |c, v| c.hotkeys = v },
        ],
        4 => {
            let mut v = vec![Header("Apps ancladas")];
            v.extend((0..cfg.pinned.len()).map(Pin));
            v.push(Button { label: "Agregar app…", act: Act::AddApp });
            v.push(Note("También podés arrastrar apps al dock desde el menú Inicio o el Explorador."));
            v
        }
        5 => vec![
            Toggle { label: "Ocultar la barra de tareas de Windows", get: |c| c.hide_taskbar, set: |c, v| c.hide_taskbar = v },
            Toggle { label: "Iniciar con Windows", get: |c| c.start_with_windows, set: |c, v| c.start_with_windows = v },
            Toggle { label: "Menos efectos con el ahorro de batería activo", get: |c| c.power_saver, set: |c, v| c.power_saver = v },
            Button { label: "Elegir carpeta de pack de íconos…", act: Act::IconPack },
            Button { label: "Quitar pack de íconos", act: Act::NoIconPack },
            Header("Cambios"),
            Button { label: "Deshacer cambios de esta sesión", act: Act::Undo },
            Button { label: "Restablecer valores por defecto", act: Act::Defaults },
            Button { label: "Abrir config.toml", act: Act::OpenToml },
            Button { label: "Exportar diagnóstico sin rutas personales", act: Act::ExportDiagnostics },
        ],
        6 => vec![
            Header("Equilibrio entre efectos y consumo"),
            Choice {
                label: "Perfil de rendimiento",
                options: &["Calidad", "Equilibrado", "Eficiente", "Personalizado"],
                get: |c| match c.performance_profile {
                    PerformanceProfile::Quality => 0,
                    PerformanceProfile::Balanced => 1,
                    PerformanceProfile::Efficient => 2,
                    PerformanceProfile::Custom => 3,
                },
                set: |c, i| c.apply_performance_profile([PerformanceProfile::Quality, PerformanceProfile::Balanced, PerformanceProfile::Efficient, PerformanceProfile::Custom][i]),
            },
            Note("Calidad conserva todos los efectos. Equilibrado usa los valores recomendados. Eficiente reduce blur, animaciones, previews y efectos de íconos."),
            Note("Al cambiar un ajuste avanzado, el perfil pasa a Personalizado. Los cambios se aplican al instante y se guardan automáticamente."),
        ],
        _ => vec![
            Header("Bienvenido a GlassDock"),
            Note("Elegí cómo equilibrar el aspecto y el consumo. Podés cambiar cada opción después en Configuración."),
            Choice {
                label: "Perfil inicial",
                options: &["Calidad", "Equilibrado", "Eficiente", "Personalizado"],
                get: |c| match c.performance_profile {
                    PerformanceProfile::Quality => 0,
                    PerformanceProfile::Balanced => 1,
                    PerformanceProfile::Efficient => 2,
                    PerformanceProfile::Custom => 3,
                },
                set: |c, i| c.apply_performance_profile([PerformanceProfile::Quality, PerformanceProfile::Balanced, PerformanceProfile::Efficient, PerformanceProfile::Custom][i]),
            },
            Choice {
                label: "Cuándo mostrar el dock",
                options: &["Siempre", "Al tocar el borde", "Si una ventana lo tapa"],
                get: |c| match c.autohide { AutoHide::Off => 0, AutoHide::Always => 1, AutoHide::Smart => 2 },
                set: |c, i| c.autohide = [AutoHide::Off, AutoHide::Always, AutoHide::Smart][i],
            },
            Note("Arrastrá aplicaciones al dock para anclarlas. Abrí Configuración con Ctrl+Alt+S; podés volver a esta guía desde Primeros pasos."),
            Button { label: "Listo, abrir configuración", act: Act::FinishOnboarding },
        ],
    }
}

fn has_docklet(c: &Config, name: &str) -> bool {
    c.docklets.iter().any(|d| d.eq_ignore_ascii_case(name))
}

fn set_docklet(c: &mut Config, name: &str, on: bool) {
    c.docklets.retain(|d| !d.eq_ignore_ascii_case(name));
    if on {
        c.docklets.push(name.to_string());
    }
}

pub fn apply_preset(c: &mut Config, i: usize) {
    let pins = c.pinned.clone();
    let ov = c.icons.overrides.clone();
    let d = Config::default();
    c.icons = d.icons.clone();
    c.icons.overrides = ov;
    match i {
        0 => {
            c.glass_blur = 26.0;
            c.glass_saturation = 1.8;
            c.glass_tint = 0.10;
            c.glass_rim = 0.35;
        }
        1 => {
            // Frutiger Aero: más gloss, más saturado, bisel marcado.
            c.glass_blur = 18.0;
            c.glass_saturation = 2.0;
            c.glass_tint = 0.14;
            c.glass_rim = 0.7;
            c.icons.gloss = 0.75;
            c.icons.gloss_height = 0.5;
            c.icons.saturation = 1.6;
            c.icons.bevel = 1.1;
            c.icons.specular = 1.2;
            c.icons.color_opacity = 0.9;
        }
        2 => {
            c.glass_blur = 30.0;
            c.glass_saturation = 1.4;
            c.glass_tint = 0.06;
            c.glass_rim = 0.0;
            c.icons.gloss = 0.0;
            c.icons.bevel = 0.35;
            c.icons.specular = 0.4;
            c.icons.shadow = 0.18;
        }
        _ => {
            c.glass_blur = 10.0;
            c.glass_saturation = 1.0;
            c.glass_tint = 0.6;
            c.glass_rim = 0.15;
            c.icons.gloss = 0.2;
            c.icons.glass_body = 0.3;
        }
    }
    c.pinned = pins;
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

pub struct Settings {
    pub hwnd: HWND,
    gfx: Gfx,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    s: f32,
    w: f32,
    h: f32,
    dark: bool,
    accent: Color,
    page: usize,
    rows: Vec<Row>,
    focused_row: Option<usize>,
    pub draft: Config,
    snapshot: Config,
    names: HashMap<String, String>,
    scroll: Spring,
    content_h: f32,
    drag_row: Option<usize>,
    bg_mode: usize,
    wallpaper: Option<CompositionDrawingSurface>,
    // capas
    chrome: ContainerVisual,
    preview: ContainerVisual,
    viewport: ContainerVisual,
    scroller: ContainerVisual,
    _bg_glass: Glass,
    preview_glass: Option<Glass>,
    apply_pending: bool,
    last_tick: std::time::Instant,
    save_error: bool,
}

impl Settings {
    // Geometría (en DIP; multiplicar por s)
    const W: f32 = 980.0;
    const H: f32 = 720.0;
    const MARGIN: f32 = 18.0; // sombra alrededor del vidrio
    const TITLE: f32 = 48.0;
    const SIDE: f32 = 200.0;
    const PREV_H: f32 = 210.0;

    fn content_x(&self) -> f32 {
        (Self::MARGIN + Self::SIDE + 16.0) * self.s
    }
    fn content_w(&self) -> f32 {
        self.w - self.content_x() - (Self::MARGIN + 24.0) * self.s
    }
    fn view_y(&self) -> f32 {
        (Self::MARGIN + Self::TITLE + Self::PREV_H + 18.0) * self.s
    }
    fn view_h(&self) -> f32 {
        self.h - self.view_y() - (Self::MARGIN + 14.0) * self.s
    }

    pub fn new(gfx: Gfx, hwnd: HWND, cfg: Config, names: HashMap<String, String>) -> Result<Settings> {
        let mon = crate::system::primary_monitor();
        let s = mon.scale;
        let (w, h) = (Self::W * s, Self::H * s);
        let x = mon.work.left + ((mon.work.right - mon.work.left) as f32 - w) as i32 / 2;
        let y = mon.work.top + ((mon.work.bottom - mon.work.top) as f32 - h) as i32 / 2;
        unsafe {
            let _ = SetWindowPos(hwnd, None, x, y, w as i32, h as i32, SWP_NOZORDER);
        }
        let target = gfx.target(hwnd)?;
        let root = gfx.container()?;
        target.SetRoot(&root)?;
        let dark = crate::system::system_dark();
        let accent = crate::system::accent_color().map(|(r, g, b)| color(255, r, g, b)).unwrap_or(color(255, 74, 163, 255));

        // Fondo de vidrio de toda la ventana
        let m = Self::MARGIN * s;
        let style = GlassStyle { blur: 40.0, saturation: 1.6, tint: if dark { 0.35 } else { 0.30 }, dark, shadow: true, vertical: false, rim: 0.3, tree: false, tint_rgb: None };
        let bg_glass = Glass::new(&gfx, 16.0 * s, s, style)?;
        bg_glass.set_bounds(m, m, w - 2.0 * m, h - 2.0 * m);
        bg_glass.set_light(0.2, 0.0);
        root.Children()?.InsertAtTop(&bg_glass.root)?;

        let chrome = gfx.container()?;
        let preview = gfx.container()?;
        let viewport = gfx.container()?;
        let scroller = gfx.container()?;
        viewport.Children()?.InsertAtTop(&scroller)?;
        for c in [&chrome, &preview, &viewport] {
            root.Children()?.InsertAtTop(c)?;
        }
        let first_run = !cfg.onboarding_complete;
        let mut st = Settings {
            hwnd,
            gfx,
            _target: target,
            root,
            s,
            w,
            h,
            dark,
            accent,
            page: if first_run { 7 } else { 0 },
            rows: Vec::new(),
            focused_row: None,
            snapshot: cfg.clone(),
            draft: cfg,
            names,
            scroll: Spring::new(0.0, 22.0, 1.0),
            content_h: 0.0,
            drag_row: None,
            bg_mode: 0,
            wallpaper: None,
            chrome,
            preview,
            viewport,
            scroller,
            _bg_glass: bg_glass,
            preview_glass: None,
            apply_pending: false,
            last_tick: std::time::Instant::now(),
            save_error: false,
        };
        let (vx, vy, vw, vh) = (st.content_x(), st.view_y(), st.content_w(), st.view_h());
        st.viewport.SetOffset(v3(vx, vy))?;
        st.viewport.SetSize(v2(vw, vh))?;
        let clip = st.gfx.comp.CreateInsetClip()?;
        st.viewport.SetClip(&clip)?;
        st.build_chrome()?;
        st.build_page()?;
        st.build_preview()?;
        let _ = &st.root;
        Ok(st)
    }

    fn fg(&self) -> D2D1_COLOR_F {
        if self.dark { rgba(1.0, 1.0, 1.0, 0.94) } else { rgba(0.05, 0.05, 0.08, 0.92) }
    }
    fn fg2(&self) -> D2D1_COLOR_F {
        if self.dark { rgba(1.0, 1.0, 1.0, 0.58) } else { rgba(0.05, 0.05, 0.08, 0.55) }
    }
    fn subtle(&self, a: u8) -> Color {
        if self.dark { color(a, 255, 255, 255) } else { color(a, 0, 0, 0) }
    }

    fn text(&self, parent: &ContainerVisual, t: &str, x: f32, y: f32, size: f32, weight: DWRITE_FONT_WEIGHT, c: D2D1_COLOR_F, max_w: f32) -> Result<(f32, f32)> {
        let (surf, tw, th) = self.gfx.text_surface(t, size * self.s, weight, c, max_w)?;
        let sp = self.gfx.sprite()?;
        sp.SetBrush(&self.gfx.surface_brush(&surf)?)?;
        sp.SetSize(v2(tw, th))?;
        sp.SetOffset(v3(x.round(), y.round()))?;
        parent.Children()?.InsertAtTop(&sp)?;
        Ok((tw, th))
    }

    fn rr(&self, parent: &ContainerVisual, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color) -> Result<SpriteVisual> {
        let sp = self.gfx.sprite()?;
        sp.SetBrush(&self.gfx.color_brush(c)?)?;
        sp.SetSize(v2(w, h))?;
        sp.SetOffset(v3(x.round(), y.round()))?;
        let clip = self.gfx.comp.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, w, h, v2(r, r), v2(r, r), v2(r, r), v2(r, r))?;
        sp.SetClip(&clip)?;
        parent.Children()?.InsertAtTop(&sp)?;
        Ok(sp)
    }

    fn title_close_rect(&self) -> (f32, f32, f32, f32) {
        let s = self.s;
        let m = Self::MARGIN * s;
        (self.w - m - 48.0 * s, m, self.w - m, m + Self::TITLE * s)
    }

    fn sidebar_item(&self, i: usize) -> (f32, f32, f32, f32) {
        let s = self.s;
        let m = Self::MARGIN * s;
        let y = m + (Self::TITLE + 8.0 + i as f32 * 42.0) * s;
        (m + 12.0 * s, y, m + (Self::SIDE - 4.0) * s, y + 36.0 * s)
    }

    fn bg_chip(&self, i: usize) -> (f32, f32, f32, f32) {
        let s = self.s;
        let x1 = self.content_x() + self.content_w();
        let w = 86.0 * s;
        let x = x1 - (BGS.len() - i) as f32 * (w + 6.0 * s) - 10.0 * s;
        let y = (Self::MARGIN + Self::TITLE + 10.0) * s;
        (x, y, x + w, y + 26.0 * s)
    }

    fn build_chrome(&mut self) -> Result<()> {
        let s = self.s;
        let m = Self::MARGIN * s;
        let c = self.chrome.clone();
        c.Children()?.RemoveAll()?;
        self.text(&c, "GlassDock — Configuración", m + 20.0 * s, m + 14.0 * s, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, self.fg(), 600.0 * s)?;
        let (x0, y0, x1, y1) = self.title_close_rect();
        self.text(&c, "\u{2715}", x0 + (x1 - x0) / 2.0 - 6.0 * s, y0 + (y1 - y0) / 2.0 - 9.0 * s, 13.0, DWRITE_FONT_WEIGHT_NORMAL, self.fg2(), 40.0 * s)?;
        // separador bajo el título
        let sep = self.subtle(28);
        self.rr(&c, m + 16.0 * s, m + Self::TITLE * s, self.w - 2.0 * m - 32.0 * s, s.max(1.0), 0.0, sep)?;
        for (i, name) in PAGES.iter().enumerate() {
            let (x0, y0, x1, y1) = self.sidebar_item(i);
            if i == self.page {
                self.rr(&c, x0, y0, x1 - x0, y1 - y0, 9.0 * s, self.subtle(30))?;
                self.rr(&c, x0 + 2.0 * s, y0 + 10.0 * s, 3.0 * s, y1 - y0 - 20.0 * s, 1.5 * s, self.accent)?;
            }
            let col = if i == self.page { self.fg() } else { self.fg2() };
            self.text(&c, name, x0 + 16.0 * s, y0 + 9.0 * s, 13.0, DWRITE_FONT_WEIGHT_NORMAL, col, (x1 - x0) - 20.0 * s)?;
        }
        Ok(())
    }

    fn build_page(&mut self) -> Result<()> {
        let _ = self.scroller.Children()?.RemoveAll();
        self.rows.clear();
        let kinds = page_rows(self.page, &self.draft);
        let mut y = 4.0 * self.s;
        for k in kinds {
            let h = self.s
                * match k {
                    Kind::Header(_) => 38.0,
                    Kind::Note(_) => 40.0,
                    Kind::Slider { .. } => 46.0,
                    Kind::Toggle { .. } => 44.0,
                    Kind::Choice { .. } => 48.0,
                    Kind::Button { .. } => 46.0,
                    Kind::Pin(_) => 46.0,
                };
            let root = self.gfx.container()?;
            root.SetOffset(v3(0.0, y))?;
            self.scroller.Children()?.InsertAtTop(&root)?;
            self.rows.push(Row { kind: k, y, h, root, hits: Vec::new() });
            y += h;
        }
        self.content_h = y + 12.0 * self.s;
        for i in 0..self.rows.len() {
            self.draw_row(i)?;
        }
        self.clamp_scroll();
        Ok(())
    }

    fn draw_row(&mut self, i: usize) -> Result<()> {
        let s = self.s;
        let cw = self.content_w();
        let row_root = self.rows[i].root.clone();
        row_root.Children()?.RemoveAll()?;
        let kind = self.rows[i].kind.clone();
        let h = self.rows[i].h;
        let label_w = 250.0 * s;
        let ctrl_x = label_w + 10.0 * s;
        let mut hits = Vec::new();
        if self.focused_row == Some(i) {
            self.rr(&row_root, 0.0, 2.0 * s, cw, h - 4.0 * s, 8.0 * s, self.subtle(22))?;
        }
        match kind {
            Kind::Header(t) => {
                self.text(&row_root, t, 0.0, h - 24.0 * s, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, self.fg2(), cw)?;
            }
            Kind::Note(t) => {
                self.text(&row_root, t, 0.0, 10.0 * s, 11.5, DWRITE_FONT_WEIGHT_NORMAL, self.fg2(), cw)?;
            }
            Kind::Slider { label, min, max, get, fmt, .. } => {
                let v = get(&self.draft);
                self.text(&row_root, label, 0.0, h / 2.0 - 9.0 * s, 13.0, DWRITE_FONT_WEIGHT_NORMAL, self.fg(), label_w)?;
                let tx0 = ctrl_x;
                let tx1 = cw - 80.0 * s;
                let ty = h / 2.0;
                let t = ((v - min) / (max - min)).clamp(0.0, 1.0);
                self.rr(&row_root, tx0, ty - 2.0 * s, tx1 - tx0, 4.0 * s, 2.0 * s, self.subtle(40))?;
                self.rr(&row_root, tx0, ty - 2.0 * s, (tx1 - tx0) * t, 4.0 * s, 2.0 * s, self.accent)?;
                let kx = tx0 + (tx1 - tx0) * t;
                let k = 18.0 * s;
                self.rr(&row_root, kx - k / 2.0, ty - k / 2.0 - 1.0 * s, k, k + 2.0 * s, k / 2.0, color(40, 0, 0, 0))?;
                self.rr(&row_root, kx - k / 2.0, ty - k / 2.0, k, k, k / 2.0, color(255, 250, 250, 252))?;
                self.text(&row_root, &fmt(v), tx1 + 16.0 * s, h / 2.0 - 9.0 * s, 12.5, DWRITE_FONT_WEIGHT_NORMAL, self.fg2(), 70.0 * s)?;
                hits.push((tx0 - 10.0 * s, tx1 + 10.0 * s, 0));
            }
            Kind::Toggle { label, get, .. } => {
                let on = get(&self.draft);
                self.text(&row_root, label, 0.0, h / 2.0 - 9.0 * s, 13.0, DWRITE_FONT_WEIGHT_NORMAL, self.fg(), cw - 80.0 * s)?;
                let (tw, th) = (44.0 * s, 24.0 * s);
                let tx = cw - tw - 4.0 * s;
                let ty = h / 2.0 - th / 2.0;
                self.rr(&row_root, tx, ty, tw, th, th / 2.0, if on { self.accent } else { self.subtle(46) })?;
                let k = th - 6.0 * s;
                let kx = if on { tx + tw - k - 3.0 * s } else { tx + 3.0 * s };
                self.rr(&row_root, kx, ty + 3.0 * s, k, k, k / 2.0, color(255, 255, 255, 255))?;
                hits.push((0.0, cw, 0));
            }
            Kind::Choice { label, options, get, .. } => {
                let sel = get(&self.draft);
                self.text(&row_root, label, 0.0, h / 2.0 - 9.0 * s, 13.0, DWRITE_FONT_WEIGHT_NORMAL, self.fg(), label_w)?;
                let mut x = ctrl_x;
                let bh = 30.0 * s;
                let by = h / 2.0 - bh / 2.0;
                let total_w = cw - ctrl_x;
                let each = (total_w / options.len() as f32).min(170.0 * s);
                self.rr(&row_root, x, by, each * options.len() as f32, bh, 9.0 * s, self.subtle(22))?;
                for (k, opt) in options.iter().enumerate() {
                    if k == sel {
                        self.rr(&row_root, x + 2.0 * s, by + 2.0 * s, each - 4.0 * s, bh - 4.0 * s, 7.0 * s, self.accent)?;
                    }
                    let col = if k == sel { rgba(1.0, 1.0, 1.0, 1.0) } else { self.fg() };
                    let (surf, tw, th) = self.gfx.text_surface(opt, 12.5 * s, DWRITE_FONT_WEIGHT_NORMAL, col, each - 8.0 * s)?;
                    let sp = self.gfx.sprite()?;
                    sp.SetBrush(&self.gfx.surface_brush(&surf)?)?;
                    sp.SetSize(v2(tw, th))?;
                    sp.SetOffset(v3((x + (each - tw) / 2.0).round(), (by + (bh - th) / 2.0).round()))?;
                    row_root.Children()?.InsertAtTop(&sp)?;
                    hits.push((x, x + each, k as i32));
                    x += each;
                }
            }
            Kind::Button { label, act } => {
                let (surf, tw, th) = self.gfx.text_surface(label, 13.0 * s, DWRITE_FONT_WEIGHT_NORMAL, self.fg(), cw)?;
                let bw = tw + 36.0 * s;
                let bh = 32.0 * s;
                let by = h / 2.0 - bh / 2.0;
                self.rr(&row_root, 0.0, by, bw, bh, 9.0 * s, self.subtle(if act == Act::AddApp { 40 } else { 26 }))?;
                let sp = self.gfx.sprite()?;
                sp.SetBrush(&self.gfx.surface_brush(&surf)?)?;
                sp.SetSize(v2(tw, th))?;
                sp.SetOffset(v3((18.0 * s).round(), (by + (bh - th) / 2.0).round()))?;
                row_root.Children()?.InsertAtTop(&sp)?;
                hits.push((0.0, bw, 0));
            }
            Kind::Pin(k) => {
                let path = self.draft.pinned.get(k).cloned().unwrap_or_default();
                let name = self.names.get(&path.to_lowercase()).cloned().unwrap_or_else(|| std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(path.clone()));
                self.rr(&row_root, 0.0, 3.0 * s, cw, h - 6.0 * s, 10.0 * s, self.subtle(16))?;
                self.text(&row_root, &name, 14.0 * s, 8.0 * s, 13.0, DWRITE_FONT_WEIGHT_NORMAL, self.fg(), cw - 200.0 * s)?;
                self.text(&row_root, &path, 14.0 * s, 25.0 * s, 10.0, DWRITE_FONT_WEIGHT_NORMAL, self.fg2(), cw - 200.0 * s)?;
                let bw = 34.0 * s;
                for (j, glyph) in ["\u{2191}", "\u{2193}", "\u{2715}"].iter().enumerate() {
                    let bx = cw - (3 - j) as f32 * (bw + 6.0 * s) - 4.0 * s;
                    self.rr(&row_root, bx, h / 2.0 - 14.0 * s, bw, 28.0 * s, 8.0 * s, self.subtle(26))?;
                    self.text(&row_root, glyph, bx + bw / 2.0 - 5.0 * s, h / 2.0 - 9.0 * s, 12.0, DWRITE_FONT_WEIGHT_NORMAL, self.fg(), bw)?;
                    hits.push((bx, bx + bw, j as i32));
                }
            }
        }
        self.rows[i].hits = hits;
        Ok(())
    }

    // ------------------------------------------------------------ preview

    fn load_wallpaper(&mut self) {
        if self.wallpaper.is_some() {
            return;
        }
        let Some(path) = crate::system::wallpaper_path() else { return };
        unsafe {
            let Ok(f) = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(&HSTRING::from(path), None) else { return };
            let Ok(hbm) = f.GetImage(SIZE { cx: 960, cy: 540 }, SIIGBF_RESIZETOFIT) else { return };
            let mut bm = BITMAP::default();
            GetObjectW(hbm.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _));
            let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
                ..Default::default()
            };
            let mut px = vec![0u8; (w * h * 4) as usize];
            let dc = GetDC(None);
            GetDIBits(dc, hbm, 0, h as u32, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
            ReleaseDC(None, dc);
            let _ = DeleteObject(hbm.into());
            for p in px.chunks_mut(4) {
                p[3] = 255;
            }
            let Ok(surf) = self.gfx.surface(w, h) else { return };
            let _ = self.gfx.draw(&surf, |dc| {
                let props = windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: windows::Win32::Graphics::Direct2D::Common::D2D1_PIXEL_FORMAT {
                        format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                };
                if let Ok(b) = dc.CreateBitmap(windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U { width: w as u32, height: h as u32 }, Some(px.as_ptr() as _), (w * 4) as u32, &props) {
                    dc.DrawBitmap(&b, None, 1.0, windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                }
            });
            self.wallpaper = Some(surf);
        }
    }

    fn gradient(&self, stops: &[(f32, Color)], diag: bool) -> Result<CompositionBrush> {
        let b = self.gfx.comp.CreateLinearGradientBrush()?;
        b.SetStartPoint(v2(0.0, 0.0))?;
        b.SetEndPoint(if diag { v2(1.0, 1.0) } else { v2(0.0, 1.0) })?;
        for (o, c) in stops {
            b.ColorStops()?.Append(&self.gfx.comp.CreateColorGradientStopWithOffsetAndColor(*o, *c)?)?;
        }
        b.cast()
    }

    pub fn build_preview(&mut self) -> Result<()> {
        let s = self.s;
        let p = self.preview.clone();
        p.Children()?.RemoveAll()?;
        let (x, y) = (self.content_x(), (Self::MARGIN + Self::TITLE + 12.0) * s);
        let (w, h) = (self.content_w(), Self::PREV_H * s);
        p.SetOffset(v3(x, y))?;
        p.SetSize(v2(w, h))?;

        // Fondo de muestra con esquinas redondeadas
        let bg = self.gfx.sprite()?;
        bg.SetSize(v2(w, h))?;
        let brush: CompositionBrush = match self.bg_mode {
            0 => {
                self.load_wallpaper();
                match &self.wallpaper {
                    Some(sf) => {
                        let b = self.gfx.surface_brush(sf)?;
                        b.SetStretch(CompositionStretch::UniformToFill)?;
                        b.cast()?
                    }
                    None => self.gradient(&[(0.0, color(255, 90, 60, 200)), (1.0, color(255, 230, 110, 150))], true)?,
                }
            }
            1 => self.gradient(&[(0.0, color(255, 240, 244, 250)), (0.6, color(255, 214, 226, 242)), (1.0, color(255, 246, 225, 214))], true)?,
            2 => self.gradient(&[(0.0, color(255, 18, 20, 30)), (1.0, color(255, 36, 40, 58))], true)?,
            _ => self.gradient(&[(0.0, color(255, 255, 94, 140)), (0.45, color(255, 255, 170, 60)), (1.0, color(255, 60, 140, 255))], true)?,
        };
        bg.SetBrush(&brush)?;
        let r = 14.0 * s;
        bg.SetClip(&self.gfx.comp.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, w, h, v2(r, r), v2(r, r), v2(r, r), v2(r, r))?)?;
        p.Children()?.InsertAtTop(&bg)?;

        // Mini dock con los íconos reales
        let arts = crate::with_dock(|d| (d.preview_arts(7), d.tile_size())).unwrap_or_default();
        let (arts, tile) = arts;
        let icon = (self.draft.icon_size * s).min(56.0 * s);
        let z = self.draft.max_zoom;
        let pad = (icon * 0.17).round();
        let gap = (icon * 0.12).round();
        let n = arts.len().max(1);
        let hover = 2usize.min(n - 1);
        let sizes: Vec<f32> = (0..n)
            .map(|i| {
                let d = ((i as f32 - hover as f32).abs() / self.draft.zoom_range.max(1.0)).min(1.0);
                icon * (1.0 + (z - 1.0) * (0.5 + 0.5 * (std::f32::consts::PI * d).cos()))
            })
            .collect();
        let total: f32 = sizes.iter().sum::<f32>() + gap * (n as f32 - 1.0);
        let thick = icon + 2.0 * pad;
        let dock_w = total + 2.0 * pad;
        let dx = (w - dock_w) / 2.0;
        let dy = h - thick - 16.0 * s;
        let gs = GlassStyle {
            blur: self.draft.glass_blur,
            saturation: self.draft.glass_saturation,
            tint: self.draft.glass_tint,
            dark: self.dark,
            shadow: true,
            vertical: false,
            rim: self.draft.glass_rim,
            tree: true,
            tint_rgb: None,
        };
        let glass = Glass::new(&self.gfx, (thick * 0.40).round(), s, gs)?;
        glass.set_bounds(dx, dy, dock_w, thick);
        glass.set_light(0.4, 0.0);
        p.Children()?.InsertAtTop(&glass.root)?;
        let mut cx = dx + pad;
        for (i, art) in arts.iter().enumerate() {
            let sz = sizes[i];
            let c = self.gfx.container()?;
            c.SetSize(v2(tile, tile))?;
            let k = sz / tile.max(1.0);
            c.SetScale(Vector3 { X: k, Y: k, Z: 1.0 })?;
            c.SetOffset(v3(cx.round(), (dy + pad + icon - sz).round()))?;
            let [mask, col, shine, shadow] = art;
            let layers: [(&CompositionDrawingSurface, bool); 4] = [(shadow, false), (mask, true), (col, false), (shine, false)];
            for (surf, is_body) in layers {
                let sp = self.gfx.sprite()?;
                sp.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
                if is_body {
                    if self.draft.icons.style == IconStyle::Native || self.draft.icons.glass_body < 0.01 {
                        continue;
                    }
                    let tint = if self.dark { [1.0, 1.0, 1.0, 0.06] } else { [1.0, 1.0, 1.0, 0.18] };
                    let src = self.gfx.glass_brush_on(self.draft.glass_blur * s * 0.5, self.draft.glass_saturation, tint, true)?;
                    let m = self.gfx.comp.CreateMaskBrush()?;
                    m.SetSource(&src)?;
                    m.SetMask(&self.gfx.surface_brush(surf)?)?;
                    sp.SetBrush(&m)?;
                    sp.SetOpacity(self.draft.icons.glass_body)?;
                } else {
                    sp.SetBrush(&self.gfx.surface_brush(surf)?)?;
                }
                c.Children()?.InsertAtTop(&sp)?;
            }
            p.Children()?.InsertAtTop(&c)?;
            cx += sz + gap;
        }
        self.preview_glass = Some(glass);

        // Selector de fondo
        for (i, name) in BGS.iter().enumerate() {
            let (x0, y0, x1, y1) = self.bg_chip(i);
            let (lx, ly) = (x0 - x, y0 - y);
            let chip_c = if i == self.bg_mode { color(200, 255, 255, 255) } else { color(90, 0, 0, 0) };
            self.rr(&p, lx, ly, x1 - x0, y1 - y0, 13.0 * s, chip_c)?;
            let tc = if i == self.bg_mode { rgba(0.05, 0.05, 0.08, 0.95) } else { rgba(1.0, 1.0, 1.0, 0.95) };
            let (surf, tw, th) = self.gfx.text_surface(name, 11.5 * s, DWRITE_FONT_WEIGHT_SEMI_BOLD, tc, x1 - x0)?;
            let sp = self.gfx.sprite()?;
            sp.SetBrush(&self.gfx.surface_brush(&surf)?)?;
            sp.SetSize(v2(tw, th))?;
            sp.SetOffset(v3((lx + (x1 - x0 - tw) / 2.0).round(), (ly + (y1 - y0 - th) / 2.0).round()))?;
            p.Children()?.InsertAtTop(&sp)?;
        }
        self.text(&p, "Vista previa", 14.0 * s, 12.0 * s, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, rgba(1.0, 1.0, 1.0, 0.9), 200.0 * s)?;
        Ok(())
    }

    // ------------------------------------------------------------ input

    fn clamp_scroll(&mut self) {
        let max = (self.content_h - self.view_h()).max(0.0);
        self.scroll.target = self.scroll.target.clamp(0.0, max);
    }

    pub fn on_wheel(&mut self, delta: i16) {
        self.scroll.target -= delta as f32 / 120.0 * 60.0 * self.s;
        self.clamp_scroll();
        self.start_anim();
    }

    fn start_anim(&mut self) {
        self.last_tick = std::time::Instant::now();
        unsafe {
            SetTimer(Some(self.hwnd), T_ANIM, 8, None);
        }
    }

    pub fn anim_tick(&mut self) {
        let dt = self.last_tick.elapsed().as_secs_f32().min(0.05);
        self.last_tick = std::time::Instant::now();
        let moving = self.scroll.step(dt);
        let _ = self.scroller.SetOffset(v3(0.0, -self.scroll.value.round()));
        if !moving {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_ANIM);
            }
        }
    }

    pub fn hit_caption(&self, x: f32, y: f32) -> bool {
        let m = Self::MARGIN * self.s;
        let (cx0, ..) = self.title_close_rect();
        y >= m && y < m + Self::TITLE * self.s && x < cx0 && x > m
    }

    fn content_point(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let (vx, vy) = (self.content_x(), self.view_y());
        if x >= vx && x < vx + self.content_w() && y >= vy && y < vy + self.view_h() {
            Some((x - vx, y - vy + self.scroll.value))
        } else {
            None
        }
    }

    /// Devuelve true si hay que cerrar la ventana.
    pub fn on_down(&mut self, x: f32, y: f32) -> bool {
        let (c0, c1, c2, c3) = self.title_close_rect();
        if x >= c0 && x < c2 && y >= c1 && y < c3 {
            return true;
        }
        for i in 0..PAGES.len() {
            let (a0, b0, a1, b1) = self.sidebar_item(i);
            if x >= a0 && x < a1 && y >= b0 && y < b1 {
                if self.page != i {
                    self.page = i;
                    self.focused_row = None;
                    self.scroll.snap(0.0);
                    let _ = self.scroller.SetOffset(v3(0.0, 0.0));
                    let _ = self.build_chrome();
                    let _ = self.build_page();
                }
                return false;
            }
        }
        for i in 0..BGS.len() {
            let (a0, b0, a1, b1) = self.bg_chip(i);
            if x >= a0 && x < a1 && y >= b0 && y < b1 {
                self.bg_mode = i;
                let _ = self.build_preview();
                return false;
            }
        }
        let Some((cx, cy)) = self.content_point(x, y) else { return false };
        let Some(ri) = self.rows.iter().position(|r| cy >= r.y && cy < r.y + r.h) else { return false };
        let kind = self.rows[ri].kind.clone();
        if matches!(&kind, Kind::Toggle { .. } | Kind::Choice { .. } | Kind::Slider { .. } | Kind::Button { .. } | Kind::Pin(_)) {
            let old = self.focused_row.replace(ri);
            if let Some(old) = old.filter(|old| *old != ri) { let _ = self.draw_row(old); }
            let _ = self.draw_row(ri);
        }
        let hit = self.rows[ri].hits.iter().find(|(a, b, _)| cx >= *a && cx < *b).map(|h| h.2);
        match kind {
            Kind::Slider { .. } if hit.is_some() => {
                self.drag_row = Some(ri);
                self.slide(ri, cx);
                unsafe {
                    SetCapture(self.hwnd);
                }
            }
            Kind::Toggle { get, set, .. } => {
                let before = self.draft.clone();
                let v = !get(&self.draft);
                set(&mut self.draft, v);
                if performance_settings_changed(&before, &self.draft) {
                    self.draft.performance_profile = PerformanceProfile::Custom;
                }
                self.changed(Some(ri));
            }
            Kind::Choice { label, set, .. } => {
                if let Some(k) = hit {
                    let before = self.draft.clone();
                    set(&mut self.draft, k as usize);
                    if label != "Perfil de rendimiento" && label != "Perfil inicial" && performance_settings_changed(&before, &self.draft) {
                        self.draft.performance_profile = PerformanceProfile::Custom;
                    }
                    self.changed(None);
                }
            }
            Kind::Button { act, .. } if hit.is_some() => self.action(act),
            Kind::Pin(k) => match hit {
                Some(0) if k > 0 => {
                    self.draft.pinned.swap(k, k - 1);
                    self.changed(None);
                }
                Some(1) if k + 1 < self.draft.pinned.len() => {
                    self.draft.pinned.swap(k, k + 1);
                    self.changed(None);
                }
                Some(2) => {
                    self.draft.pinned.remove(k);
                    self.changed(None);
                }
                _ => {}
            },
            _ => {}
        }
        false
    }

    pub fn on_move(&mut self, x: f32, y: f32) {
        if let Some(ri) = self.drag_row {
            let cx = x - self.content_x();
            let _ = y;
            self.slide(ri, cx);
        }
    }

    pub fn on_up(&mut self) {
        if self.drag_row.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
            self.apply_now();
        }
    }

    fn slide(&mut self, ri: usize, cx: f32) {
        if let Kind::Slider { min, max, set, .. } = self.rows[ri].kind {
            let before = self.draft.clone();
            let (a, b, _) = self.rows[ri].hits[0];
            let (tx0, tx1) = (a + 10.0 * self.s, b - 10.0 * self.s);
            let t = ((cx - tx0) / (tx1 - tx0)).clamp(0.0, 1.0);
            set(&mut self.draft, min + (max - min) * t);
            if performance_settings_changed(&before, &self.draft) {
                self.draft.performance_profile = PerformanceProfile::Custom;
            }
            self.changed(Some(ri));
        }
    }

    fn action(&mut self, act: Act) {
        match act {
            Act::Undo => {
                self.draft = self.snapshot.clone();
                self.changed(None);
            }
            Act::Defaults => {
                let pins = self.draft.pinned.clone();
                let ov = self.draft.icons.overrides.clone();
                self.draft = Config { pinned: pins, ..Config::default() };
                self.draft.icons.overrides = ov;
                let profile = self.draft.performance_profile;
                self.changed(None);
                self.draft.performance_profile = profile;
            }
            Act::OpenToml => crate::system::edit_config(),
            Act::IconPack => {
                if let Some(p) = crate::pick_folder("Carpeta del pack de íconos") {
                    self.draft.icon_pack = p;
                    self.changed(None);
                }
            }
            Act::NoIconPack => {
                self.draft.icon_pack.clear();
                self.changed(None);
            }
            Act::FinishOnboarding => {
                self.draft.onboarding_complete = true;
                self.page = 0;
                let _ = self.build_chrome();
                let profile = self.draft.performance_profile;
                self.changed(None);
                self.draft.performance_profile = profile;
            }
            Act::ExportDiagnostics => self.export_diagnostics(),
            Act::AddApp => {
                if let Some(p) = crate::pick_file("Elegí una app", "Apps y accesos directos", "*.exe;*.lnk;*.appref-ms;*.url") {
                    if !self.draft.pinned.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                        self.draft.pinned.push(p);
                    }
                    self.changed(None);
                }
            }
        }
    }

    /// Un control cambió: redibujar, programar aplicación al dock y guardado.
    fn changed(&mut self, row: Option<usize>) {
        match row {
            Some(r) => {
                let _ = self.draw_row(r);
            }
            None => {
                let _ = self.build_page();
            }
        }
        self.apply_pending = true;
        unsafe {
            // Aplicar como mucho ~8 veces por segundo mientras se arrastra.
            SetTimer(Some(self.hwnd), T_APPLY, 120, None);
            SetTimer(Some(self.hwnd), T_SAVE, 450, None);
        }
    }

    pub fn on_key(&mut self, key: u32, shift: bool) -> bool {
        if key == 0x09 { // Tab / Shift+Tab
            let interactive: Vec<usize> = self.rows.iter().enumerate().filter_map(|(i, row)| {
                matches!(&row.kind, Kind::Slider { .. } | Kind::Toggle { .. } | Kind::Choice { .. } | Kind::Button { .. } | Kind::Pin(_)).then_some(i)
            }).collect();
            if interactive.is_empty() { return true; }
            let current = self.focused_row.and_then(|row| interactive.iter().position(|&i| i == row));
            let pos = match (current, shift) {
                (None, false) => 0,
                (None, true) => interactive.len() - 1,
                (Some(i), false) => (i + 1) % interactive.len(),
                (Some(0), true) => interactive.len() - 1,
                (Some(i), true) => i - 1,
            };
            if let Some(old) = self.focused_row { let _ = self.draw_row(old); }
            let row = interactive[pos];
            self.focused_row = Some(row);
            let top = self.rows[row].y;
            let bottom = top + self.rows[row].h;
            let mut scroll = self.scroll.value;
            if top < scroll { scroll = top; }
            if bottom > scroll + self.view_h() { scroll = bottom - self.view_h(); }
            self.scroll.snap(scroll.max(0.0));
            let _ = self.scroller.SetOffset(v3(0.0, -self.scroll.value.round()));
            let _ = self.draw_row(row);
            return true;
        }
        let Some(ri) = self.focused_row else { return false };
        let kind = self.rows[ri].kind.clone();
        match kind {
            Kind::Toggle { get, set, .. } if matches!(key, 0x20 | 0x25 | 0x27) => {
                let before = self.draft.clone();
                let current = get(&self.draft);
                let next = if key == 0x25 { false } else if key == 0x27 { true } else { !current };
                set(&mut self.draft, next);
                if performance_settings_changed(&before, &self.draft) { self.draft.performance_profile = PerformanceProfile::Custom; }
                self.changed(Some(ri));
            }
            Kind::Choice { label, options, get, set } if matches!(key, 0x25 | 0x27) => {
                let before = self.draft.clone();
                let old = get(&self.draft).min(options.len().saturating_sub(1));
                let next = if key == 0x27 { (old + 1) % options.len() } else { (old + options.len() - 1) % options.len() };
                set(&mut self.draft, next);
                if label != "Perfil de rendimiento" && label != "Perfil inicial" && performance_settings_changed(&before, &self.draft) {
                    self.draft.performance_profile = PerformanceProfile::Custom;
                }
                self.changed(None);
            }
            Kind::Slider { min, max, get, set, .. } if matches!(key, 0x25 | 0x27 | 0x26 | 0x28) => {
                let before = self.draft.clone();
                let direction = if matches!(key, 0x27 | 0x26) { 1.0 } else { -1.0 };
                let next = (get(&self.draft) + direction * (max - min) / 100.0).clamp(min, max);
                set(&mut self.draft, next);
                if performance_settings_changed(&before, &self.draft) { self.draft.performance_profile = PerformanceProfile::Custom; }
                self.changed(Some(ri));
            }
            Kind::Button { act, .. } if matches!(key, 0x20 | 0x0D) => self.action(act),
            Kind::Pin(pin) if key == 0x2E && pin < self.draft.pinned.len() => {
                self.draft.pinned.remove(pin);
                self.focused_row = None;
                self.changed(None);
            }
            Kind::Pin(pin) if matches!(key, 0x26 | 0x28) && pin < self.draft.pinned.len() => {
                let target = if key == 0x26 { pin.checked_sub(1) } else { (pin + 1 < self.draft.pinned.len()).then_some(pin + 1) };
                if let Some(target) = target {
                    self.draft.pinned.swap(pin, target);
                    self.focused_row = Some(if key == 0x26 { ri - 1 } else { ri + 1 });
                    self.changed(None);
                }
            }
            _ => return false,
        }
        true
    }

    fn export_diagnostics(&self) {
        let profile = match self.draft.performance_profile {
            PerformanceProfile::Quality => "calidad",
            PerformanceProfile::Balanced => "equilibrado",
            PerformanceProfile::Efficient => "eficiente",
            PerformanceProfile::Custom => "personalizado",
        };
        let report = format!(
            "GlassDock {}\nArquitectura: {}\nPerfil: {}\nApps ancladas: {}\nDocklets: {}\nMemoria privada: {:.1} MB\n\nEste informe no incluye rutas, nombres de ventanas ni datos de uso.\n",
            env!("CARGO_PKG_VERSION"), std::env::consts::ARCH, profile,
            self.draft.pinned.len(), self.draft.docklets.len(), crate::system::private_mb()
        );
        let dir = crate::config::dir();
        let result = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join("diagnostics.txt"), report));
        let (message, flags) = match result {
            Ok(()) => (format!("Informe guardado en:\n{}", dir.join("diagnostics.txt").display()), MB_OK | MB_ICONINFORMATION),
            Err(e) => (format!("No se pudo guardar el informe: {e}"), MB_OK | MB_ICONERROR),
        };
        unsafe {
            let _ = MessageBoxW(Some(self.hwnd), &HSTRING::from(message), &HSTRING::from("GlassDock"), flags);
        }
    }

    pub fn apply_now(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_APPLY);
        }
        if !self.apply_pending {
            return;
        }
        self.apply_pending = false;
        let cfg = self.draft.clone();
        crate::with_dock(move |d| {
            let saved = d.last_saved.clone();
            d.cfg = cfg;
            let _ = d.apply_config(false);
            d.last_saved = saved;
        });
        let _ = self.build_preview();
    }

    pub fn save_now(&mut self) -> bool {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_SAVE);
        }
        self.apply_now();
        let ok = crate::with_dock(|d| d.save_config()).unwrap_or(false);
        if !ok && !self.save_error {
            self.save_error = true;
            unsafe {
                let _ = MessageBoxW(
                    Some(self.hwnd),
                    &HSTRING::from("No se pudo guardar la configuración. El archivo anterior se conservó. Revisá el espacio libre y los permisos de la carpeta de GlassDock; un nuevo cambio volverá a intentar guardarla."),
                    &HSTRING::from("GlassDock — error al guardar"),
                    MB_OK | MB_ICONERROR,
                );
            }
        } else if ok {
            self.save_error = false;
        }
        ok
    }

    pub fn finish_onboarding(&mut self) {
        self.draft.onboarding_complete = true;
    }

    /// El config cambió desde afuera (edición manual del TOML).
    pub fn sync_from(&mut self, cfg: &Config) {
        if self.drag_row.is_some() || self.apply_pending {
            return;
        }
        self.draft = cfg.clone();
        let _ = self.build_page();
        let _ = self.build_preview();
    }

    /// Los íconos del dock se reprocesaron: refrescar el mini dock.
    pub fn icons_updated(&mut self) {
        let _ = self.build_preview();
    }

    /// Estado para E2E: controles visibles con su rect en pantalla.
    pub fn dump(&self) -> String {
        let mut rows = Vec::new();
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut wr);
        }
        for r in &self.rows {
            let label = match &r.kind {
                Kind::Header(t) | Kind::Note(t) => t.to_string(),
                Kind::Slider { label, .. } | Kind::Toggle { label, .. } | Kind::Choice { label, .. } | Kind::Button { label, .. } => label.to_string(),
                Kind::Pin(k) => format!("pin:{}", self.draft.pinned.get(*k).cloned().unwrap_or_default()),
            };
            let vy = self.view_y() + r.y - self.scroll.value + r.h / 2.0;
            let hits: Vec<String> = r.hits.iter().map(|(a, b, v)| format!("[{},{},{}]", wr.left as f32 + self.content_x() + a, wr.left as f32 + self.content_x() + b, v)).collect();
            rows.push(format!("{{\"label\":{:?},\"y\":{},\"visible\":{},\"hits\":[{}]}}", label, wr.top as f32 + vy, vy > self.view_y() && vy < self.view_y() + self.view_h(), hits.join(",")));
        }
        let pages: Vec<String> = (0..PAGES.len())
            .map(|i| {
                let (a, b, c, d) = self.sidebar_item(i);
                format!("[{},{}]", wr.left as f32 + (a + c) / 2.0, wr.top as f32 + (b + d) / 2.0)
            })
            .collect();
        let chips: Vec<String> = (0..BGS.len())
            .map(|i| {
                let (a, b, c, d) = self.bg_chip(i);
                format!("[{},{}]", wr.left as f32 + (a + c) / 2.0, wr.top as f32 + (b + d) / 2.0)
            })
            .collect();
        let (c0, c1, c2, c3) = self.title_close_rect();
        format!(
            "{{\"page\":{},\"bg\":{},\"window\":[{},{},{},{}],\"close\":[{},{}],\"pages\":[{}],\"bgs\":[{}],\"rows\":[{}]}}",
            self.page,
            self.bg_mode,
            wr.left,
            wr.top,
            wr.right,
            wr.bottom,
            wr.left as f32 + (c0 + c2) / 2.0,
            wr.top as f32 + (c1 + c3) / 2.0,
            pages.join(","),
            chips.join(","),
            rows.join(",")
        )
    }
}
