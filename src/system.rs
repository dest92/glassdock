//! Integración con el sistema: taskbar, AppBar, tema, inicio automático, monitor.

use crate::config::{self, Edge};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{HSTRING, PCSTR, PCWSTR, w};

pub const WM_APP_APPBAR: u32 = WM_APP + 3;

pub struct Monitor {
    pub rect: RECT,
    pub work: RECT,
    pub scale: f32,
}

pub fn primary_monitor() -> Monitor {
    monitor_info(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) })
}

/// Monitor que contiene un punto de pantalla.
pub fn monitor_at(pt: POINT) -> (HMONITOR, Monitor) {
    let h = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    (h, monitor_info(h))
}

pub fn monitor_info(hmon: HMONITOR) -> Monitor {
    unsafe {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(hmon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        Monitor { rect: mi.rcMonitor, work: mi.rcWork, scale: dx as f32 / 96.0 }
    }
}

/// 0 = seguir a Windows, 1 = claro, 2 = oscuro.
pub static THEME_OVERRIDE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// ¿El ahorro de batería de Windows está activo?
pub fn battery_saver_on() -> bool {
    let mut st = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut st).is_ok() && st.SystemStatusFlag == 1 }
}

/// Memoria privada del proceso (MB).
pub fn private_mb() -> f32 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    let mut pmc = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
    unsafe {
        let _ = GetProcessMemoryInfo(windows::Win32::System::Threading::GetCurrentProcess(), &mut pmc as *mut _ as _, pmc.cb);
    }
    pmc.PrivateUsage as f32 / (1024.0 * 1024.0)
}

pub fn system_dark() -> bool {
    match THEME_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed) {
        1 => return false,
        2 => return true,
        _ => {}
    }
    let mut v = 1u32;
    let mut sz = 4u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut sz),
        );
    }
    v == 0
}

/// Color de acento de Windows (RGB), si está disponible.
pub fn accent_color() -> Option<(u8, u8, u8)> {
    let mut v = 0u32;
    let mut sz = 4u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut sz))
            .ok()
            .ok()?;
    }
    // ABGR
    Some(((v & 0xff) as u8, ((v >> 8) & 0xff) as u8, ((v >> 16) & 0xff) as u8))
}

/// Ruta del fondo de escritorio actual.
pub fn wallpaper_path() -> Option<String> {
    let mut buf = [0u16; 520];
    unsafe {
        SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr() as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).ok()?;
    }
    let s = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
    if s.is_empty() { None } else { Some(s) }
}

/// Color promedio (RGB 0..1) de la franja del fondo de pantalla donde va el dock.
pub fn wallpaper_tint(edge: Edge) -> Option<[f32; 3]> {
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_RESIZETOFIT};
    let path = wallpaper_path()?;
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&windows_core::HSTRING::from(path), None).ok()?;
        let hbm = f.GetImage(SIZE { cx: 160, cy: 90 }, SIIGBF_RESIZETOFIT).ok()?;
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
        let (x0, x1, y0, y1) = match edge {
            Edge::Bottom => (w / 4, 3 * w / 4, h * 4 / 5, h),
            Edge::Top => (w / 4, 3 * w / 4, 0, h / 5),
            Edge::Left => (0, w / 6, h / 4, 3 * h / 4),
            Edge::Right => (5 * w / 6, w, h / 4, 3 * h / 4),
        };
        let (mut r, mut g, mut b, mut n) = (0f32, 0f32, 0f32, 0f32);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * w + x) * 4) as usize;
                b += px[i] as f32;
                g += px[i + 1] as f32;
                r += px[i + 2] as f32;
                n += 1.0;
            }
        }
        if n == 0.0 {
            return None;
        }
        Some([r / n / 255.0, g / n / 255.0, b / n / 255.0])
    }
}

/// Menús contextuales oscuros (API no documentada de uxtheme, estable desde 1903).
pub fn enable_dark_menus(dark: bool) {
    unsafe {
        let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        if let Some(f) = GetProcAddress(ux, PCSTR(135 as *const u8)) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set_mode(if dark { 2 } else { 3 }); // ForceDark / ForceLight
        }
        if let Some(f) = GetProcAddress(ux, PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let exe = std::env::current_exe().unwrap_or_default();
            let v: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain([0]).collect();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("GlassDock"), REG_SZ.0, Some(v.as_ptr() as _), (v.len() * 2) as u32);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("GlassDock"));
        }
    }
}

// ---------------------------------------------------------------- taskbar

fn taskbars() -> Vec<HWND> {
    let mut v = Vec::new();
    unsafe {
        if let Ok(h) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            v.push(h);
        }
        let mut after = None;
        while let Ok(h) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null()) {
            if h.is_invalid() {
                break;
            }
            v.push(h);
            after = Some(h);
        }
    }
    v
}

fn state_file() -> std::path::PathBuf {
    config::dir().join("taskbar.state")
}

fn appbar_data(hwnd: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() }
}

pub fn hide_taskbar() {
    let bars = taskbars();
    let Some(&main) = bars.first() else { return };
    unsafe {
        let mut abd = appbar_data(main);
        let prev = SHAppBarMessage(ABM_GETSTATE, &mut abd) as u32;
        // Guardar el estado original una sola vez (sobrevive a un crash).
        if !state_file().exists() {
            let _ = std::fs::create_dir_all(config::dir());
            let _ = std::fs::write(state_file(), prev.to_string());
        }
        abd.lParam = LPARAM(ABS_AUTOHIDE as isize);
        SHAppBarMessage(ABM_SETSTATE, &mut abd);
        for b in bars {
            let _ = ShowWindow(b, SW_HIDE);
        }
    }
}

