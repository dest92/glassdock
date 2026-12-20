//! Reproducción actual del sistema (música/video) para el docklet de media.
//! Un hilo MTA consulta la sesión de Windows cada 1,5 s y ejecuta los comandos.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;
use windows::Media::Control::{GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_APP_MEDIA: u32 = WM_APP + 6;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub active: bool,
}

pub enum Cmd {
    PlayPause,
    Next,
    Prev,
}

pub struct Media {
    tx: Sender<Cmd>,
    pub rx: Receiver<NowPlaying>,
}

fn current(mgr: &Manager) -> NowPlaying {
    let Ok(session) = mgr.GetCurrentSession() else { return NowPlaying::default() };
    let playing = session.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).map(|s| s == Status::Playing).unwrap_or(false);
    let (title, artist) = session
        .TryGetMediaPropertiesAsync()
        .and_then(|op| op.join())
        .map(|p| (p.Title().map(|s| s.to_string()).unwrap_or_default(), p.Artist().map(|s| s.to_string()).unwrap_or_default()))
        .unwrap_or_default();
    NowPlaying { title, artist, playing, active: true }
}

impl Media {
    pub fn start(hwnd: HWND) -> Media {
        let (tx, cmds) = channel::<Cmd>();
        let (out, rx) = channel::<NowPlaying>();
        let raw = hwnd.0 as isize;
        std::thread::Builder::new()
            .name("media".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                let Ok(mgr) = Manager::RequestAsync().and_then(|op| op.join()) else { return };
                let mut last = NowPlaying { title: "\u{0}".into(), ..Default::default() };
                loop {
                    match cmds.recv_timeout(Duration::from_millis(1500)) {
                        Ok(c) => {
                            if let Ok(s) = mgr.GetCurrentSession() {
                                let _ = match c {
                                    Cmd::PlayPause => s.TryTogglePlayPauseAsync().and_then(|o| o.join()),
                                    Cmd::Next => s.TrySkipNextAsync().and_then(|o| o.join()),
                                    Cmd::Prev => s.TrySkipPreviousAsync().and_then(|o| o.join()),
                                };
                            }
                            std::thread::sleep(Duration::from_millis(250));
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    let now = current(&mgr);
                    if now != last {
                        last = now.clone();
                        if out.send(now).is_err() {
                            return;
                        }
                        unsafe {
                            let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_APP_MEDIA, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            })
            .expect("spawn media");
        Media { tx, rx }
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}
