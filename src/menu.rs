//! Menú contextual de vidrio (reemplaza TrackPopupMenu): mismo material que el
//! dock, tildes, separadores, encabezados y navegación con teclado. Es modal:
//! `show` corre su propio bucle de mensajes y devuelve el comando elegido.

use crate::gfx::glass::{Glass, GlassStyle};
use crate::gfx::*;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{Result, w};
use windows_numerics::Vector3;

#[derive(Clone)]
pub enum Entry {
    Item { id: u32, label: String, checked: bool, enabled: bool },
    Header(String),
    Separator,
}

impl Entry {
    pub fn item(id: u32, label: impl Into<String>) -> Entry {
        Entry::Item { id, label: label.into(), checked: false, enabled: true }
    }
    pub fn check(id: u32, label: impl Into<String>, checked: bool) -> Entry {
        Entry::Item { id, label: label.into(), checked, enabled: true }
    }
}

struct Row {
    y0: f32,
    y1: f32,
    id: u32,
    enabled: bool,
}

static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "system" fn menu_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Mensajes enviados (no encolados): los ve el wndproc, no el bucle modal.
    if msg == WM_CAPTURECHANGED || (msg == WM_ACTIVATE && (wp.0 & 0xffff) == 0) {
        CANCEL.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn ensure_class() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(menu_proc),
            hInstance: GetModuleHandleW(None).unwrap().into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("GlassDockMenu"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

/// Muestra el menú en `pt` (pantalla). Devuelve el id elegido o 0 si se canceló.
pub fn show(gfx: &Gfx, entries: &[Entry], pt: POINT, dark: bool, accent: windows::UI::Color, rim: f32) -> u32 {
    ensure_class();
    match run(gfx, entries, pt, dark, accent, rim) {
        Ok(id) => id,
        Err(e) => {
            crate::log(&format!("menu: {e}"));
            0
        }
    }
}

fn run(gfx: &Gfx, entries: &[Entry], pt: POINT, dark: bool, accent: windows::UI::Color, rim: f32) -> Result<u32> {
    let mon = unsafe {
        let m = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut mi);
        mi
    };
    let s = crate::system::primary_monitor().scale;
    let fg = if dark { rgba(1.0, 1.0, 1.0, 0.94) } else { rgba(0.05, 0.05, 0.08, 0.92) };
    let fg2 = if dark { rgba(1.0, 1.0, 1.0, 0.45) } else { rgba(0.05, 0.05, 0.08, 0.45) };

    // Medir textos
    let mut texts = Vec::new();
    let mut max_w: f32 = 160.0 * s;
    for e in entries {
        let t = match e {
            Entry::Item { label, enabled, .. } => Some(gfx.text_surface(label, 13.0 * s, DWRITE_FONT_WEIGHT_NORMAL, if *enabled { fg } else { fg2 }, 520.0 * s)?),
            Entry::Header(label) => Some(gfx.text_surface(label, 11.0 * s, DWRITE_FONT_WEIGHT_SEMI_BOLD, fg2, 520.0 * s)?),
            Entry::Separator => None,
        };
        if let Some((_, tw, _)) = &t {
            max_w = max_w.max(*tw);
        }
        texts.push(t);
    }
    let margin = (16.0 * s).round();
    let pad = (6.0 * s).round();
    let check_w = (28.0 * s).round();
    let row_h = (32.0 * s).round();
    let head_h = (26.0 * s).round();
    let sep_h = (9.0 * s).round();
    let inner_w = check_w + max_w + 22.0 * s;
    let mut rows = Vec::new();
    let mut y = margin + pad;
    for e in entries {
        let h = match e {
            Entry::Item { .. } => row_h,
            Entry::Header(_) => head_h,
            Entry::Separator => sep_h,
        };
        if let Entry::Item { id, enabled, .. } = e {
            rows.push(Row { y0: y, y1: y + h, id: *id, enabled: *enabled });
        }
        y += h;
    }
    let (gw, gh) = (inner_w + pad * 2.0, y - margin + pad);
    let (ww, wh) = ((gw + 2.0 * margin) as i32, (gh + 2.0 * margin) as i32);
    // Arriba del cursor si entra (dock abajo), si no abajo; siempre dentro del monitor.
    let work = mon.rcWork;
    let full = mon.rcMonitor;
    let mut x = pt.x - margin as i32;
    let mut top = pt.y - wh + margin as i32;
    if top < full.top {
        top = pt.y - margin as i32;
    }
    x = x.clamp(full.left - margin as i32, full.right - ww + margin as i32);
    top = top.clamp(full.top - margin as i32, full.bottom.max(work.bottom) - wh + margin as i32);

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("GlassDockMenu"),
            w!("GlassDock menu"),
            WS_POPUP,
            x,
            top,
            ww,
            wh,
            Some(crate::dock_hwnd()),
            None,
            Some(GetModuleHandleW(None).unwrap().into()),
            None,
        )?
    };
    unsafe {
        let on: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(17), &on as *const _ as _, 4);
    }
    let target = gfx.target(hwnd)?;
    let root = gfx.container()?;
    target.SetRoot(&root)?;
    let style = GlassStyle { blur: 34.0, saturation: 1.7, tint: if dark { 0.28 } else { 0.22 }, dark, shadow: true, vertical: false, rim, tree: false, tint_rgb: None };
    let glass = Glass::new(gfx, 12.0 * s, s, style)?;
    glass.set_bounds(margin, margin, gw, gh);
    glass.set_light(0.25, 0.0);
    root.Children()?.InsertAtTop(&glass.root)?;

    // Resaltado de fila
    let hl = gfx.sprite()?;
    let hc = if dark { color(34, 255, 255, 255) } else { color(20, 0, 0, 0) };
    hl.SetBrush(&gfx.color_brush(hc)?)?;
    let hr = 7.0 * s;
    let hl_clip = gfx.comp.CreateRectangleClip()?;
    for set in [RectangleClip::SetTopLeftRadius, RectangleClip::SetTopRightRadius, RectangleClip::SetBottomLeftRadius, RectangleClip::SetBottomRightRadius] {
        set(&hl_clip, v2(hr, hr))?;
    }
    hl.SetClip(&hl_clip)?;
    hl.SetOpacity(0.0)?;
    root.Children()?.InsertAtTop(&hl)?;

    let mut y = margin + pad;
    for (e, t) in entries.iter().zip(&texts) {
        match e {
            Entry::Item { checked, .. } => {
                let (surf, tw, th) = t.as_ref().unwrap();
                let sp = gfx.sprite()?;
                sp.SetBrush(&gfx.surface_brush(surf)?)?;
                sp.SetSize(v2(*tw, *th))?;
                sp.SetOffset(Vector3 { X: (margin + pad + check_w).round(), Y: (y + (row_h - th) / 2.0).round(), Z: 0.0 })?;
                root.Children()?.InsertAtTop(&sp)?;
                if *checked {
                    let (cs, cw, chh) = gfx.text_surface("\u{2713}", 13.0 * s, DWRITE_FONT_WEIGHT_SEMI_BOLD, rgba(accent.R as f32 / 255.0, accent.G as f32 / 255.0, accent.B as f32 / 255.0, 1.0), 40.0 * s)?;
                    let c = gfx.sprite()?;
                    c.SetBrush(&gfx.surface_brush(&cs)?)?;
                    c.SetSize(v2(cw, chh))?;
                    c.SetOffset(Vector3 { X: (margin + pad + (check_w - cw) / 2.0).round(), Y: (y + (row_h - chh) / 2.0).round(), Z: 0.0 })?;
                    root.Children()?.InsertAtTop(&c)?;
                }
                y += row_h;
            }
            Entry::Header(_) => {
                let (surf, tw, th) = t.as_ref().unwrap();
                let sp = gfx.sprite()?;
                sp.SetBrush(&gfx.surface_brush(surf)?)?;
                sp.SetSize(v2(*tw, *th))?;
                sp.SetOffset(Vector3 { X: (margin + pad + 10.0 * s).round(), Y: (y + head_h - th - 3.0 * s).round(), Z: 0.0 })?;
                root.Children()?.InsertAtTop(&sp)?;
                y += head_h;
            }
            Entry::Separator => {
                let line = gfx.sprite()?;
                line.SetBrush(&gfx.color_brush(if dark { color(30, 255, 255, 255) } else { color(24, 0, 0, 0) })?)?;
                line.SetSize(v2(gw - 2.0 * pad - 16.0 * s, s.max(1.0)))?;
                line.SetOffset(Vector3 { X: margin + pad + 8.0 * s, Y: (y + sep_h / 2.0).round(), Z: 0.0 })?;
                root.Children()?.InsertAtTop(&line)?;
                y += sep_h;
            }
        }
    }

    // Aparición suave
    root.SetOpacity(0.0)?;
    let fade = gfx.comp.CreateScalarKeyFrameAnimation()?;
    fade.InsertKeyFrame(1.0, 1.0)?;
    fade.SetDuration(windows::Foundation::TimeSpan { Duration: 1_200_000 })?;
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        crate::zorder::bring_to_front(hwnd);
        SetCapture(hwnd);
    }
    if std::env::var_os("GLASSDOCK_DEBUG").is_some() {
        // Filas en coordenadas de pantalla, para los E2E (click por etiqueta).
        let labels = entries.iter().filter_map(|e| if let Entry::Item { label, .. } = e { Some(label.as_str()) } else { None });
        let j: Vec<String> = rows
            .iter()
            .zip(labels)
            .map(|(r, l)| format!("{{\"label\":{:?},\"id\":{},\"enabled\":{},\"x\":{},\"y\":{}}}", l, r.id, r.enabled, x + ww / 2, top + ((r.y0 + r.y1) / 2.0) as i32))
            .collect();
        let _ = std::fs::write(crate::config::dir().join("menu.json"), format!("[{}]", j.join(",")));
    }
    CANCEL.store(false, std::sync::atomic::Ordering::Relaxed);
    root.StartAnimation(&windows_core::HSTRING::from("Opacity"), &fade)?;

    let enabled_rows: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].enabled).collect();
    let mut hover: Option<usize> = None;
    let set_hover = |h: Option<usize>, hover: &mut Option<usize>| {
        if *hover == h {
            return;
        }
        *hover = h;
        match h.and_then(|i| rows.get(i)) {
            Some(r) => {
                let _ = hl.SetOffset(Vector3 { X: margin + pad, Y: r.y0, Z: 0.0 });
                let _ = hl.SetSize(v2(gw - 2.0 * pad, r.y1 - r.y0));
                let _ = hl_clip.SetRight(gw - 2.0 * pad);
                let _ = hl_clip.SetBottom(r.y1 - r.y0);
                let _ = hl.SetOpacity(1.0);
            }
            None => {
                let _ = hl.SetOpacity(0.0);
            }
        }
    };
    let row_at = |x: f32, y: f32| -> Option<usize> {
        if x < margin || x > margin + gw {
            return None;
        }
        rows.iter().position(|r| y >= r.y0 && y < r.y1 && r.enabled)
    };

    let mut result = 0u32;
    let mut msg = MSG::default();
    let mut pressed_inside = false;
    'outer: loop {
        if CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        unsafe {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
        }
        let x = (msg.lParam.0 & 0xffff) as i16 as f32;
        let y = ((msg.lParam.0 >> 16) & 0xffff) as i16 as f32;
        match msg.message {
            WM_MOUSEMOVE if msg.hwnd == hwnd => set_hover(row_at(x, y), &mut hover),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if msg.hwnd == hwnd => {
                let inside = x >= 0.0 && y >= 0.0 && x < ww as f32 && y < wh as f32;
                if !inside {
                    break 'outer;
                }
                pressed_inside = true;
            }
            WM_LBUTTONUP | WM_RBUTTONUP if msg.hwnd == hwnd => {
                if let Some(i) = row_at(x, y) {
                    result = rows[i].id;
                    break 'outer;
                }
                if !pressed_inside && !(x >= 0.0 && y >= 0.0 && x < ww as f32 && y < wh as f32) {
                    // soltar afuera tras abrir con clic derecho sostenido: ignorar
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = msg.wParam.0 as u16;
                const VK_ESCAPE: u16 = 0x1B;
                const VK_RETURN: u16 = 0x0D;
                const VK_UP: u16 = 0x26;
                const VK_DOWN: u16 = 0x28;
                match vk {
                    VK_ESCAPE => break 'outer,
                    VK_RETURN => {
                        if let Some(i) = hover {
                            result = rows[i].id;
                        }
                        break 'outer;
                    }
                    VK_UP | VK_DOWN if !enabled_rows.is_empty() => {
                        let cur = hover.and_then(|h| enabled_rows.iter().position(|&r| r == h));
                        let next = match (cur, vk) {
                            (None, VK_DOWN) => 0,
                            (None, _) => enabled_rows.len() - 1,
                            (Some(c), VK_DOWN) => (c + 1) % enabled_rows.len(),
                            (Some(c), _) => (c + enabled_rows.len() - 1) % enabled_rows.len(),
                        };
                        set_hover(Some(enabled_rows[next]), &mut hover);
                    }
                    _ => {}
                }
            }
            _ => unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
    }
    unsafe {
        CANCEL.store(false, std::sync::atomic::Ordering::Relaxed);
        let _ = ReleaseCapture();
        CANCEL.store(false, std::sync::atomic::Ordering::Relaxed);
        let _ = DestroyWindow(hwnd);
    }
    drop(glass);
    Ok(result)
}
