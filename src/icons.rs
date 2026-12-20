//! Carga de íconos de 256 px y nombres en un hilo aparte (el shell puede ser lento).

use crate::config::IconGlass;
use crate::iconfx::{process_with, process_with_layers, LayerSet, Layers, Workspace};
use std::collections::HashSet;
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows_core::HSTRING;

pub const WM_APP_ICON: u32 = WM_APP + 2;
pub const ICON_PX: u32 = 256;
const IDLE_RELEASE: Duration = Duration::from_secs(20);
pub const ICON_WORKER_LIMIT: usize = 4;
const MAX_PENDING: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestPriority {
    Low,
    Ahead,
    Visible,
}

impl RequestPriority {
    fn rank(self) -> u8 {
        match self {
            Self::Low => 0,
            Self::Ahead => 1,
            Self::Visible => 2,
        }
    }
}

pub struct Request {
    pub key: String,
    pub candidates: Vec<String>,
    /// Imagen personalizada: se usa para el dibujo, no para el nombre.
    pub custom: Option<String>,
    pub fx: IconGlass,
    pub size: u32,
    pub layers: LayerSet,
    pub priority: RequestPriority,
    pub generation: u64,
}

impl Request {
    pub fn new(
        key: impl Into<String>,
        candidates: Vec<String>,
        custom: Option<String>,
        fx: IconGlass,
        size: u32,
        layers: LayerSet,
        priority: RequestPriority,
        generation: u64,
    ) -> Self {
        Self {
            key: key.into(),
            candidates,
            custom,
            fx,
            size: size.max(1),
            layers,
            priority,
            generation,
        }
    }
}

/// Cola pura con prioridad FIFO, cancelación generacional y dedupe hasta completar.
#[derive(Default)]
pub struct IconQueue {
    pending: Vec<(u64, Request)>,
    active: HashSet<String>,
    processing: HashSet<String>,
    next_order: u64,
    min_generation: u64,
}

impl IconQueue {
    pub fn enqueue(&mut self, request: Request) -> bool {
        if request.generation < self.min_generation
            || self.active.contains(&request.key)
            || self.pending.len() >= MAX_PENDING
        {
            return false;
        }
        let key = request.key.clone();
        self.active.insert(key);
        self.pending.push((self.next_order, request));
        self.next_order = self.next_order.wrapping_add(1);
        true
    }

    pub fn pop(&mut self) -> Option<Request> {
        let idx = self
            .pending
            .iter()
            .enumerate()
            .max_by(|(_, (oa, a)), (_, (ob, b))| {
                a.priority
                    .rank()
                    .cmp(&b.priority.rank())
                    .then_with(|| ob.cmp(oa))
            })
            .map(|(i, _)| i)?;
        let request = self.pending.swap_remove(idx).1;
        self.processing.insert(request.key.clone());
        Some(request)
    }

    pub fn finish(&mut self, key: &str) {
        self.active.remove(key);
        self.processing.remove(key);
    }

    /// Eleva el mínimo aceptado y descarta los trabajos aún no iniciados anteriores.
    pub fn cancel_below(&mut self, generation: u64) -> usize {
        self.min_generation = self.min_generation.max(generation);
        let before = self.pending.len();
        let mut removed_keys = Vec::new();
        self.pending.retain(|(_, request)| {
            let keep = request.generation >= self.min_generation;
            if !keep {
                removed_keys.push(request.key.clone());
            }
            keep
        });
        let removed = before - self.pending.len();
        for key in removed_keys {
            if !self.processing.contains(&key) {
                self.active.remove(&key);
            }
        }
        removed
    }
}

pub struct Loaded {
    pub key: String,
    pub layers: Option<Layers>,
    pub name: String,
}

pub struct IconLoader {
    queue: Arc<(Mutex<IconQueue>, Condvar)>,
    pub rx: Receiver<Loaded>,
}

