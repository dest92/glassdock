//! Configuración persistente en %APPDATA%\GlassDock\config.toml.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MonitorMode {
    /// Siempre en el monitor principal.
    Primary,
    /// Aparece en el monitor donde el mouse toca el borde.
    Follow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AutoHide {
    /// Siempre visible (reserva espacio en el escritorio).
    Off,
    /// Oculto hasta que el mouse toca el borde.
    Always,
    /// Se oculta sólo cuando una ventana lo tapa.
    Smart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Indicator {
    Dot,
    Bar,
    Glow,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MiddleClick {
    NewWindow,
    Close,
    Minimize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IconStyle {
    /// El ícono mismo se vuelve vidrio (su silueta define la forma).
    Glass,
    /// Ícono original de Windows.
    Native,
}

/// Balance between visual effects and resource use, selected explicitly by the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PerformanceProfile {
    Quality,
    #[default]
    Balanced,
    Efficient,
    Custom,
}

/// Parámetros del efecto "vidrio líquido" sobre los íconos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IconGlass {
    /// glass | native
    pub style: IconStyle,
    /// Opacidad del fondo desenfocado dentro de la silueta (0 = sin vidrio).
    pub glass_body: f32,
    /// Opacidad de los colores del ícono (menos = más transparente).
    pub color_opacity: f32,
    /// Saturación de los colores (1 = original).
    pub saturation: f32,
    /// Intensidad del bisel de luz/sombra en los bordes.
    pub bevel: f32,
    /// Ancho del bisel, en px sobre un ícono de 256.
    pub bevel_width: f32,
    /// Brillo especular del borde.
    pub specular: f32,
    /// Dureza del especular (más alto = reflejo más fino).
    pub shininess: f32,
    /// Intensidad del gloss superior estilo Frutiger Aero.
    pub gloss: f32,
    /// Qué fracción del ícono cubre el gloss (desde arriba).
    pub gloss_height: f32,
    /// De dónde viene la luz, en grados (225 = arriba a la izquierda).
    pub light_angle: f32,
    /// Opacidad de la sombra.
    pub shadow: f32,
    /// Íconos personalizados: ruta de la app → imagen (.png, .ico, .exe…).
    pub overrides: std::collections::BTreeMap<String, String>,
}

impl Default for IconGlass {
    fn default() -> Self {
        Self {
            style: IconStyle::Glass,
            glass_body: 0.9,
            color_opacity: 0.78,
            saturation: 1.25,
            bevel: 0.75,
            bevel_width: 10.0,
            specular: 0.85,
            shininess: 36.0,
            gloss: 0.38,
            gloss_height: 0.52,
            light_angle: 235.0,
            shadow: 0.30,
            overrides: Default::default(),
        }
    }
}

impl IconGlass {
    fn sanitized(mut self) -> Self {
        let d = IconGlass::default();
        for (v, dv) in [
            (&mut self.glass_body, d.glass_body),
            (&mut self.color_opacity, d.color_opacity),
            (&mut self.saturation, d.saturation),
            (&mut self.bevel, d.bevel),
            (&mut self.bevel_width, d.bevel_width),
            (&mut self.specular, d.specular),
            (&mut self.shininess, d.shininess),
            (&mut self.gloss, d.gloss),
            (&mut self.gloss_height, d.gloss_height),
            (&mut self.light_angle, d.light_angle),
            (&mut self.shadow, d.shadow),
        ] {
            if !v.is_finite() {
                *v = dv;
            }
        }
        self.light_angle = self.light_angle.rem_euclid(360.0);
        self.glass_body = self.glass_body.clamp(0.0, 1.0);
        self.color_opacity = self.color_opacity.clamp(0.0, 1.0);
        self.saturation = self.saturation.clamp(0.0, 3.0);
        self.bevel = self.bevel.clamp(0.0, 3.0);
        self.bevel_width = self.bevel_width.clamp(1.0, 40.0);
        self.specular = self.specular.clamp(0.0, 3.0);
        self.shininess = self.shininess.clamp(1.0, 400.0);
        self.gloss = self.gloss.clamp(0.0, 1.0);
        self.gloss_height = self.gloss_height.clamp(0.05, 1.0);
        self.shadow = self.shadow.clamp(0.0, 1.0);
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// User-selected balance between visual quality and resource use.
    pub performance_profile: PerformanceProfile,
    /// Whether the first-run welcome page has been dismissed.
    pub onboarding_complete: bool,
    /// Tamaño base de los íconos, en DIP.
    pub icon_size: f32,
    /// Factor máximo de magnificación (1.0 = sin zoom).
    pub max_zoom: f32,
    /// Radio de influencia de la magnificación, en íconos.
    pub zoom_range: f32,
    pub edge: Edge,
    /// start | center | end
    pub align: Align,
    /// Desplazamiento a lo largo del borde (DIP).
    pub offset: f32,
    /// primary | follow
    pub monitor: MonitorMode,
    pub autohide: AutoHide,
    /// El vidrio toma apenas el color del fondo de pantalla.
    pub adaptive_tint: bool,
    /// system | light | dark
    pub theme: ThemeMode,
    /// Con el ahorro de batería de Windows activo: menos efectos.
    pub power_saver: bool,
    /// Carpeta con íconos propios: <exe>.png, <AUMID>.png o <nombre>.png (vacío = ninguno).
    pub icon_pack: String,

    /// Oculta la barra de tareas de Windows mientras el dock corre.
    pub hide_taskbar: bool,
    /// Click sobre la app en primer plano la minimiza.
    pub minimize_on_click: bool,
    /// Muestra miniaturas en vivo al dejar el mouse sobre una app abierta.
    pub previews: bool,
    pub start_with_windows: bool,
    /// Botón con el logo de Windows al principio del dock.
    pub start_button: bool,
    /// Ícono del botón Inicio: "glassdock" (propio) | "windows". Una imagen propia va en
    /// `[icons.overrides]` con la clave "glassdock:start".
    pub start_logo: String,
    /// El botón Inicio abre el menú de vidrio propio (false: el de Windows).
    pub start_menu_glass: bool,
    /// Apps ancladas en el menú Inicio propio (rutas shell:AppsFolder\...).
    pub start_pins: Vec<String>,
    /// Indicador de app abierta: dot | bar | glow | none
    pub indicator: Indicator,
    /// Rebote al abrir apps.
    pub bounce: bool,
    /// Animaciones (se desactivan también si Windows pide reducir movimiento).
    pub animations: bool,
    /// Click del medio: new_window | close | minimize
    pub middle_click: MiddleClick,
    /// Rueda del mouse sobre un ícono: recorre sus ventanas.
    pub scroll_cycles: bool,
    /// Atajos Ctrl+Alt+1..9 (abrir app n), Ctrl+Alt+D (navegar el dock con el teclado), Ctrl+Alt+S (configuración), Ctrl+Alt+A (todas las apps).
    pub hotkeys: bool,
    /// Mostrar apps abiertas que no están ancladas.
    pub show_running: bool,
    /// Sólo ventanas del escritorio virtual actual.
    pub current_desktop_only: bool,
    /// Ejecutables a ignorar (p. ej. "steamwebhelper.exe").
    pub exclude: Vec<String>,
    /// El brillo de cada ícono sigue al cursor.
    pub dynamic_light: bool,
    /// Reflejo de los íconos en el borde del dock.
    pub reflection: bool,
    /// Docklets a la derecha: clock | volume | battery | desktop | trash | media | launchpad
    pub docklets: Vec<String>,
    /// Intensidad del desenfoque del vidrio (px).
    pub glass_blur: f32,
    /// Saturación del fondo a través del vidrio.
    pub glass_saturation: f32,
    /// Opacidad del tinte del vidrio (0..1).
    pub glass_tint: f32,
    /// Intensidad del borde brillante del vidrio (0 = sin borde visible).
    pub glass_rim: f32,
    /// Rutas ancladas: .exe, .lnk, carpetas o `shell:AppsFolder\<AUMID>`.
    pub pinned: Vec<String>,
    /// Efecto de vidrio de los íconos (tabla [icons]).
    pub icons: IconGlass,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            performance_profile: PerformanceProfile::Balanced,
            onboarding_complete: false,
            icon_size: 50.0,
            max_zoom: 1.8,
            zoom_range: 3.0,
            edge: Edge::Bottom,
            align: Align::Center,
            offset: 0.0,
            monitor: MonitorMode::Primary,
            autohide: AutoHide::Always,
            adaptive_tint: true,
            theme: ThemeMode::System,
            power_saver: true,
            icon_pack: String::new(),
            hide_taskbar: false,
            minimize_on_click: true,
            previews: true,
            start_with_windows: false,
            start_button: true,
            start_logo: "glassdock".into(),
            start_menu_glass: true,
            start_pins: Vec::new(),
            indicator: Indicator::Dot,
            bounce: true,
            animations: true,
            middle_click: MiddleClick::NewWindow,
            scroll_cycles: true,
            hotkeys: true,
            show_running: true,
            current_desktop_only: true,
            exclude: Vec::new(),
            dynamic_light: true,
            reflection: false,
            docklets: vec!["clock".into(), "volume".into(), "desktop".into()],
            glass_blur: 26.0,
            glass_saturation: 1.8,
            glass_tint: 0.10,
            glass_rim: 0.35,
            pinned: default_pinned(),
            icons: IconGlass::default(),
        }
    }
}

