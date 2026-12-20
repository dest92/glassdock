//! Material "liquid glass": pila de visuals que imitan vidrio grueso.
//!
//!  shadow  sombra difusa
//!  lens    borde exterior: el fondo casi nítido, saturado y brillante (refracción)
//!  body    interior: fondo desenfocado + saturado + tinte
//!  glow    brillo interno suave que sigue al cursor
//!  inner   línea fina oscura interior (definición sobre fondos claros)
//!  rim     borde con gradiente (luz arriba, reflejo abajo)
//!  spec    reflejo especular del borde que sigue al cursor
//!
//! Los bordes son formas vectoriales (ShapeVisual) con trazo en gradiente:
//! cambiar el tamaño sólo actualiza geometrías y clips, nada se redibuja.

use super::*;

#[derive(Clone, Copy, PartialEq)]
pub struct GlassStyle {
    pub blur: f32,
    pub saturation: f32,
    pub tint: f32,
    pub dark: bool,
    pub shadow: bool,
    /// Dock vertical: los reflejos se orientan a lo largo del eje Y.
    pub vertical: bool,
    /// Intensidad del borde brillante (0 = invisible).
    pub rim: f32,
    /// Refractar el árbol de visuals (preview) en vez del escritorio.
    pub tree: bool,
    /// Tinte de color (RGB 0..1) mezclado con el tinte neutro.
    pub tint_rgb: Option<[f32; 3]>,
}

impl GlassStyle {
    pub fn plain(dark: bool) -> Self {
        GlassStyle { blur: 26.0, saturation: 1.8, tint: 0.1, dark, shadow: true, vertical: false, rim: 0.35, tree: false, tint_rgb: None }
    }
}

/// Geometría redondeada con un inset fijo respecto del borde del vidrio.
struct Ring {
    geom: CompositionRoundedRectangleGeometry,
    inset: f32,
}

pub struct Glass {
    pub root: ContainerVisual,
    lens_clip: RectangleClip,
    body_clip: RectangleClip,
    rings: Vec<Ring>,
    glow_brush: CompositionRadialGradientBrush,
    spec_brush: CompositionRadialGradientBrush,
    radius: f32,
    edge: f32,
}

fn full(v: &Visual) -> Result<()> {
    v.SetRelativeSizeAdjustment(v2(1.0, 1.0))
}

fn radial(g: &Gfx, stops: &[(f32, Color)], radius: Vector2) -> Result<CompositionRadialGradientBrush> {
    let b = g.comp.CreateRadialGradientBrush()?;
    for (o, c) in stops {
        b.ColorStops()?.Append(&g.comp.CreateColorGradientStopWithOffsetAndColor(*o, *c)?)?;
    }
    b.SetEllipseRadius(radius)?;
    Ok(b)
}

fn rounded_clip(g: &Gfx, r: f32) -> Result<RectangleClip> {
    let clip = g.comp.CreateRectangleClip()?;
    let rv = v2(r, r);
    clip.SetTopLeftRadius(rv)?;
    clip.SetTopRightRadius(rv)?;
    clip.SetBottomLeftRadius(rv)?;
    clip.SetBottomRightRadius(rv)?;
    Ok(clip)
}

impl Glass {
    /// `radius` y `scale` en píxeles físicos.
    pub fn new(g: &Gfx, radius: f32, scale: f32, st: GlassStyle) -> Result<Glass> {
        let root = g.container()?;
        let kids = root.Children()?;
        let sw = scale.max(1.0);
        let edge = (2.5 * scale).round().max(2.0);

        if st.shadow {
            // Sombra con la silueta redondeada (superficie nine-grid como máscara).
            let inset = (radius + 2.0).ceil();
            let s = (inset * 2.0 + 2.0) as i32;
            let solid = g.surface(s, s)?;
            let sf = s as f32;
            g.draw(&solid, |dc| unsafe {
                if let Ok(b) = dc.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) {
                    dc.FillRoundedRectangle(&rrect(0.0, 0.0, sf, sf, radius), &b);
                }
            })?;
            let caster = g.sprite()?;
            full(&caster.cast()?)?;
            let sh = g.comp.CreateDropShadow()?;
            sh.SetMask(&g.nine_grid(&solid, inset)?)?;
            let (blur, off, op) = (26.0, 7.0, if st.dark { 0.34 } else { 0.16 });
            sh.SetBlurRadius(blur * scale)?;
            sh.SetOffset(windows_numerics::Vector3 { X: 0.0, Y: off * scale, Z: 0.0 })?;
            sh.SetOpacity(op)?;
            sh.SetColor(color(255, 0, 0, 0))?;
            caster.SetShadow(&sh)?;
            kids.InsertAtTop(&caster)?;
        }

        // Borde "lente": fondo casi nítido, más saturado y brillante.
        let lens = g.sprite()?;
        full(&lens.cast()?)?;
        let lens_clip = rounded_clip(g, radius)?;
        match g.lens_brush(st.tree) {
            Ok(b) => lens.SetBrush(&b)?,
            Err(e) => {
                crate::log(&format!("lens_brush: {e}"));
                lens.SetBrush(&g.color_brush(color(60, 255, 255, 255))?)?;
            }
        }
        lens.SetOpacity((st.rim * 1.6).min(1.0) * if st.dark { 0.8 } else { 1.0 })?;
        lens.SetClip(&lens_clip)?;
        kids.InsertAtTop(&lens)?;

