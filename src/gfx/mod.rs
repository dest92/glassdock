//! Dispositivo gráfico: Windows.UI.Composition + Direct2D + DirectWrite.

pub mod effects;
pub mod glass;

use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Graphics::SizeInt32;
use windows::System::DispatcherQueueController;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Foundation::{HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIDevice3};
use windows::Win32::System::WinRT::Composition::*;
use windows::Win32::System::WinRT::*;
use windows_core::{HSTRING, Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2};


#[derive(Clone)]
pub struct Gfx {
    pub comp: Compositor,
    pub gdev: CompositionGraphicsDevice,
    pub dwrite: IDWriteFactory,
    _dq: DispatcherQueueController,
    d2d: ID2D1Device,
    d3d: ID3D11Device,
}

pub fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

pub fn color(a: u8, r: u8, g: u8, b: u8) -> Color {
    Color { A: a, R: r, G: g, B: b }
}

pub fn rrect(l: f32, t: f32, r: f32, b: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: l, top: t, right: r, bottom: b }, radiusX: radius, radiusY: radius }
}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        let dq = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })?
        };
        let comp = Compositor::new()?;
        let d3d = create_d3d()?;
        let dxgi: IDXGIDevice = d3d.cast()?;
        let d2d = unsafe { D2D1CreateDevice(&dxgi, None)? };
        let gdev = unsafe { comp.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2d)? };
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        Ok(Gfx { comp, gdev, dwrite, _dq: dq, d2d, d3d })
    }

    /// En reposo: suelta cachés internas de D2D y memoria temporal del driver.
    /// No toca superficies vivas; D2D recrea lo que necesite en el próximo dibujo.
    pub fn trim(&self) {
        unsafe {
            self.d2d.ClearResources(0);
            if let Ok(dxgi) = self.d3d.cast::<IDXGIDevice3>() {
                dxgi.Trim();
            }
        }
    }

    pub fn target(&self, hwnd: HWND) -> Result<DesktopWindowTarget> {
        unsafe { self.comp.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, true) }
    }

    pub fn surface(&self, w: i32, h: i32) -> Result<CompositionDrawingSurface> {
        self.gdev.CreateDrawingSurface2(
            SizeInt32 { Width: w.max(1), Height: h.max(1) },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )
    }

    pub fn sprite(&self) -> Result<SpriteVisual> {
        self.comp.CreateSpriteVisual()
    }

    pub fn container(&self) -> Result<ContainerVisual> {
        self.comp.CreateContainerVisual()
    }

    pub fn surface_brush(&self, s: &CompositionDrawingSurface) -> Result<CompositionSurfaceBrush> {
        let b = self.comp.CreateSurfaceBrushWithSurface(s)?;
        b.SetStretch(CompositionStretch::Fill)?;
        Ok(b)
    }

    /// Nine-grid sobre una superficie: esquinas fijas, centro estirado.
    pub fn nine_grid(&self, s: &CompositionDrawingSurface, inset: f32) -> Result<CompositionNineGridBrush> {
        let src = self.comp.CreateSurfaceBrushWithSurface(s)?;
        let ng = self.comp.CreateNineGridBrush()?;
        ng.SetSource(&src)?;
        ng.SetInsets(inset)?;
        Ok(ng)
    }

    pub fn color_brush(&self, c: Color) -> Result<CompositionColorBrush> {
        self.comp.CreateColorBrushWithColor(c)
    }

    /// Dibuja en una superficie de composición con Direct2D.
    pub fn draw(&self, s: &CompositionDrawingSurface, f: impl FnOnce(&ID2D1DeviceContext)) -> Result<()> {
        let interop: ICompositionDrawingSurfaceInterop = s.cast()?;
        let size = s.SizeInt32()?;
        let mut off = POINT::default();
        unsafe {
            let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut off)?;
            dc.SetTransform(&Matrix3x2::translation(off.x as f32, off.y as f32));
            // La superficie puede vivir dentro de un atlas: limitar Clear a su rect.
            let r = D2D_RECT_F { left: 0.0, top: 0.0, right: size.Width as f32, bottom: size.Height as f32 };
            dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
            dc.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            f(&dc);
            dc.PopAxisAlignedClip();
            interop.EndDraw()?;
        }
        Ok(())
    }

    /// Sube un ícono BGRA premultiplicado reducido a `target` px con cubic de alta
    /// calidad (el zoom máximo); de ahí para abajo el muestreo lineal alcanza.
    pub fn icon_surface(&self, px: &[u8], w: u32, h: u32, target: i32) -> Result<CompositionDrawingSurface> {
        let surf = self.surface(target, target)?;
        let t = target as f32;
        self.draw(&surf, |dc| unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            if let Ok(bmp) = dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr() as _), w * 4, &props) {
                let dst = D2D_RECT_F { left: 0.0, top: 0.0, right: t, bottom: t };
                dc.DrawBitmap(&bmp, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            }
        })?;
        Ok(surf)
    }

    /// Renderiza un texto de una línea; devuelve la superficie y su tamaño en px.
    pub fn text_surface(&self, text: &str, px_size: f32, weight: DWRITE_FONT_WEIGHT, c: D2D1_COLOR_F, max_w: f32) -> Result<(CompositionDrawingSurface, f32, f32)> {
        self.text_surface_font(text, "Segoe UI Variable Text", px_size, weight, c, max_w)
    }

    /// Igual que `text_surface` con otra fuente (p. ej. "Segoe Fluent Icons" para glifos).
    pub fn text_surface_font(&self, text: &str, font: &str, px_size: f32, weight: DWRITE_FONT_WEIGHT, c: D2D1_COLOR_F, max_w: f32) -> Result<(CompositionDrawingSurface, f32, f32)> {
        unsafe {
            let fmt = self.dwrite.CreateTextFormat(
                &HSTRING::from(font),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                px_size,
                w!("es-ar"),
            )?;
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let sign = self.dwrite.CreateEllipsisTrimmingSign(&fmt)?;
            fmt.SetTrimming(&trimming, &sign)?;
            let wide: Vec<u16> = text.encode_utf16().collect();
            let layout = self.dwrite.CreateTextLayout(&wide, &fmt, max_w, px_size * 2.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            let (tw, th) = (m.width.min(max_w).ceil() + 2.0, m.height.ceil() + 2.0);
            let s = self.surface(tw as i32, th as i32)?;
            self.draw(&s, |dc| {
                if let Ok(b) = dc.CreateSolidColorBrush(&c, None) {
                    dc.DrawTextLayout(v2(1.0, 1.0), &layout, &b, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                }
            })?;
            Ok((s, tw, th))
        }
    }

    /// Pincel "vidrio": fondo del escritorio desenfocado, saturado y teñido.
    pub fn glass_brush(&self, amount: f32, sat: f32, tint: [f32; 4]) -> Result<CompositionBrush> {
        self.glass_brush_on(amount, sat, tint, false)
    }

    /// `tree = true` muestrea lo que hay detrás dentro del mismo árbol de visuals
    /// (para previews sobre un fondo propio); `false`, el escritorio detrás de la ventana.
    pub fn backdrop(&self, tree: bool) -> Result<CompositionBackdropBrush> {
        if tree { self.comp.CreateBackdropBrush() } else { self.comp.CreateHostBackdropBrush() }
    }

    pub fn glass_brush_on(&self, amount: f32, sat: f32, tint: [f32; 4], tree: bool) -> Result<CompositionBrush> {
        use effects::*;
        let graph = composite(
            "Glass",
            vec![saturation("Sat", blur_fx(amount)?, sat), flood("Tint", tint)],
        );
        let factory = self.comp.CreateEffectFactory(&graph.cast::<windows::Graphics::Effects::IGraphicsEffect>()?)?;
        let brush = factory.CreateBrush()?;
        brush.SetSourceParameter(&HSTRING::from("backdrop"), &self.backdrop(tree)?)?;
        brush.cast()
    }

    /// Pincel para el "lente" del borde: el fondo casi nítido, más saturado y brillante.
    pub fn lens_brush(&self, tree: bool) -> Result<CompositionBrush> {
        use effects::*;
        let graph = exposure("Exp", saturation("Sat", blur("Blur", source("backdrop")?, 3.0), 2.0), 0.35);
        let factory = self.comp.CreateEffectFactory(&graph.cast::<windows::Graphics::Effects::IGraphicsEffect>()?)?;
        let brush = factory.CreateBrush()?;
        brush.SetSourceParameter(&HSTRING::from("backdrop"), &self.backdrop(tree)?)?;
        brush.cast()
    }
}

fn blur_fx(amount: f32) -> Result<windows::Graphics::Effects::IGraphicsEffectSource> {
    Ok(effects::blur("Blur", effects::source("backdrop")?, amount))
}

fn create_d3d() -> Result<ID3D11Device> {
    let mut dev = None;
    // Sólo dibujamos íconos y texto de vez en cuando (el blur y la composición los
    // hace DWM en la GPU), así que WARP alcanza y evita cargar el driver de video:
    // ~20 MB en vez de ~80 MB. GLASSDOCK_GPU=1 fuerza el device de hardware.
    let drivers = if std::env::var_os("GLASSDOCK_GPU").is_some() { [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] } else { [D3D_DRIVER_TYPE_WARP, D3D_DRIVER_TYPE_HARDWARE] };
    for driver in drivers {
        let r = unsafe {
            D3D11CreateDevice(None, driver, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None)
        };
        if r.is_ok() {
            if let Some(d) = dev {
                return Ok(d);
            }
        }
    }
    Err(windows::Win32::Foundation::E_FAIL.into())
}
