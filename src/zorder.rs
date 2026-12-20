//! Esquema único de z-order y foco para todas las ventanas propias.
//!
//! - El dock es la única ventana topmost "raíz". Preview, menús, pilas y Launchpad
//!   son *owned* por el dock: Windows las mantiene siempre encima de su dueño, así
//!   que al re-subir el dock suben con él y nunca quedan tapadas por él.
//! - La taskbar de Win11 también es topmost y se re-sube sola al mostrarse o al
//!   cambiar el foco; `assert_above_taskbar` la vuelve a poner debajo cuando se solapan.
//! - Las ventanas activables (menú, pila, Launchpad, Configuración) pasan por
//!   `bring_to_front`, que esquiva el bloqueo de foreground de Windows.

use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{PCWSTR, w};

static TRAY: AtomicIsize = AtomicIsize::new(0);

/// HWND de la taskbar principal (cacheado; se refresca si murió).
pub fn tray() -> HWND {
    let h = HWND(TRAY.load(Ordering::Relaxed) as *mut _);
    if !h.is_invalid() && unsafe { IsWindow(Some(h)).as_bool() } {
        return h;
    }
    let h = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default() };
    TRAY.store(h.0 as isize, Ordering::Relaxed);
    h
}

pub fn is_taskbar(h: HWND) -> bool {
    if h.is_invalid() {
        return false;
    }
    if h == tray() {
        return true;
    }
    let mut buf = [0u16; 32];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n]) == "Shell_SecondaryTrayWnd"
}

/// Sube `hwnd` al tope de la banda topmost sin activarla.
pub fn raise_topmost(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// ¿`a` está por encima de `b` en el z-order?
pub fn is_above(a: HWND, b: HWND) -> bool {
    unsafe {
        let mut h = GetWindow(b, GW_HWNDPREV).unwrap_or_default();
        let mut guard = 0;
        while !h.is_invalid() && guard < 4096 {
            if h == a {
                return true;
            }
            h = GetWindow(h, GW_HWNDPREV).unwrap_or_default();
            guard += 1;
        }
    }
    false
}

fn overlaps(a: HWND, b: HWND) -> bool {
    let (mut ra, mut rb) = (RECT::default(), RECT::default());
    unsafe {
        if GetWindowRect(a, &mut ra).is_err() || GetWindowRect(b, &mut rb).is_err() {
            return false;
        }
        IsWindowVisible(b).as_bool() && ra.left < rb.right && rb.left < ra.right && ra.top < rb.bottom && rb.top < ra.bottom
    }
}

/// Si alguna taskbar visible se solapa con el dock y quedó encima, re-subir el dock.
/// Devuelve true si tuvo que corregir.
pub fn assert_above_taskbar(dock: HWND) -> bool {
    let mut fixed = false;
    let mut check = |t: HWND| {
        if !fixed && !t.is_invalid() && overlaps(dock, t) && is_above(t, dock) {
            raise_topmost(dock);
            fixed = true;
        }
    };
    check(tray());
    unsafe {
        let mut h = FindWindowExW(None, None, w!("Shell_SecondaryTrayWnd"), PCWSTR::null()).unwrap_or_default();
        while !h.is_invalid() {
            check(h);
            h = FindWindowExW(None, Some(h), w!("Shell_SecondaryTrayWnd"), PCWSTR::null()).unwrap_or_default();
        }
    }
    fixed
}

/// Hace que `owner` sea dueño de `hwnd` (para popups ya creados).
pub fn set_owner(hwnd: HWND, owner: HWND) {
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize);
    }
}

/// Trae `hwnd` al frente y le da el foco aunque otro proceso tenga el foreground.
/// Si no es topmost, hace el truco TOPMOST→NOTOPMOST para que no quede detrás.
pub fn bring_to_front(hwnd: HWND) -> bool {
    unsafe {
        let topmost = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        if !topmost {
            let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        }
        if GetForegroundWindow() == hwnd {
            return true;
        }
        let fg = GetForegroundWindow();
        let fg_thread = if fg.is_invalid() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
        if GetForegroundWindow() != hwnd {
            // Último recurso: un toque de ALT desbloquea SetForegroundWindow.
            keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_EXTENDEDKEY, 0);
            keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP, 0);
            let _ = SetForegroundWindow(hwnd);
        }
        let _ = SetFocus(Some(hwnd));
        GetForegroundWindow() == hwnd
    }
}