        // Cuerpo desenfocado, apenas metido hacia adentro.
        let body = g.sprite()?;
        full(&body.cast()?)?;
        let mut tint = if st.dark { [0.06, 0.06, 0.08, st.tint + 0.08] } else { [1.0, 1.0, 1.0, st.tint + 0.06] };
        if let Some([r, g, b]) = st.tint_rgb {
            // Mezcla suave hacia el color del fondo (35%).
            let k = 0.35;
            tint = [tint[0] * (1.0 - k) + r * k, tint[1] * (1.0 - k) + g * k, tint[2] * (1.0 - k) + b * k, tint[3] + 0.04];
        }
        let brush: CompositionBrush = match g.glass_brush_on(st.blur * scale, st.saturation, tint, st.tree) {
            Ok(b) => b,
            Err(e) => {
                crate::log(&format!("glass_brush: {e}"));
                g.color_brush(if st.dark { color(200, 30, 30, 34) } else { color(200, 240, 240, 244) })?.cast()?
            }
        };
        body.SetBrush(&brush)?;
        let body_clip = rounded_clip(g, (radius - edge).max(0.0))?;
        body_clip.SetLeft(edge)?;
        body_clip.SetTop(edge)?;
        body.SetClip(&body_clip)?;
        kids.InsertAtTop(&body)?;

        // Capas vectoriales
        let shapes = g.comp.CreateShapeVisual()?;
        full(&shapes.cast()?)?;
        let list = shapes.Shapes()?;
        let mut rings = Vec::new();
        let mut add = |inset: f32, fill: Option<CompositionBrush>, stroke: Option<CompositionBrush>, width: f32| -> Result<()> {
            let geom = g.comp.CreateRoundedRectangleGeometry()?;
            geom.SetCornerRadius(v2((radius - inset).max(0.0), (radius - inset).max(0.0)))?;
            geom.SetOffset(v2(inset, inset))?;
            let shape = g.comp.CreateSpriteShapeWithGeometry(&geom)?;
            if let Some(f) = fill {
                shape.SetFillBrush(&f)?;
            }
            if let Some(s) = stroke {
                shape.SetStrokeBrush(&s)?;
                shape.SetStrokeThickness(width)?;
            }
            list.Append(&shape)?;
            rings.push(Ring { geom, inset });
            Ok(())
        };

        let (glow_r, spec_r) = if st.vertical { (v2(1.3, 0.45), v2(1.2, 0.25)) } else { (v2(0.45, 1.3), v2(0.25, 1.2)) };
        let glow_brush = radial(g, &[(0.0, color(if st.dark { 30 } else { 55 }, 255, 255, 255)), (1.0, color(0, 255, 255, 255))], glow_r)?;
        add(0.0, Some(glow_brush.cast()?), None, 0.0)?;

        // Borde con gradiente
        let lin = g.comp.CreateLinearGradientBrush()?;
        lin.SetStartPoint(v2(0.0, 0.0))?;
        lin.SetEndPoint(if st.vertical { v2(1.0, 0.0) } else { v2(0.0, 1.0) })?;
        // Borde casi invisible: sólo luz arriba y un reflejo tenue abajo.
        let rim = st.rim.clamp(0.0, 1.0);
        for (o, a) in [(0.0, 230.0), (0.3, 20.0), (0.7, 0.0), (1.0, 90.0)] {
            let a = (a * rim) as u8;
            lin.ColorStops()?.Append(&g.comp.CreateColorGradientStopWithOffsetAndColor(o, color(a, 255, 255, 255))?)?;
        }
        add(sw * 0.5, None, Some(lin.cast()?), sw)?;

        // Especular que sigue al cursor
        let sa = (255.0 * (st.rim * 2.0).min(1.0)) as u8;
        let spec_brush = radial(g, &[(0.0, color(sa, 255, 255, 255)), (0.45, color(sa / 2, 255, 255, 255)), (1.0, color(0, 255, 255, 255))], spec_r)?;
        add(sw * 0.8, None, Some(spec_brush.cast()?), sw * 1.6)?;

        kids.InsertAtTop(&shapes)?;

        let glass = Glass { root, lens_clip, body_clip, rings, glow_brush, spec_brush, radius, edge };
        glass.set_light(0.25, 0.0);
        Ok(glass)
    }

    pub fn set_bounds(&self, x: f32, y: f32, w: f32, h: f32) {
        let _ = self.root.SetOffset(windows_numerics::Vector3 { X: x, Y: y, Z: 0.0 });
        let _ = self.root.SetSize(v2(w, h));
        let _ = self.lens_clip.SetRight(w);
        let _ = self.lens_clip.SetBottom(h);
        let _ = self.body_clip.SetRight(w - self.edge);
        let _ = self.body_clip.SetBottom(h - self.edge);
        for r in &self.rings {
            let _ = r.geom.SetSize(v2((w - 2.0 * r.inset).max(0.0), (h - 2.0 * r.inset).max(0.0)));
        }
        let _ = self.radius;
    }

    /// Posición de la luz en coordenadas relativas (0..1) del vidrio.
    pub fn set_light(&self, u: f32, v: f32) {
        let _ = self.spec_brush.SetEllipseCenter(v2(u, v));
        let _ = self.glow_brush.SetEllipseCenter(v2(u, v));
    }
}
