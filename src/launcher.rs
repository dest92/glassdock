//! Lanzamiento rápido de apps en un hilo propio (la UI nunca se bloquea).
//!
//! Cada anclaje se resuelve una sola vez a un `LaunchSpec`:
//!  - `.exe` / `.lnk` con target → `CreateProcessW` directo (sin buscar asociaciones)
//!  - apps empaquetadas (AUMID)  → `IApplicationActivationManager` (nativo, da el PID)
//!  - resto                      → `ShellExecuteExW`
//! Además precalienta en la caché de disco el ejecutable de la app bajo el mouse.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, PostMessageW, WM_APP};
use windows_core::{HSTRING, Interface, PCWSTR, PWSTR};

pub const WM_APP_LAUNCHED: u32 = WM_APP + 5;

#[derive(Clone, Debug)]
pub enum LaunchSpec {
    Exe { exe: String, args: String, dir: String },
    Aumid(String),
    Shell(String),
}

fn wide_str(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())])
}

fn parent_dir(p: &str) -> String {
    std::path::Path::new(p).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Resuelve una ruta anclada a la forma más rápida de lanzarla.
pub fn resolve(path: &str) -> LaunchSpec {
    let lower = path.to_lowercase();
    if lower.starts_with(&crate::shell::APPS_FOLDER.to_lowercase()) {
        return LaunchSpec::Aumid(path[crate::shell::APPS_FOLDER.len()..].to_string());
    }
    if lower.ends_with(".exe") && std::path::Path::new(path).exists() {
        return LaunchSpec::Exe { exe: path.to_string(), args: String::new(), dir: parent_dir(path) };
    }
    if lower.ends_with(".lnk") {
        if let Some(spec) = unsafe { resolve_lnk(path) } {
            return spec;
        }
    }
    LaunchSpec::Shell(path.to_string())
}

unsafe fn resolve_lnk(path: &str) -> Option<LaunchSpec> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let mut exe = [0u16; 1024];
        let mut args = [0u16; 2048];
        let mut dir = [0u16; 1024];
        link.GetPath(&mut exe, std::ptr::null_mut(), 0).ok()?;
        let _ = link.GetArguments(&mut args);
        let _ = link.GetWorkingDirectory(&mut dir);
        let exe = wide_str(&exe);
        if !exe.to_lowercase().ends_with(".exe") || !std::path::Path::new(&exe).exists() {
            return None;
        }
        let mut dir = wide_str(&dir);
        if dir.is_empty() {
            dir = parent_dir(&exe);
        }
        Some(LaunchSpec::Exe { exe, args: wide_str(&args), dir })
    }
}

enum Job {
    Launch { key: String, spec: LaunchSpec },
    Prefetch(String),
}

pub struct Launcher {
    tx: Sender<Job>,
    pub rx: Receiver<(String, u32)>,
    prefetched: HashSet<String>,
}

impl Launcher {
    pub fn new(hwnd: HWND) -> Self {
        let (tx, jobs) = channel::<Job>();
        let (done_tx, rx) = channel::<(String, u32)>();
        let (prefetch_tx, prefetch_rx) = channel::<String>();
        let raw = hwnd.0 as isize;
        std::thread::Builder::new()
            .name("launcher".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                }
                while let Ok(job) = jobs.recv() {
                    match job {
                        Job::Launch { key, spec } => {
                            let pid = launch(&spec);
                            let _ = done_tx.send((key, pid));
                            unsafe {
                                let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_APP_LAUNCHED, WPARAM(0), LPARAM(0));
                            }
                        }
                        Job::Prefetch(p) => {
                            let _ = prefetch_tx.send(p);
                        }
                    }
                }
            })
            .expect("spawn launcher");
        // Precalentado con prioridad de E/S de fondo: no compite con nada.
        std::thread::Builder::new()
            .name("prefetch".into())
            .spawn(move || {
                unsafe {
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
                }
                while let Ok(exe) = prefetch_rx.recv() {
                    prefetch(&exe);
                }
            })
            .expect("spawn prefetch");
        Self { tx, rx, prefetched: HashSet::new() }
    }

    pub fn launch(&self, key: String, spec: LaunchSpec) {
        let _ = self.tx.send(Job::Launch { key, spec });
    }

    /// Carga en la caché de disco el exe y sus DLLs locales (una vez por sesión).
    pub fn prefetch(&mut self, spec: &LaunchSpec) {
        if let LaunchSpec::Exe { exe, .. } = spec {
            if self.prefetched.insert(exe.to_lowercase()) {
                let _ = self.tx.send(Job::Prefetch(exe.clone()));
            }
        }
    }
}

/// Devuelve el PID lanzado (0 si no se conoce).
fn launch(spec: &LaunchSpec) -> u32 {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    match spec {
        LaunchSpec::Exe { exe, args, dir } => create_process(exe, args, dir).unwrap_or_else(|| {
            crate::shell::launch(exe, if args.is_empty() { None } else { Some(args) });
            0
        }),
        LaunchSpec::Aumid(a) => activate_aumid(a).unwrap_or_else(|| {
            crate::shell::launch(&format!("{}{}", crate::shell::APPS_FOLDER, a), None);
            0
        }),
        LaunchSpec::Shell(p) => {
            crate::shell::launch(p, None);
            0
        }
    }
}

fn create_process(exe: &str, args: &str, dir: &str) -> Option<u32> {
    let cmd = if args.is_empty() { format!("\"{exe}\"") } else { format!("\"{exe}\" {args}") };
    let mut cmd: Vec<u16> = cmd.encode_utf16().chain([0]).collect();
    let dir_h = HSTRING::from(dir);
    let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut pi = PROCESS_INFORMATION::default();
    unsafe {
        // Si pide elevación (ERROR_ELEVATION_REQUIRED) cae a ShellExecute, que muestra UAC.
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_DEFAULT_ERROR_MODE | CREATE_UNICODE_ENVIRONMENT,
            None,
            if dir.is_empty() { PCWSTR::null() } else { PCWSTR(dir_h.as_ptr()) },
            &si,
            &mut pi,
        )
        .ok()?;
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    Some(pi.dwProcessId)
}

fn activate_aumid(aumid: &str) -> Option<u32> {
    unsafe {
        let mgr: IApplicationActivationManager = CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER).ok()?;
        mgr.ActivateApplication(&HSTRING::from(aumid), PCWSTR::null(), AO_NOERRORUI).ok()
    }
}

fn prefetch(exe: &str) {
    use std::io::Read;
    const BUDGET: u64 = 32 * 1024 * 1024;
    let mut files = vec![std::path::PathBuf::from(exe)];
    if let Some(dir) = std::path::Path::new(exe).parent() {
        if let Ok(rd) = std::fs::read_dir(dir) {
            files.extend(rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dll"))));
        }
    }
    let mut spent = 0u64;
    let mut buf = vec![0u8; 1 << 20];
    for f in files {
        let Ok(meta) = std::fs::metadata(&f) else { continue };
        if spent + meta.len() > BUDGET {
            continue;
        }
        spent += meta.len();
        if let Ok(mut file) = std::fs::File::open(&f) {
            while matches!(file.read(&mut buf), Ok(n) if n > 0) {}
        }
    }
}