/// Restaura la taskbar si la ocultamos nosotros (también tras un crash).
pub fn restore_taskbar() {
    let Ok(s) = std::fs::read_to_string(state_file()) else { return };
    let prev: u32 = s.trim().parse().unwrap_or(0);
    let bars = taskbars();
    unsafe {
        if let Some(&main) = bars.first() {
            let mut abd = appbar_data(main);
            abd.lParam = LPARAM(prev as isize);
            SHAppBarMessage(ABM_SETSTATE, &mut abd);
        }
        for b in bars {
            let _ = ShowWindow(b, SW_SHOWNA);
        }
    }
    let _ = std::fs::remove_file(state_file());
}

/// Borde (en px) donde termina la taskbar visible en ese lado del monitor.
pub fn taskbar_intrusion(mon: &RECT, edge: Edge) -> i32 {
    unsafe {
        let Some(&main) = taskbars().first() else { return 0 };
        // Oculta por GlassDock: no ocupa lugar. (Si es auto-oculta de Windows sí cuenta:
        // aparece junto con el dock al tocar el borde y lo taparía.)
        if !IsWindowVisible(main).as_bool() {
            return 0;
        }
        let mut abd = appbar_data(main);
        if SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) == 0 {
            return 0;
        }
        let r = abd.rc;
        let same_monitor = r.left < mon.right && r.right > mon.left && r.top < mon.bottom && r.bottom > mon.top;
        if !same_monitor {
            return 0;
        }
        match (edge, abd.uEdge) {
            (Edge::Bottom, ABE_BOTTOM) => mon.bottom - r.top,
            (Edge::Top, ABE_TOP) => r.bottom - mon.top,
            (Edge::Left, ABE_LEFT) => r.right - mon.left,
            (Edge::Right, ABE_RIGHT) => mon.right - r.left,
            _ => 0,
        }
    }
}

// ---------------------------------------------------------------- appbar

fn abe(edge: Edge) -> u32 {
    match edge {
        Edge::Bottom => ABE_BOTTOM,
        Edge::Top => ABE_TOP,
        Edge::Left => ABE_LEFT,
        Edge::Right => ABE_RIGHT,
    }
}

pub fn appbar_register(hwnd: HWND) {
    let mut abd = appbar_data(hwnd);
    abd.uCallbackMessage = WM_APP_APPBAR;
    unsafe { SHAppBarMessage(ABM_NEW, &mut abd) };
}

pub fn appbar_remove(hwnd: HWND) {
    let mut abd = appbar_data(hwnd);
    unsafe { SHAppBarMessage(ABM_REMOVE, &mut abd) };
}

/// Reserva `thick` px en el borde; devuelve el rect otorgado por el sistema.
pub fn appbar_set(hwnd: HWND, mon: &RECT, edge: Edge, thick: i32) -> RECT {
    let mut abd = appbar_data(hwnd);
    abd.uEdge = abe(edge);
    abd.rc = *mon;
    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        match edge {
            Edge::Bottom => abd.rc.top = abd.rc.bottom - thick,
            Edge::Top => abd.rc.bottom = abd.rc.top + thick,
            Edge::Left => abd.rc.right = abd.rc.left + thick,
            Edge::Right => abd.rc.left = abd.rc.right - thick,
        }
        SHAppBarMessage(ABM_SETPOS, &mut abd);
    }
    abd.rc
}

/// ¿La papelera tiene elementos?
pub fn recycle_bin_full() -> bool {
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info).is_ok() && info.i64NumItems > 0 }
}

/// Manda archivos a la papelera (se puede deshacer desde el Explorador).
pub fn delete_to_recycle_bin(paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    let mut buf: Vec<u16> = Vec::new();
    for p in paths {
        buf.extend(p.encode_utf16());
        buf.push(0);
    }
    buf.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(buf.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION).0 as u16,
        ..Default::default()
    };
    unsafe {
        let _ = SHFileOperationW(&mut op);
    }
}

/// Vacía la papelera (con la confirmación estándar de Windows).
pub fn empty_recycle_bin() {
    unsafe {
        let _ = SHEmptyRecycleBinW(None, PCWSTR::null(), 0);
    }
}

pub fn edit_config() {
    let p = HSTRING::from(config::path().as_os_str());
    crate::shell::launch("notepad.exe", Some(&format!("\"{}\"", p)));
}

/// Nombre para mostrar del usuario (o el de inicio de sesión si no hay).
pub fn user_name() -> String {
    use windows::Win32::System::WindowsProgramming::GetUserNameW;
    let mut buf = [0u16; 256];
    let mut n = buf.len() as u32;
    unsafe {
        if GetUserNameW(Some(windows_core::PWSTR(buf.as_mut_ptr())), &mut n).is_ok() && n > 1 {
            return String::from_utf16_lossy(&buf[..n as usize - 1]);
        }
    }
    std::env::var("USERNAME").unwrap_or_else(|_| "Usuario".into())
}

pub fn lock_workstation() {
    unsafe {
        let _ = windows::Win32::System::Shutdown::LockWorkStation();
    }
}

pub fn suspend() {
    unsafe {
        let _ = windows::Win32::System::Power::SetSuspendState(false, false, false);
    }
}