fn default_pinned() -> Vec<String> {
    let mut v = vec![r"C:\Windows\explorer.exe".to_string()];
    let candidates = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    ];
    for c in candidates {
        if std::path::Path::new(c).exists() {
            v.push(c.to_string());
        }
    }
    v.push(r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into());
    v.push(r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into());
    v.push(r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel".into());
    v
}

pub fn dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("GlassDock")
}

pub fn path() -> PathBuf {
    dir().join("config.toml")
}

impl Config {
    /// Apply one of the built-in performance profiles while preserving app pins and theme.
    pub fn apply_performance_profile(&mut self, profile: PerformanceProfile) {
        self.performance_profile = profile;
        match profile {
            PerformanceProfile::Quality => {
                self.glass_blur = 38.0;
                self.glass_saturation = 1.9;
                self.max_zoom = 2.0;
                self.animations = true;
                self.bounce = true;
                self.previews = true;
                self.dynamic_light = true;
                self.reflection = true;
                self.icons.style = IconStyle::Glass;
            }
            PerformanceProfile::Balanced => {
                self.glass_blur = 26.0;
                self.glass_saturation = 1.8;
                self.max_zoom = 1.8;
                self.animations = true;
                self.bounce = true;
                self.previews = true;
                self.dynamic_light = true;
                self.reflection = false;
                self.icons.style = IconStyle::Glass;
            }
            PerformanceProfile::Efficient => {
                self.glass_blur = 10.0;
                self.glass_saturation = 1.0;
                self.max_zoom = 1.4;
                self.animations = false;
                self.bounce = false;
                self.previews = false;
                self.dynamic_light = false;
                self.reflection = false;
                self.icons.style = IconStyle::Native;
            }
            PerformanceProfile::Custom => {}
        }
    }