impl IconLoader {
    pub fn new(hwnd: HWND) -> Self {
        // Backpressure cap keeps completed layer buffers bounded if UI pauses draining.
        let (res_tx, rx) = sync_channel::<Loaded>(ICON_WORKER_LIMIT);
        let queue = Arc::new((Mutex::new(IconQueue::default()), Condvar::new()));
        let cores = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(2);
        let workers = (cores / 2).clamp(1, ICON_WORKER_LIMIT);
        for worker_id in 0..workers {
            let queue = queue.clone();
            let res_tx = res_tx.clone();
            let hwnd_raw = hwnd.0 as isize;
            std::thread::Builder::new()
                .name(format!("icon-loader-{worker_id}"))
                .spawn(move || {
                    unsafe {
                        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    }
                    let hwnd = HWND(hwnd_raw as *mut _);
                    let mut ws = Workspace::default();
                    loop {
                        let r = {
                            let (lock, wake) = &*queue;
                            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
                            loop {
                                if let Some(r) = q.pop() {
                                    break Some(r);
                                }
                                let (next, timeout) = wake
                                    .wait_timeout(q, IDLE_RELEASE)
                                    .unwrap_or_else(|e| e.into_inner());
                                q = next;
                                if timeout.timed_out() {
                                    ws = Workspace::default();
                                }
                            }
                        };
                        let Some(r) = r else {
                            continue;
                        };
                        // Imagen propia: miniatura real (no el ícono del tipo de archivo).
                        let size = r.size.max(1) as usize;
                        let mut pixels = r.custom.as_deref().and_then(|c| {
                            load_thumb_at_size(c, size).or_else(|| load_icon_at_size(c, size))
                        });
                        let mut name = String::new();
                        for c in &r.candidates {
                            if pixels.is_some() {
                                name = crate::shell::display_name(c);
                                break;
                            }
                            if let Some(px) = load_icon_at_size(c, size) {
                                pixels = Some(px);
                                name = crate::shell::display_name(c);
                                break;
                            }
                        }
                        let layers = pixels.map(|px| {
                            if r.layers == LayerSet::ALL {
                                process_with(&mut ws, &px, size, &r.fx)
                            } else {
                                process_with_layers(&mut ws, &px, size, &r.fx, r.layers)
                            }
                        });
                        if name.is_empty() {
                            if let Some(c) = r.candidates.first() {
                                name = crate::shell::display_name(c);
                            }
                        }
                        if r.candidates
                            .first()
                            .is_some_and(|c| c == crate::dock::START_PATH)
                        {
                            name = "Inicio".into();
                        }
                        let key = r.key;
                        if res_tx
                            .send(Loaded {
                                key: key.clone(),
                                layers,
                                name,
                            })
                            .is_err()
                        {
                            queue
                                .0
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .finish(&key);
                            break;
                        }
                        queue
                            .0
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .finish(&key);
                        unsafe {
                            let _ = PostMessageW(Some(hwnd), WM_APP_ICON, WPARAM(0), LPARAM(0));
                        }
                    }
                })
                .expect("spawn icon loader");
        }
        Self { queue, rx }
    }

    pub fn request(
        &self,
        key: String,
        candidates: Vec<String>,
        custom: Option<String>,
        fx: IconGlass,
    ) {
        self.request_with_options(
            key,
            candidates,
            custom,
            fx,
            ICON_PX,
            LayerSet::ALL,
            RequestPriority::Visible,
            0,
        );
    }

    pub fn request_with_options(
        &self,
        key: String,
        candidates: Vec<String>,
        custom: Option<String>,
        fx: IconGlass,
        size: u32,
        layers: LayerSet,
        priority: RequestPriority,
        generation: u64,
    ) {
        let (lock, wake) = &*self.queue;
        if lock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .enqueue(Request::new(
                key, candidates, custom, fx, size, layers, priority, generation,
            ))
        {
            wake.notify_one();
        }
    }

    pub fn cancel_below(&self, generation: u64) -> usize {
        self.queue
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cancel_below(generation)
    }
}

/// Devuelve BGRA premultiplicado de ICON_PX × ICON_PX.
pub(crate) fn load_icon_at_size(path: &str, requested: usize) -> Option<Vec<u8>> {
    // "ruta#estado": el sufijo sólo sirve para forzar recarga (p. ej. papelera llena/vacía).
    let path = path.split('#').next().unwrap_or(path);
    if path == crate::dock::START_PATH {
        let px = if WINDOWS_LOGO.load(std::sync::atomic::Ordering::Relaxed) {
            start_logo()
        } else {
            glassdock_logo()
        };
        return Some(resize_pixels(&px, ICON_PX as usize, requested));
    }
    if path.starts_with("glassdock:") {
        let px = crate::glyphs::render(path)?;
        return Some(if requested == ICON_PX as usize {
            px
        } else {
            resize_pixels(&px, ICON_PX as usize, requested)
        });
    }
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let size = SIZE {
            cx: requested as i32,
            cy: requested as i32,
        };
        let hbm = factory
            .GetImage(size, SIIGBF_ICONONLY | SIIGBF_SCALEUP)
            .ok()?;
        let px = bitmap_pixels(hbm, requested);
        let _ = DeleteObject(hbm.into());
        let px = px?;
        // El caso común termina con este único GetImage. Solo se consulta 48 px
        // si la cobertura inicial ya sugiere un ícono minúsculo dentro del lienzo.
        let ratio =
            |p: &[u8]| p.chunks(4).filter(|c| c[3] > 128).count() as f32 / (p.len() / 4) as f32;
        if ratio(&px) >= 0.12 {
            return Some(px);
        }
        if requested <= 48 {
            return Some(px);
        }
        let small = factory
            .GetImage(SIZE { cx: 48, cy: 48 }, SIIGBF_ICONONLY)
            .ok()
            .and_then(|h| {
                let p = raw_pixels(h);
                let _ = DeleteObject(h.into());
                p
            });
        if let Some((sp, sw, sh)) = small {
            if ratio(&px) < ratio(&sp) * 0.4 {
                return Some(upscale(&sp, sw, sh, requested));
            }
        }
        Some(px)
    }
}

