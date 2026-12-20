//! Estado del sistema para los docklets: batería y volumen.

use std::cell::RefCell;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

/// (nivel 0..100, cargando). None si el equipo no tiene batería.
pub fn battery() -> Option<(u32, bool)> {
    let mut st = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut st).ok()? };
    if st.BatteryFlag & 128 != 0 || st.BatteryLifePercent == 255 {
        return None;
    }
    Some((st.BatteryLifePercent as u32, st.ACLineStatus == 1))
}

thread_local! {
    static ENDPOINT: RefCell<Option<IAudioEndpointVolume>> = const { RefCell::new(None) };
}

fn endpoint() -> Option<IAudioEndpointVolume> {
    ENDPOINT.with(|e| {
        if e.borrow().is_none() {
            let ep = unsafe {
                let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).ok()?;
                let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
                dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
            };
            *e.borrow_mut() = ep;
        }
        e.borrow().clone()
    })
}

/// (nivel 0..100, silenciado).
pub fn volume() -> Option<(u32, bool)> {
    let ep = endpoint()?;
    unsafe {
        let v = ep.GetMasterVolumeLevelScalar().ok()?;
        let m = ep.GetMute().ok()?.as_bool();
        Some(((v * 100.0).round() as u32, m))
    }
}

pub fn change_volume(delta: f32) {
    if let Some(ep) = endpoint() {
        unsafe {
            if let Ok(v) = ep.GetMasterVolumeLevelScalar() {
                let _ = ep.SetMasterVolumeLevelScalar((v + delta).clamp(0.0, 1.0), std::ptr::null());
                let _ = ep.SetMute(false, std::ptr::null());
            }
        }
    }
}

pub fn toggle_mute() {
    if let Some(ep) = endpoint() {
        unsafe {
            if let Ok(m) = ep.GetMute() {
                let _ = ep.SetMute(!m.as_bool(), std::ptr::null());
            }
        }
    }
}