    pub fn load() -> Config {
        match std::fs::read_to_string(path()) {
            Ok(s) => {
                let has_onboarding_field = s.lines().any(|line| line.trim_start().starts_with("onboarding_complete ="));
                let c = match toml::from_str::<Config>(&s) {
                    Ok(mut c) => {
                        // Existing installations should not be interrupted by the new welcome page.
                        if !has_onboarding_field {
                            c.onboarding_complete = true;
                            c.performance_profile = PerformanceProfile::Custom;
                        }
                        c.sanitized()
                    }
                    Err(e) => {
                        // No pisar el archivo del usuario: usar valores por defecto sólo en memoria.
                        crate::log(&format!("config.toml inválido, uso valores por defecto: {e}"));
                        Config { onboarding_complete: true, ..Config::default() }
                    }
                };
                // Completar el archivo con opciones nuevas para que se vean todas.
                if c.to_toml() != s
                    && toml::from_str::<Config>(&s).is_ok()
                    && let Err(e) = c.save()
                {
                    crate::log(&format!("no se pudo migrar config.toml: {e}"));
                }
                c
            }
            Err(_) => {
                let c = Config::default();
                if let Err(e) = c.save() {
                    crate::log(&format!("no se pudo crear config.toml: {e}"));
                }
                c
            }
        }
    }

    fn sanitized(mut self) -> Self {
        // NaN/inf del TOML: volver al valor por defecto antes de clampar.
        let d = Config::default();
        for (v, dv) in [
            (&mut self.icon_size, d.icon_size),
            (&mut self.max_zoom, d.max_zoom),
            (&mut self.zoom_range, d.zoom_range),
            (&mut self.glass_blur, d.glass_blur),
            (&mut self.glass_saturation, d.glass_saturation),
            (&mut self.glass_tint, d.glass_tint),
            (&mut self.glass_rim, d.glass_rim),
            (&mut self.offset, d.offset),
        ] {
            if !v.is_finite() {
                *v = dv;
            }
        }
        self.icon_size = self.icon_size.clamp(24.0, 128.0);
        self.max_zoom = self.max_zoom.clamp(1.0, 3.0);
        self.zoom_range = self.zoom_range.clamp(1.0, 8.0);
        self.glass_blur = self.glass_blur.clamp(0.0, 80.0);
        self.glass_saturation = self.glass_saturation.clamp(0.0, 2.0);
        self.glass_tint = self.glass_tint.clamp(0.0, 1.0);
        self.glass_rim = self.glass_rim.clamp(0.0, 1.0);
        self.offset = self.offset.clamp(-2000.0, 2000.0);
        self.icons = self.icons.sanitized();
        self
    }

    pub fn to_toml(&self) -> String {
        let mut s = String::from(
            "# GlassDock — se recarga en caliente al guardar.\n\
             # edge: bottom | top | left | right   align: start | center | end   monitor: primary | follow\n\
             # autohide: off | always | smart\n\
             # [icons] style: glass | native — el resto son perillas del efecto de vidrio\n\n",
        );
        s.push_str(&toml::to_string_pretty(self).unwrap_or_default());
        s
    }

    pub fn save(&self) -> std::io::Result<()> {
        use std::io::Write;

        let folder = dir();
        std::fs::create_dir_all(&folder)?;
        let target = path();
        let temporary = folder.join(format!("config.toml.tmp-{}", std::process::id()));
        let result = (|| {
            let mut file = std::fs::OpenOptions::new().create(true).truncate(true).write(true).open(&temporary)?;
            file.write_all(self.to_toml().as_bytes())?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temporary, &target)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        result
    }
}