/// Miniatura de una imagen (.png/.jpg/…) escalada a ICON_PX conservando proporción.
pub(crate) fn load_thumb_at_size(path: &str, requested: usize) -> Option<Vec<u8>> {
    let lower = path.to_lowercase();
    if !["png", "jpg", "jpeg", "bmp", "gif", "webp", "svg"]
        .iter()
        .any(|e| lower.ends_with(e))
    {
        return None;
    }
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let size = SIZE {
            cx: requested as i32,
            cy: requested as i32,
        };
        let hbm = factory
            .GetImage(size, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY)
            .ok()?;
        let px = bitmap_pixels(hbm, requested);
        let _ = DeleteObject(hbm.into());
        px
    }
}

/// Píxeles BGRA premultiplicados tal cual vienen (sin centrar), con su tamaño.
unsafe fn raw_pixels(hbm: HBITMAP) -> Option<(Vec<u8>, usize, usize)> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(
            hbm.into(),
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as _),
        ) == 0
        {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(
            dc,
            hbm,
            0,
            h as u32,
            Some(px.as_mut_ptr() as _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        if lines == 0 {
            return None;
        }
        let straight = px
            .chunks(4)
            .any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);
        let has_alpha = px.chunks(4).any(|p| p[3] != 0);
        for p in px.chunks_mut(4) {
            if !has_alpha {
                p[3] = 255;
            } else if straight {
                let a = p[3] as u32;
                for c in &mut p[..3] {
                    *c = ((*c as u32 * a + 127) / 255) as u8;
                }
            }
        }
        Some((px, w as usize, h as usize))
    }
}

