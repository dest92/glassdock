//! Pila (stack) de una carpeta: panel de vidrio sobre el dock con los archivos más
//! recientes en grilla. Modal como el menú: devuelve la ruta elegida.

use crate::gfx::glass::{Glass, GlassStyle};
use crate::gfx::*;
use crate::icons::{ICON_PX, IconLoader, WM_APP_ICON};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{Result, w};
use windows_numerics::Vector3;

static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "system" fn stack_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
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
            lpfnWndProc: Some(stack_proc),
            hInstance: GetModuleHandleW(None).unwrap().into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("GlassDockStack"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

/// Los `max` archivos/carpetas más recientes (por fecha de modificación).
pub fn recent_entries(dir: &str, max: usize) -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<(std::time::SystemTime, String, String)> = rd
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.') && !e.file_name().to_string_lossy().eq_ignore_ascii_case("desktop.ini"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.file_name().to_string_lossy().into_owned(), e.path().to_string_lossy().into_owned())))
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(max).map(|(_, n, p)| (n, p)).collect()
}

/// Devuelve Some(ruta) a abrir, Some(dir) si eligió "Abrir en el Explorador", None si canceló.
pub fn show(gfx: &Gfx, dir: &str, anchor: POINT, dark: bool, fx: crate::config::IconGlass) -> Option<String> {
    ensure_class();
    run(gfx, dir, anchor, dark, fx).unwrap_or_else(|e| {
        crate::log(&format!("stack: {e}"));
        None
    })
}

