//! Popup de vidrio con miniaturas en vivo (DWM thumbnails) de las ventanas de una app.

use crate::anim::Spring;
use crate::config::Edge;
use crate::gfx::glass::{Glass, GlassStyle};
use crate::gfx::*;
use crate::shell;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectWrite::{DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::Result;
use windows_numerics::Vector3;

struct Card {
    hwnd: HWND,
    thumb: isize,
    /// Rect de la tarjeta en coordenadas de la ventana.
    card: RECT,
    dest: RECT,
    close: RECT,
}

pub struct Preview {
    pub hwnd: HWND,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    content: ContainerVisual,
    glass: Option<Glass>,
    highlight: SpriteVisual,
    cards: Vec<Card>,
    pub app_key: String,
    alpha: Spring,
    shown: bool,
    hover: Option<usize>,
    hover_close: bool,
    pub mouse_inside: bool,
    tracking: bool,
    dark: bool,
    scale: f32,
}

fn contains(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

impl Preview {
    pub fn new(g: &Gfx, hwnd: HWND) -> Result<Preview> {
        let target = g.target(hwnd)?;
        let root = g.container()?;
        target.SetRoot(&root)?;
        let content = g.container()?;
        let highlight = g.sprite()?;
        root.Children()?.InsertAtTop(&content)?;
        Ok(Preview {
            hwnd,
            _target: target,
            root,
            content,
            glass: None,
            highlight,
            cards: Vec::new(),
            app_key: String::new(),
            alpha: Spring::new(0.0, 20.0, 1.0),
            shown: false,
            hover: None,
            hover_close: false,
            mouse_inside: false,
            tracking: false,
            dark: true,
            scale: 1.0,
        })
    }

    pub fn visible(&self) -> bool {
        self.shown
    }

    pub fn windows(&self) -> Vec<HWND> {
        self.cards.iter().map(|c| c.hwnd).collect()
    }

    fn clear(&mut self) {
        for c in self.cards.drain(..) {
            unsafe {
                let _ = DwmUnregisterThumbnail(c.thumb);
            }
        }
        let _ = self.content.Children().and_then(|c| c.RemoveAll());
    }

    pub fn hide(&mut self) {
        if !self.shown {
            return;
        }
        self.shown = false;
        self.clear();
        self.alpha.snap(0.0);
        self.mouse_inside = false;
        self.hover = None;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(&mut self, g: &Gfx, key: String, windows: Vec<HWND>, anchor: POINT, edge: Edge, s: f32, style: GlassStyle) -> Result<()> {
        let was_shown = self.shown;
        self.clear();
        self.app_key = key;
        self.dark = style.dark;
        self.scale = s;

        let count = windows.len().max(1);
        // Grilla: hasta 5 por fila.
        let cols = count.min(5);
        let rows_n = count.div_ceil(cols);
        let n = cols as f32;
        let mon = unsafe {
            let m = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(m, &mut mi);
            mi.rcWork
        };
        let margin = (22.0 * s).round(); // espacio para la sombra
        let pad = (10.0 * s).round();
        let gap = (8.0 * s).round();
        let title_h = (22.0 * s).round();
        let max_total = (mon.right - mon.left) as f32 - 2.0 * margin - 2.0 * pad - 40.0 * s;
        let cw = (210.0 * s).min((max_total - (n - 1.0) * gap) / n).max(90.0 * s).round();
        let th = (cw * 0.62).round();
        let ch = title_h + th + pad * 0.6;
        let gw = pad * 2.0 + n * cw + (n - 1.0) * gap;
        let gh = pad * 2.0 + rows_n as f32 * ch + (rows_n as f32 - 1.0) * gap;
        let (ww, wh) = ((gw + margin * 2.0) as i32, (gh + margin * 2.0) as i32);

        let (mut x, mut y) = match edge {
            Edge::Bottom => (anchor.x - ww / 2, anchor.y - wh + margin as i32),
            Edge::Top => (anchor.x - ww / 2, anchor.y - margin as i32),
            Edge::Left => (anchor.x - margin as i32, anchor.y - wh / 2),
            Edge::Right => (anchor.x - ww + margin as i32, anchor.y - wh / 2),
        };
        x = x.clamp(mon.left - margin as i32, mon.right - ww + margin as i32);
        y = y.clamp(mon.top - margin as i32, mon.bottom - wh + margin as i32);

        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, ww, wh, SWP_NOACTIVATE);
        }

        // Vidrio
        let glass = Glass::new(g, 14.0 * s, s, style)?;
        glass.set_bounds(margin, margin, gw, gh);
        glass.set_light(0.3, 0.0);
        let kids = self.content.Children()?;
        kids.InsertAtTop(&glass.root)?;

        // Resaltado de la tarjeta bajo el cursor
        let hl_r = (9.0 * s).round();
        let hl_surf = g.surface((hl_r * 2.0 + 4.0) as i32, (hl_r * 2.0 + 4.0) as i32)?;
        let hl_c = if self.dark { rgba(1.0, 1.0, 1.0, 0.12) } else { rgba(0.0, 0.0, 0.0, 0.07) };
        let sz = hl_r * 2.0 + 4.0;
        g.draw(&hl_surf, |dc| unsafe {
            if let Ok(b) = dc.CreateSolidColorBrush(&hl_c, None) {
                dc.FillRoundedRectangle(&rrect(0.0, 0.0, sz, sz, hl_r), &b);
            }
        })?;
        self.highlight.SetBrush(&g.nine_grid(&hl_surf, hl_r + 1.0)?)?;
        self.highlight.SetOpacity(0.0)?;
        kids.InsertAtTop(&self.highlight)?;

        let text_c = if self.dark { rgba(1.0, 1.0, 1.0, 0.92) } else { rgba(0.0, 0.0, 0.0, 0.85) };
        for (i, w) in windows.iter().enumerate() {
            let cx = margin + pad + (i % cols) as f32 * (cw + gap);
            let cy = margin + pad + (i / cols) as f32 * (ch + gap);
            let card = RECT { left: (cx - pad * 0.4) as i32, top: (cy - pad * 0.4) as i32, right: (cx + cw + pad * 0.4) as i32, bottom: (cy + ch + pad * 0.2) as i32 };
            let close_sz = (18.0 * s).round();
            let close = RECT { left: (cx + cw - close_sz) as i32, top: cy as i32, right: (cx + cw) as i32, bottom: (cy + close_sz) as i32 };

            // Título
            let title = shell::window_title(*w);
            if let Ok((surf, tw, tth)) = g.text_surface(&title, 12.0 * s, DWRITE_FONT_WEIGHT_SEMI_BOLD, text_c, cw - close_sz - 6.0 * s) {
                let sp = g.sprite()?;
                sp.SetBrush(&g.surface_brush(&surf)?)?;
                sp.SetSize(v2(tw, tth))?;
                sp.SetOffset(Vector3 { X: cx.round(), Y: (cy + (close_sz - tth) / 2.0).round(), Z: 0.0 })?;
                kids.InsertAtTop(&sp)?;
            }
            if let Ok((surf, tw, tth)) = g.text_surface("\u{2715}", 11.0 * s, DWRITE_FONT_WEIGHT_NORMAL, text_c, 40.0 * s) {
                let sp = g.sprite()?;
                sp.SetBrush(&g.surface_brush(&surf)?)?;
                sp.SetSize(v2(tw, tth))?;
                sp.SetOpacity(0.7)?;
                sp.SetOffset(Vector3 { X: (close.left as f32 + (close_sz - tw) / 2.0).round(), Y: (close.top as f32 + (close_sz - tth) / 2.0).round(), Z: 0.0 })?;
                kids.InsertAtTop(&sp)?;
            }

            // Miniatura
            let Ok(thumb) = (unsafe { DwmRegisterThumbnail(self.hwnd, *w) }) else { continue };
            let src = unsafe { DwmQueryThumbnailSourceSize(thumb) }.unwrap_or(SIZE { cx: 16, cy: 9 });
            let area = (cw, th);
            let k = (area.0 / src.cx.max(1) as f32).min(area.1 / src.cy.max(1) as f32);
            let (tw, tth) = (src.cx as f32 * k, src.cy as f32 * k);
            let tx = cx + (area.0 - tw) / 2.0;
            let ty = cy + title_h + (area.1 - tth) / 2.0;
            let dest = RECT { left: tx as i32, top: ty as i32, right: (tx + tw) as i32, bottom: (ty + tth) as i32 };
            self.cards.push(Card { hwnd: *w, thumb, card, dest, close });
        }
        self.glass = Some(glass);
        if !was_shown {
            self.alpha.snap(0.0);
        }
        self.alpha.target = 1.0;
        self.shown = true;
        self.hover = None;
        self.apply_alpha();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }

    fn apply_alpha(&self) {
        let a = self.alpha.value.clamp(0.0, 1.0);
        let _ = self.root.SetOpacity(a);
        let lift = (1.0 - a) * 8.0 * self.scale;
        let _ = self.root.SetOffset(Vector3 { X: 0.0, Y: lift, Z: 0.0 });
        for c in &self.cards {
            let d = RECT { left: c.dest.left, top: c.dest.top + lift as i32, right: c.dest.right, bottom: c.dest.bottom + lift as i32 };
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: d,
                opacity: (a * 255.0) as u8,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
                ..Default::default()
            };
            unsafe {
                let _ = DwmUpdateThumbnailProperties(c.thumb, &props);
            }
        }
    }

    pub fn step(&mut self, dt: f32) -> bool {
        if !self.shown {
            return false;
        }
        let moving = self.alpha.step(dt);
        if moving {
            self.apply_alpha();
        }
        moving
    }

    fn set_hover(&mut self, h: Option<usize>, close: bool) {
        if h == self.hover && close == self.hover_close {
            return;
        }
        self.hover = h;
        self.hover_close = close;
        match h.and_then(|i| self.cards.get(i)) {
            Some(c) => {
                let r = c.card;
                let _ = self.highlight.SetOffset(Vector3 { X: r.left as f32, Y: r.top as f32, Z: 0.0 });
                let _ = self.highlight.SetSize(v2((r.right - r.left) as f32, (r.bottom - r.top) as f32));
                let _ = self.highlight.SetOpacity(1.0);
            }
            None => {
                let _ = self.highlight.SetOpacity(0.0);
            }
        }
    }

    pub fn on_mouse_move(&mut self, x: i32, y: i32) {
        if !self.tracking {
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking = true;
        }
        self.mouse_inside = true;
        let h = self.cards.iter().position(|c| contains(&c.card, x, y));
        let close = h.is_some_and(|i| contains(&self.cards[i].close, x, y));
        self.set_hover(h, close);
    }

    pub fn on_mouse_leave(&mut self) {
        self.tracking = false;
        self.mouse_inside = false;
        self.set_hover(None, false);
    }

    /// Click del medio sobre una miniatura: cerrar esa ventana.
    pub fn on_middle(&mut self, x: i32, y: i32) {
        if let Some(c) = self.cards.iter().find(|c| contains(&c.card, x, y)) {
            shell::close(c.hwnd);
        }
    }

    /// Click: devuelve la ventana a activar (None si se cerró o no hubo acierto).
    pub fn on_click(&mut self, x: i32, y: i32) -> Option<HWND> {
        let i = self.cards.iter().position(|c| contains(&c.card, x, y))?;
        let c = &self.cards[i];
        if contains(&c.close, x, y) {
            shell::close(c.hwnd);
            None
        } else {
            let h = c.hwnd;
            self.hide();
            Some(h)
        }
    }
}
