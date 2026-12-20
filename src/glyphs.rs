//! Íconos generados para los docklets (escritorio, reloj, batería, volumen, media):
//! Direct2D sobre un bitmap WIC en el hilo de íconos. Después pasan por el mismo
//! efecto de vidrio (`iconfx`) que cualquier ícono de app.
//!
//! Especificaciones (el texto después de `glassdock:`):
//!   desktop | clock:HH:MM|fecha | battery:NN:C | volume:NN:M | media:P

use crate::icons::ICON_PX;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows_core::{HSTRING, Result, w};
use windows_numerics::Vector2;

fn col(hex: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: ((hex >> 16) & 0xff) as f32 / 255.0, g: ((hex >> 8) & 0xff) as f32 / 255.0, b: (hex & 0xff) as f32 / 255.0, a }
}

pub fn render(spec: &str) -> Option<Vec<u8>> {
    let body = spec.strip_prefix("glassdock:")?;
    unsafe { draw(body).ok() }
}

unsafe fn draw(body: &str) -> Result<Vec<u8>> {
    unsafe {
        let n = ICON_PX;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bmp = wic.CreateBitmap(n, n, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let rt = factory.CreateWicBitmapRenderTarget(&bmp, &props)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        rt.BeginDraw();
        rt.Clear(Some(&D2D1_COLOR_F::default()));

        let mut parts = body.split(':');
        let kind = parts.next().unwrap_or("");
        let (top, bottom, glyph, text): (u32, u32, Option<char>, Option<(String, String)>) = match kind {
            "desktop" => (0x4facfe, 0x2563eb, Some('\u{E7F4}'), None),
            "clock" => {
                let rest: Vec<&str> = parts.collect();
                let joined = rest.join(":");
                let (t, d) = joined.split_once('|').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((joined.clone(), String::new()));
                (0x3b3f4e, 0x14161d, None, Some((t, d)))
            }
            "battery" => {
                let lvl: u32 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                let charging = parts.next() == Some("1");
                let step = (lvl / 10).min(10);
                let g = if charging {
                    if step >= 10 { '\u{EA93}' } else { char::from_u32(0xE85A + step).unwrap_or('\u{E85A}') }
                } else if step >= 10 {
                    '\u{E83F}'
                } else {
                    char::from_u32(0xE850 + step).unwrap_or('\u{E850}')
                };
                let (a, b) = if lvl < 20 && !charging { (0xff6a5c, 0xc0392b) } else { (0x7ee081, 0x2e9e4f) };
                (a, b, Some(g), None)
            }
            "volume" => {
                let lvl: u32 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                let muted = parts.next() == Some("1");
                let g = if muted || lvl == 0 { '\u{E74F}' } else { char::from_u32(0xE993 + (lvl * 3 / 100).min(2)).unwrap_or('\u{E995}') };
                (0xa66cff, 0x5b2bd6, Some(g), None)
            }
            "media" => {
                let playing = parts.next() == Some("1");
                (0xff5f8f, 0xd6246e, Some(if playing { '\u{E769}' } else { '\u{E768}' }), None)
            }
            "launchpad" => (0x9aa4b8, 0x4b556b, Some('\u{F0E2}'), None),
            _ => (0x888888, 0x444444, Some('\u{E946}'), None),
        };

        // Fondo: squircle con gradiente vertical.
        let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: col(top, 1.0) }, D2D1_GRADIENT_STOP { position: 1.0, color: col(bottom, 1.0) }];
        let coll = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let lin = rt.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: 0.0, Y: 28.0 }, endPoint: Vector2 { X: 0.0, Y: 228.0 } },
            None,
            &coll,
        )?;
        let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: 28.0, top: 28.0, right: 228.0, bottom: 228.0 }, radiusX: 56.0, radiusY: 56.0 };
        rt.FillRoundedRectangle(&rr, &lin);

        let white = rt.CreateSolidColorBrush(&col(0xffffff, 1.0), None)?;
        let center = |fmt: &IDWriteTextFormat, s: &str, top: f32, bottom: f32| -> Result<()> {
            let wide: Vec<u16> = s.encode_utf16().collect();
            fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let r = D2D_RECT_F { left: 28.0, top, right: 228.0, bottom };
            rt.DrawText(&wide, fmt, &r, &white, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            Ok(())
        };
        if let Some(g) = glyph {
            let fmt = dw
                .CreateTextFormat(w!("Segoe Fluent Icons"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 112.0, w!("es-ar"))
                .or_else(|_| dw.CreateTextFormat(w!("Segoe MDL2 Assets"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 112.0, w!("es-ar")))?;
            center(&fmt, &g.to_string(), 28.0, 228.0)?;
        }
        if let Some((t, d)) = text {
            let big = dw.CreateTextFormat(&HSTRING::from("Segoe UI Variable Display"), None, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 70.0, w!("es-ar"))?;
            center(&big, &t, 50.0, 160.0)?;
            let small = dw.CreateTextFormat(&HSTRING::from("Segoe UI Variable Text"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 30.0, w!("es-ar"))?;
            center(&small, &d, 150.0, 205.0)?;
        }
        rt.EndDraw(None, None)?;
        let mut px = vec![0u8; (n * n * 4) as usize];
        bmp.CopyPixels(std::ptr::null(), n * 4, &mut px)?;
        Ok(px)
    }
}
