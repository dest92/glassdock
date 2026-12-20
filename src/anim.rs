//! Resortes físicos y reloj de frames sincronizado con el compositor.
//!
//! El reloj sólo corre mientras alguien pidió frames: en reposo el hilo queda
//! bloqueado en un evento y el proceso consume 0% de CPU.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Sin animaciones (config o "reducir movimiento" de Windows): los resortes saltan.
pub static REDUCED_MOTION: AtomicBool = AtomicBool::new(false);
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::DirectComposition::DCompositionWaitForCompositorClock;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
    /// Frecuencia angular (rad/s): más alto = más rápido.
    pub stiffness: f32,
    /// 1.0 = crítico, < 1 rebota.
    pub damping: f32,
}

impl Spring {
    pub const fn new(value: f32, stiffness: f32, damping: f32) -> Self {
        Self { value, target: value, velocity: 0.0, stiffness, damping }
    }

    /// Avanza la simulación; devuelve `true` si sigue en movimiento.
    pub fn step(&mut self, dt: f32) -> bool {
        if self.settled() || REDUCED_MOTION.load(Ordering::Relaxed) {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        // Euler semi-implícito con sub-pasos para estabilidad a cualquier fps.
        let steps = ((dt / 0.004).ceil() as usize).clamp(1, 16);
        let h = dt / steps as f32;
        let w = self.stiffness;
        for _ in 0..steps {
            let accel = -w * w * (self.value - self.target) - 2.0 * self.damping * w * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
        }
        true
    }

    pub fn settled(&self) -> bool {
        let scale = self.target.abs().max(1.0);
        (self.value - self.target).abs() < 0.0015 * scale && self.velocity.abs() < 0.01 * scale
    }

    pub fn snap(&mut self, v: f32) {
        self.value = v;
        self.target = v;
        self.velocity = 0.0;
    }
}

pub const WM_APP_FRAME: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

/// Hilo que espera al reloj del compositor (vsync de DWM) y avisa a la UI.
pub struct FrameClock {
    wake: HANDLE,
    running: Arc<AtomicBool>,
    /// Hay un WM_APP_FRAME en la cola sin procesar: no inundar la UI.
    pending: Arc<AtomicBool>,
}

impl FrameClock {
    pub fn new(hwnd: HWND) -> Self {
        let wake = unsafe { CreateEventW(None, false, false, None).expect("CreateEvent") };
        let running = Arc::new(AtomicBool::new(false));
        let pending = Arc::new(AtomicBool::new(false));
        let (r, p) = (running.clone(), pending.clone());
        let hwnd_raw = hwnd.0 as isize;
        let wake_raw = wake.0 as isize;
        std::thread::Builder::new()
            .name("frame-clock".into())
            .spawn(move || {
                let hwnd = HWND(hwnd_raw as *mut _);
                let wake = HANDLE(wake_raw as *mut _);
                loop {
                    if !r.load(Ordering::Acquire) {
                        unsafe { WaitForSingleObject(wake, INFINITE) };
                        continue;
                    }
                    unsafe { DCompositionWaitForCompositorClock(None, 100) };
                    if !p.swap(true, Ordering::AcqRel) {
                        unsafe {
                            let _ = PostMessageW(Some(hwnd), WM_APP_FRAME, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            })
            .expect("spawn frame clock");
        Self { wake, running, pending }
    }

    /// Pide frames hasta que se llame a `stop`.
    pub fn start(&self) {
        if !self.running.swap(true, Ordering::AcqRel) {
            unsafe {
                let _ = SetEvent(self.wake);
            }
        }
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Release);
    }

    /// Llamar al procesar WM_APP_FRAME.
    pub fn ack(&self) {
        self.pending.store(false, Ordering::Release);
    }
}
