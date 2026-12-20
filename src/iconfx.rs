//! Convierte cualquier ícono en "vidrio líquido" usando su propia silueta.
//!
//! La transparencia del ícono se trata como un mapa de alturas: desenfocada da
//! una superficie redondeada cuyos normales se iluminan (bisel + especular).
//! Encima va un gloss elíptico estilo Frutiger Aero y debajo una sombra suave.
//! Todo se calcula una vez por ícono, en el hilo de carga.

use crate::config::IconGlass;
use std::ops::{BitOr, BitOrAssign};

/// Conjunto compacto de capas que deben generarse para un ícono.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LayerSet(u8);

impl LayerSet {
    pub const NONE: Self = Self(0);
    pub const MASK: Self = Self(1);
    pub const COLOR: Self = Self(2);
    pub const SHINE: Self = Self(4);
    pub const SHADOW: Self = Self(8);
    pub const ALL: Self = Self(15);

    pub const fn contains(self, layer: Self) -> bool {
        self.0 & layer.0 == layer.0
    }
}

impl BitOr for LayerSet {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for LayerSet {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// Capas BGRA premultiplicadas, todas de N × N.
pub struct Layers {
    /// Silueta (blanco × alpha) para recortar el vidrio desenfocado.
    pub mask: Vec<u8>,
    /// Colores del ícono, saturados y translúcidos.
    pub color: Vec<u8>,
    /// Bisel, especular y gloss (blanco) + sombreado interno (negro).
    pub shine: Vec<u8>,
    /// Sombra suave desplazada hacia abajo.
    pub shadow: Vec<u8>,
}

/// Buffers temporales reutilizables entre íconos (evita ~1 MB de asignaciones
/// por carga). El dueño es el hilo de carga; se descarta al quedar ocioso.
#[derive(Default)]
pub struct Workspace {
    alpha: Vec<f32>,
    height: Vec<f32>,
    shadow: Vec<f32>,
    tmp: Vec<f32>,
}

/// Desenfoque en `out` usando `tmp` como intermedio.
fn box_blur(src: &[f32], n: usize, r: usize, out: &mut Vec<f32>, tmp: &mut Vec<f32>) {
    out.clear();
    out.extend_from_slice(src);
    if r == 0 {
        return;
    }
    let (a, b) = (out, tmp);
    b.clear();
    b.resize(src.len(), 0f32);
    let norm = 1.0 / (2 * r + 1) as f32;
    // Tres pasadas de caja ≈ gaussiana.
    for _ in 0..3 {
        for y in 0..n {
            let row = &a[y * n..(y + 1) * n];
            let mut acc = 0f32;
            for i in 0..=2 * r {
                acc += row[i.saturating_sub(r).min(n - 1)];
            }
            for x in 0..n {
                b[y * n + x] = acc * norm;
                let add = row[(x + r + 1).min(n - 1)];
                let sub = row[x.saturating_sub(r)];
                acc += add - sub;
            }
        }
        for x in 0..n {
            let mut acc = 0f32;
            for i in 0..=2 * r {
                acc += b[i.saturating_sub(r).min(n - 1) * n + x];
            }
            for y in 0..n {
                a[y * n + x] = acc * norm;
                let add = b[(y + r + 1).min(n - 1) * n + x];
                let sub = b[y.saturating_sub(r) * n + x];
                acc += add - sub;
            }
        }
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn norm3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / l, v[1] / l, v[2] / l]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(test)]
pub fn process(px: &[u8], n: usize, p: &IconGlass) -> Layers {
    process_with(&mut Workspace::default(), px, n, p)
}

pub fn process_with(ws: &mut Workspace, px: &[u8], n: usize, p: &IconGlass) -> Layers {
    process_with_layers(ws, px, n, p, LayerSet::ALL)
}

pub fn process_with_layers(
    ws: &mut Workspace,
    px: &[u8],
    n: usize,
    p: &IconGlass,
    layers: LayerSet,
) -> Layers {
    if n == 0 || px.len() < n * n * 4 {
        return Layers {
            mask: Vec::new(),
            color: Vec::new(),
            shine: Vec::new(),
            shadow: Vec::new(),
        };
    }
    let len = n * n;
    let Workspace {
        alpha,
        height,
        shadow: shadow_a,
        tmp,
    } = ws;
    alpha.clear();
    alpha.extend(px.chunks(4).take(len).map(|c| c[3] as f32 / 255.0));
    let (alpha, height, shadow_a) = (&*alpha, height, shadow_a);
    let k = n as f32 / 256.0;

    // Superficie: alpha desenfocado como alturas.
    if layers.contains(LayerSet::SHINE) {
        let bw = (p.bevel_width * k).round().max(1.0) as usize;
        box_blur(alpha, n, (bw / 2).max(1), height, tmp);
    }
    let height = &*height;
    let depth = p.bevel_width * 2.2;

    let th = p.light_angle.to_radians();
    let light = norm3([th.cos() * 0.8, th.sin() * 0.8, 0.6]);
    let back = norm3([-light[0], -light[1], light[2]]);
    let half = norm3([light[0], light[1], light[2] + 1.0]);
    let half2 = norm3([back[0], back[1], back[2] + 1.0]);
    let shin = p.shininess.max(1.0);
    let flat_spec = half[2].powf(shin);
    let flat_spec2 = half2[2].powf(shin);

    // Caja de la silueta para ubicar el gloss.
    let (mut x0, mut y0, mut x1, mut y1) = (0, 0, n - 1, n - 1);
    if layers.contains(LayerSet::SHINE) {
        (x0, y0, x1, y1) = (n, n, 0, 0);
        for y in 0..n {
            for x in 0..n {
                if alpha[y * n + x] > 0.1 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        if x1 < x0 {
            (x0, y0, x1, y1) = (0, 0, n - 1, n - 1);
        }
    }
    let (bwid, bhei) = ((x1 - x0) as f32, (y1 - y0) as f32);
    let gh = (p.gloss_height * bhei).max(1.0);
    let (rx, ry) = (bwid * 0.78, bhei * 0.95);
    let (gcx, gcy) = ((x0 + x1) as f32 / 2.0, y0 as f32 + gh - ry);

    if layers.contains(LayerSet::SHADOW) {
        box_blur(alpha, n, (5.0 * k).round() as usize, shadow_a, tmp);
    }
    let shadow_a = &*shadow_a;
    let shadow_dy = (4.0 * k).round() as usize;

    let mut mask = if layers.contains(LayerSet::MASK) {
        vec![0u8; len * 4]
    } else {
        Vec::new()
    };
    let mut color = if layers.contains(LayerSet::COLOR) {
        vec![0u8; len * 4]
    } else {
        Vec::new()
    };
    let mut shine = if layers.contains(LayerSet::SHINE) {
        vec![0u8; len * 4]
    } else {
        Vec::new()
    };
    let mut shadow = if layers.contains(LayerSet::SHADOW) {
        vec![0u8; len * 4]
    } else {
        Vec::new()
    };

    for y in 0..n {
        for x in 0..n {
            let i = y * n + x;
            let a = alpha[i];

            // Sombra (desplazada)
            if layers.contains(LayerSet::SHADOW) && y >= shadow_dy {
                let sa = shadow_a[(y - shadow_dy) * n + x] * p.shadow;
                shadow[i * 4 + 3] = (sa * 255.0) as u8;
            }
            if a <= 0.0 {
                continue;
            }
            let a8 = (a * 255.0).round() as u8;
            if layers.contains(LayerSet::MASK) {
                mask[i * 4..i * 4 + 4].copy_from_slice(&[a8, a8, a8, a8]);
            }

            // Color: sin premultiplicar → saturar → opacidad → premultiplicar.
            if layers.contains(LayerSet::COLOR) {
                let (b, g, r) = (
                    px[i * 4] as f32 / 255.0 / a,
                    px[i * 4 + 1] as f32 / 255.0 / a,
                    px[i * 4 + 2] as f32 / 255.0 / a,
                );
                let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let sat = |c: f32| (l + (c - l) * p.saturation).clamp(0.0, 1.0);
                let ca = a * p.color_opacity;
                color[i * 4] = (sat(b) * ca * 255.0) as u8;
                color[i * 4 + 1] = (sat(g) * ca * 255.0) as u8;
                color[i * 4 + 2] = (sat(r) * ca * 255.0) as u8;
                color[i * 4 + 3] = (ca * 255.0) as u8;
            }

            if !layers.contains(LayerSet::SHINE) {
                continue;
            }

            // Normales de la superficie.
            let hx = |xx: usize| height[y * n + xx.min(n - 1)];
            let hy = |yy: usize| height[yy.min(n - 1) * n + x];
            let gx = (hx(x + 1) - hx(x.saturating_sub(1))) * 0.5;
            let gy = (hy(y + 1) - hy(y.saturating_sub(1))) * 0.5;
            let nrm = norm3([-gx * depth, -gy * depth, 1.0]);
            let diffuse = dot(nrm, light) - light[2];
            let spec = (dot(nrm, half).max(0.0).powf(shin) - flat_spec).max(0.0);
            let spec2 = (dot(nrm, half2).max(0.0).powf(shin) - flat_spec2).max(0.0);

            // Gloss elíptico en la mitad superior, lejos del borde.
            let ex = (x as f32 - gcx) / rx;
            let ey = (y as f32 - gcy) / ry;
            let inside = 1.0 - smoothstep(0.92, 1.0, ex * ex + ey * ey);
            let fade = (1.0 - ((y as f32 - y0 as f32) / gh).clamp(0.0, 1.0)).powf(1.4);
            let gloss = p.gloss * inside * (0.35 + 0.65 * fade) * smoothstep(0.55, 0.95, height[i]);

            let hi = ((diffuse.max(0.0) * p.bevel * 1.6)
                + spec * p.specular
                + spec2 * p.specular * 0.45
                + gloss)
                .clamp(0.0, 1.0)
                * a;
            let sh = ((-diffuse).max(0.0) * p.bevel * 1.1).clamp(0.0, 0.8) * a;
            let oa = hi + sh * (1.0 - hi);
            let hv = (hi * 255.0) as u8;
            shine[i * 4..i * 4 + 4].copy_from_slice(&[hv, hv, hv, (oa * 255.0) as u8]);
        }
    }
    Layers {
        mask,
        color,
        shine,
        shadow,
    }
}