/// Escalado bilineal (premultiplicado) a n×n, dejando un margen como los íconos grandes.
fn upscale(src: &[u8], w: usize, h: usize, n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n * n * 4];
    let inner = (n as f32 * 0.86) as usize;
    let off = (n - inner) / 2;
    for y in 0..inner {
        for x in 0..inner {
            let fx = (x as f32 + 0.5) * w as f32 / inner as f32 - 0.5;
            let fy = (y as f32 + 0.5) * h as f32 / inner as f32 - 0.5;
            let (x0, y0) = (fx.floor().max(0.0) as usize, fy.floor().max(0.0) as usize);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (tx, ty) = (
                (fx - x0 as f32).clamp(0.0, 1.0),
                (fy - y0 as f32).clamp(0.0, 1.0),
            );
            for c in 0..4 {
                let g = |xx: usize, yy: usize| src[(yy * w + xx) * 4 + c] as f32;
                let v = g(x0, y0) * (1.0 - tx) * (1.0 - ty)
                    + g(x1, y0) * tx * (1.0 - ty)
                    + g(x0, y1) * (1.0 - tx) * ty
                    + g(x1, y1) * tx * ty;
                out[((y + off) * n + x + off) * 4 + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// Reescala BGRA premultiplicado ocupando todo el lienzo (para glifos/logo ya compuestos).
fn resize_pixels(src: &[u8], side: usize, n: usize) -> Vec<u8> {
    if side == n {
        return src.to_vec();
    }
    let mut out = vec![0u8; n * n * 4];
    if n == 0 || side == 0 {
        return out;
    }
    for y in 0..n {
        for x in 0..n {
            let fx = (x as f32 + 0.5) * side as f32 / n as f32 - 0.5;
            let fy = (y as f32 + 0.5) * side as f32 / n as f32 - 0.5;
            let (x0, y0) = (fx.floor().max(0.0) as usize, fy.floor().max(0.0) as usize);
            let (x1, y1) = ((x0 + 1).min(side - 1), (y0 + 1).min(side - 1));
            let (tx, ty) = (
                (fx - x0 as f32).clamp(0.0, 1.0),
                (fy - y0 as f32).clamp(0.0, 1.0),
            );
            for c in 0..4 {
                let get = |xx: usize, yy: usize| src[(yy * side + xx) * 4 + c] as f32;
                let v = get(x0, y0) * (1.0 - tx) * (1.0 - ty)
                    + get(x1, y0) * tx * (1.0 - ty)
                    + get(x0, y1) * (1.0 - tx) * ty
                    + get(x1, y1) * tx * ty;
                out[(y * n + x) * 4 + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

unsafe fn bitmap_pixels(hbm: HBITMAP, canvas: usize) -> Option<Vec<u8>> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(
            hbm.into(),
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as _),
        ) == 0
        {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut src = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(
            dc,
            hbm,
            0,
            h as u32,
            Some(src.as_mut_ptr() as _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        if lines == 0 {
            return None;
        }
        // Sin alpha → opaco. Si algún canal supera a alpha, no está premultiplicado.
        let has_alpha = src.chunks(4).any(|p| p[3] != 0);
        let straight = src
            .chunks(4)
            .any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);
        for p in src.chunks_mut(4) {
            if !has_alpha {
                p[3] = 255;
            } else if straight {
                let a = p[3] as u32;
                for c in &mut p[..3] {
                    *c = ((*c as u32 * a + 127) / 255) as u8;
                }
            }
        }
        // Centrar en un lienzo ICON_PX si el shell devolvió otro tamaño.
        let n = canvas as i32;
        if w == n && h == n {
            return Some(src);
        }
        let mut out = vec![0u8; (n * n * 4) as usize];
        let (ox, oy) = ((n - w) / 2, (n - h) / 2);
        for y in 0..h.min(n) {
            for x in 0..w.min(n) {
                let (dx, dy) = (x + ox.max(0), y + oy.max(0));
                if dx < n && dy < n {
                    let s = ((y * w + x) * 4) as usize;
                    let d = ((dy * n + dx) * 4) as usize;
                    out[d..d + 4].copy_from_slice(&src[s..s + 4]);
                }
            }
        }
        Some(out)
    }
}

/// Botón Inicio con el logo de Windows en lugar del propio (config `start_logo = "windows"`).
pub static WINDOWS_LOGO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Logo propio de GlassDock: grilla 3×3 de burbujas con gradiente aqua → violeta
/// (se lee como "todas las apps"), 256 px. Después pasa por el vidrio de `iconfx`.
fn glassdock_logo() -> Vec<u8> {
    let n = ICON_PX as i32;
    let mut out = vec![0u8; (n * n * 4) as usize];
    let (m, gap) = (46.0f32, 14.0f32);
    let d = (n as f32 - 2.0 * m - 2.0 * gap) / 3.0;
    let r = d / 2.0;
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut cov = 0f32;
            for cy in 0..3 {
                for cx in 0..3 {
                    let ccx = m + r + cx as f32 * (d + gap);
                    let ccy = m + r + cy as f32 * (d + gap);
                    let dist = ((fx - ccx).powi(2) + (fy - ccy).powi(2)).sqrt() - r;
                    cov = cov.max((0.5 - dist).clamp(0.0, 1.0));
                }
            }
            if cov > 0.0 {
                // Diagonal: aqua (arriba-izq.) → violeta (abajo-der.).
                let t = ((fx + fy) / (2.0 * n as f32)).clamp(0.0, 1.0);
                let (r8, g8, b8) = (60.0 + 90.0 * t, 225.0 - 140.0 * t, 215.0 + 40.0 * t);
                let i = ((y * n + x) * 4) as usize;
                out[i] = (b8 * cov) as u8;
                out[i + 1] = (g8 * cov) as u8;
                out[i + 2] = (r8 * cov) as u8;
                out[i + 3] = (255.0 * cov) as u8;
            }
        }
    }
    out
}

/// Logo de Windows (4 cuadrados con esquinas suaves y un gradiente azul), 256 px.
fn start_logo() -> Vec<u8> {
    let n = ICON_PX as i32;
    let mut out = vec![0u8; (n * n * 4) as usize];
    let (m, gap, r) = (40.0f32, 10.0f32, 10.0f32);
    let cell = (n as f32 - 2.0 * m - gap) / 2.0;
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut cov = 0f32;
            for (cx, cy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let x0 = m + cx * (cell + gap);
                let y0 = m + cy * (cell + gap);
                // distancia con signo a un rectángulo redondeado
                let qx = (fx - (x0 + cell / 2.0)).abs() - (cell / 2.0 - r);
                let qy = (fy - (y0 + cell / 2.0)).abs() - (cell / 2.0 - r);
                let d =
                    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
                cov = cov.max((0.5 - d).clamp(0.0, 1.0));
            }
            if cov > 0.0 {
                let t = (fx + fy) / (2.0 * n as f32);
                let (r8, g8, b8) = (
                    0.0 + 40.0 * (1.0 - t),
                    120.0 + 90.0 * (1.0 - t),
                    215.0 + 40.0 * (1.0 - t),
                );
                let i = ((y * n + x) * 4) as usize;
                out[i] = (b8 * cov) as u8;
                out[i + 1] = (g8 * cov) as u8;
                out[i + 2] = (r8 * cov) as u8;
                out[i + 3] = (255.0 * cov) as u8;
            }
        }
    }
    out
}