fn run(gfx: &Gfx, dir: &str, anchor: POINT, dark: bool, fx: crate::config::IconGlass) -> Result<Option<String>> {
    let s = crate::system::primary_monitor().scale;
    let entries = recent_entries(dir, 15);
    let fg = if dark { rgba(1.0, 1.0, 1.0, 0.94) } else { rgba(0.05, 0.05, 0.08, 0.92) };
    let (cols, cell_w, cell_h, icon) = (5usize, 112.0 * s, 118.0 * s, 64.0 * s);
    let rows = entries.len().div_ceil(cols).max(1);
    let margin = 18.0 * s;
    let pad = 14.0 * s;
    let title_h = 34.0 * s;
    let foot_h = 42.0 * s;
    let gw = pad * 2.0 + cols as f32 * cell_w;
    let gh = pad + title_h + rows as f32 * cell_h + foot_h;
    let (ww, wh) = ((gw + 2.0 * margin) as i32, (gh + 2.0 * margin) as i32);
    let mon = unsafe {
        let m = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut mi);
        mi.rcMonitor
    };
    let x = (anchor.x - ww / 2).clamp(mon.left, mon.right - ww);
    let y = (anchor.y - wh + margin as i32).clamp(mon.top, mon.bottom - wh);

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("GlassDockStack"),
            w!("GlassDock pila"),
            WS_POPUP,
            x,
            y,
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
    let glass = Glass::new(gfx, 16.0 * s, s, GlassStyle { blur: 34.0, saturation: 1.7, tint: if dark { 0.26 } else { 0.2 }, dark, shadow: true, vertical: false, rim: 0.35, tree: false, tint_rgb: None })?;
    glass.set_bounds(margin, margin, gw, gh);
    glass.set_light(0.3, 0.0);
    root.Children()?.InsertAtTop(&glass.root)?;

    let add_text = |t: &str, px: f32, x: f32, y: f32, maxw: f32, weight: DWRITE_FONT_WEIGHT, center: bool| -> Result<()> {
        let (surf, tw, th) = gfx.text_surface(t, px * s, weight, fg, maxw)?;
        let sp = gfx.sprite()?;
        sp.SetBrush(&gfx.surface_brush(&surf)?)?;
        sp.SetSize(v2(tw, th))?;
        let xx = if center { x + (maxw - tw) / 2.0 } else { x };
        sp.SetOffset(Vector3 { X: xx.round(), Y: y.round(), Z: 0.0 })?;
        root.Children()?.InsertAtTop(&sp)?;
        Ok(())
    };
    let folder_name = crate::shell::display_name(dir);
    add_text(&folder_name, 15.0, margin + pad, margin + pad, gw - 2.0 * pad, DWRITE_FONT_WEIGHT_SEMI_BOLD, false)?;

    let loader = IconLoader::new(hwnd);
    let mut sprites = Vec::new();
    let mut cells = Vec::new();
    let tile = icon.ceil();
    for (k, (name, path)) in entries.iter().enumerate() {
        let cx = margin + pad + (k % cols) as f32 * cell_w;
        let cy = margin + pad + title_h + (k / cols) as f32 * cell_h;
        let sp = gfx.sprite()?;
        sp.SetSize(v2(tile, tile))?;
        sp.SetOffset(Vector3 { X: (cx + (cell_w - tile) / 2.0).round(), Y: (cy + 6.0 * s).round(), Z: 0.0 })?;
        root.Children()?.InsertAtTop(&sp)?;
        sprites.push((path.clone(), sp));
        add_text(name, 11.5, cx + 4.0 * s, cy + 12.0 * s + tile, cell_w - 8.0 * s, DWRITE_FONT_WEIGHT_NORMAL, true)?;
        loader.request(path.clone(), vec![path.clone()], None, crate::config::IconGlass { style: crate::config::IconStyle::Native, ..fx.clone() });
        cells.push((cx, cy, path.clone()));
    }
    if entries.is_empty() {
        add_text("La carpeta está vacía", 13.0, margin + pad, margin + pad + title_h + 30.0 * s, gw - 2.0 * pad, DWRITE_FONT_WEIGHT_NORMAL, true)?;
    }
    // Botón "Abrir en el Explorador"
    let (bw, bh) = (220.0 * s, 30.0 * s);
    let (bx, by) = (margin + (gw - bw) / 2.0, margin + gh - foot_h + (foot_h - bh) / 2.0 - 4.0 * s);
    let btn = gfx.sprite()?;
    btn.SetBrush(&gfx.color_brush(if dark { color(34, 255, 255, 255) } else { color(24, 0, 0, 0) })?)?;
    btn.SetSize(v2(bw, bh))?;
    btn.SetOffset(Vector3 { X: bx, Y: by, Z: 0.0 })?;
    btn.SetClip(&gfx.comp.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, bw, bh, v2(bh / 2.0, bh / 2.0), v2(bh / 2.0, bh / 2.0), v2(bh / 2.0, bh / 2.0), v2(bh / 2.0, bh / 2.0))?)?;
    root.Children()?.InsertAtTop(&btn)?;
    add_text("Abrir en el Explorador", 12.5, bx, by + 6.0 * s, bw, DWRITE_FONT_WEIGHT_NORMAL, true)?;

    // Resaltado
    let hl = gfx.sprite()?;
    hl.SetBrush(&gfx.color_brush(if dark { color(30, 255, 255, 255) } else { color(18, 0, 0, 0) })?)?;
    let hr = 10.0 * s;
    hl.SetClip(&gfx.comp.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, cell_w, cell_h, v2(hr, hr), v2(hr, hr), v2(hr, hr), v2(hr, hr))?)?;
    hl.SetSize(v2(cell_w, cell_h))?;
    hl.SetOpacity(0.0)?;
    root.Children()?.InsertAtBottom(&hl)?;
    root.Children()?.Remove(&glass.root)?;
    root.Children()?.InsertAtBottom(&glass.root)?;

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        crate::zorder::bring_to_front(hwnd);
        SetCapture(hwnd);
    }
    CANCEL.store(false, std::sync::atomic::Ordering::Relaxed);
    if std::env::var_os("GLASSDOCK_DEBUG").is_some() {
        let cells_json: Vec<String> = cells.iter().map(|(cx, cy, p)| format!("{{\"path\":{:?},\"x\":{},\"y\":{}}}", p, x as f32 + cx + cell_w / 2.0, y as f32 + cy + cell_h / 2.0)).collect();
        let _ = std::fs::write(
            crate::config::dir().join("stack.json"),
            format!("{{\"dir\":{:?},\"button\":[{},{}],\"cells\":[{}]}}", dir, x as f32 + bx + bw / 2.0, y as f32 + by + bh / 2.0, cells_json.join(",")),
        );
    }

    let hit = |mx: f32, my: f32| -> Option<usize> { cells.iter().position(|(cx, cy, _)| mx >= *cx && mx < cx + cell_w && my >= *cy && my < cy + cell_h) };
    let on_btn = |mx: f32, my: f32| mx >= bx && mx < bx + bw && my >= by && my < by + bh;
    let mut result = None;
    let mut msg = MSG::default();
    loop {
        if CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        unsafe {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
        }
        let mx = (msg.lParam.0 & 0xffff) as i16 as f32;
        let my = ((msg.lParam.0 >> 16) & 0xffff) as i16 as f32;
        match msg.message {
            WM_APP_ICON if msg.hwnd == hwnd => {
                while let Ok(l) = loader.rx.try_recv() {
                    let Some(ly) = l.layers else { continue };
                    if let Ok(surf) = gfx.icon_surface(&ly.color, ICON_PX, ICON_PX, tile as i32) {
                        for (p, sp) in sprites.iter().filter(|(p, _)| *p == l.key) {
                            let _ = p;
                            if let Ok(b) = gfx.surface_brush(&surf) {
                                let _ = sp.SetBrush(&b);
                            }
                        }
                    }
                }
            }
            WM_MOUSEMOVE if msg.hwnd == hwnd => match hit(mx, my) {
                Some(k) => {
                    let (cx, cy, _) = &cells[k];
                    let _ = hl.SetOffset(Vector3 { X: *cx, Y: *cy, Z: 0.0 });
                    let _ = hl.SetOpacity(1.0);
                }
                None => {
                    let _ = hl.SetOpacity(0.0);
                }
            },
            WM_LBUTTONDOWN if msg.hwnd == hwnd => {
                if mx < 0.0 || my < 0.0 || mx >= ww as f32 || my >= wh as f32 {
                    break;
                }
            }
            WM_LBUTTONUP if msg.hwnd == hwnd => {
                if let Some(k) = hit(mx, my) {
                    result = Some(cells[k].2.clone());
                    break;
                }
                if on_btn(mx, my) {
                    result = Some(dir.to_string());
                    break;
                }
            }
            WM_KEYDOWN if msg.wParam.0 == 0x1B => break,
            WM_RBUTTONDOWN => break,
            _ => unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
    }
    unsafe {
        let _ = ReleaseCapture();
        CANCEL.store(false, std::sync::atomic::Ordering::Relaxed);
        let _ = DestroyWindow(hwnd);
    }
    let _ = std::fs::remove_file(crate::config::dir().join("stack.json"));
    drop(glass);
    Ok(result)
}
