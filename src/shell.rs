//! Utilidades del shell de Windows: identidad de apps, lanzar, activar ventanas.

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{GUID, HSTRING, Interface, PCWSTR, PWSTR, w};

pub const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };

pub const APPS_FOLDER: &str = "shell:AppsFolder\\";

/// Identidad de una app para agrupar ventanas y anclajes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppId {
    /// AppUserModelID en minúsculas.
    pub aumid: Option<String>,
    /// Ruta del ejecutable en minúsculas.
    pub exe: Option<String>,
}

fn nonempty(s: String) -> Option<String> {
    let t = s.trim();
    if t.is_empty() { None } else { Some(t.to_string()) }
}

fn store_aumid(store: &IPropertyStore) -> Option<String> {
    unsafe {
        let mut pv = store.GetValue(&PKEY_APP_USER_MODEL_ID).ok()?;
        let s = PropVariantToStringAlloc(&pv).ok().map(|p| {
            let r = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            r
        });
        let _ = PropVariantClear(&mut pv);
        s.and_then(nonempty)
    }
}

/// Resuelve un anclaje (ruta configurada) a su identidad.
pub fn resolve_pin(path: &str) -> AppId {
    let lower = path.to_lowercase();
    if lower.starts_with(&APPS_FOLDER.to_lowercase()) {
        return AppId { aumid: Some(lower[APPS_FOLDER.len()..].to_string()), exe: None };
    }
    if lower.ends_with(".lnk") {
        return unsafe { resolve_lnk(path) }.unwrap_or_default();
    }
    if lower.ends_with(".exe") {
        return AppId { aumid: None, exe: Some(lower) };
    }
    AppId::default()
}

unsafe fn resolve_lnk(path: &str) -> Option<AppId> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        let mut exe = None;
        if link.GetPath(&mut buf, std::ptr::null_mut(), 0).is_ok() {
            let s = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
            if s.to_lowercase().ends_with(".exe") {
                exe = Some(s.to_lowercase());
            }
        }
        let aumid = link.cast::<IPropertyStore>().ok().and_then(|s| store_aumid(&s)).map(|s| s.to_lowercase());
        Some(AppId { aumid, exe })
    }
}

/// ¿Es una ventana "de aplicación" (las que muestra Alt+Tab)?
pub fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        let appwin = ex.contains(WS_EX_APPWINDOW);
        if !appwin {
            if ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE) {
                return false;
            }
            if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
                if !owner.is_invalid() {
                    return false;
                }
            }
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        if cloaked != 0 {
            return false;
        }
        if GetWindowTextLengthW(hwnd) == 0 {
            return false;
        }
        let class = class_name(hwnd);
        !matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow" | "GlassDock" | "GlassDockPreview" | "GlassDockSettings" | "GlassDockLaunchpad" | "GlassDockMenu" | "GlassDockStack")
    }
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn process_exe(pid: u32) -> (Option<String>, Option<String>) {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return (None, None);
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let exe = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .ok()
            .map(|_| String::from_utf16_lossy(&buf[..len as usize]).to_lowercase());
        let mut abuf = [0u16; 256];
        let mut alen = abuf.len() as u32;
        let aumid = if GetApplicationUserModelId(h, &mut alen, Some(PWSTR(abuf.as_mut_ptr()))) == ERROR_SUCCESS {
            nonempty(String::from_utf16_lossy(&abuf[..alen.saturating_sub(1) as usize])).map(|s| s.to_lowercase())
        } else {
            None
        };
        let _ = CloseHandle(h);
        (exe, aumid)
    }
}

/// Identidad de la app dueña de una ventana.
pub fn window_app(hwnd: HWND) -> AppId {
    unsafe {
        let explicit = SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd).ok().and_then(|s| store_aumid(&s)).map(|s| s.to_lowercase());
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        // Las apps UWP viven dentro de ApplicationFrameHost: buscar la CoreWindow hija.
        if class_name(hwnd) == "ApplicationFrameWindow" {
            let mut child_pid = pid;
            let mut child = FindWindowExW(Some(hwnd), None, w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()).unwrap_or_default();
            while !child.is_invalid() {
                let mut p = 0u32;
                GetWindowThreadProcessId(child, Some(&mut p));
                if p != pid {
                    child_pid = p;
                    break;
                }
                child = FindWindowExW(Some(hwnd), Some(child), w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()).unwrap_or_default();
            }
            pid = child_pid;
        }
        let (exe, pkg_aumid) = process_exe(pid);
        AppId { aumid: explicit.or(pkg_aumid), exe }
    }
}

/// Nombre legible: FileDescription del .exe, o nombre del shell.
pub fn display_name(path: &str) -> String {
    let lower = path.to_lowercase();
    if lower.ends_with(".exe") {
        if let Some(n) = version_description(path) {
            return n;
        }
    }
    unsafe {
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(path), None) {
            if let Ok(p) = item.GetDisplayName(SIGDN_NORMALDISPLAY) {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                if !s.is_empty() {
                    return s.trim_end_matches(".exe").to_string();
                }
            }
        }
    }
    std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string())
}

fn version_description(path: &str) -> Option<String> {
    unsafe {
        let p = HSTRING::from(path);
        let size = GetFileVersionInfoSizeW(&p, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&p, None, size, data.as_mut_ptr() as _).ok()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let mut langs = vec![(0x0409u16, 0x04b0u16)];
        if VerQueryValueW(data.as_ptr() as _, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() && len >= 4 {
            let pairs = std::slice::from_raw_parts(ptr as *const u16, (len / 2) as usize);
            langs = pairs.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0], c[1])).chain(langs).collect();
        }
        for (lang, cp) in langs {
            let q = HSTRING::from(format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription"));
            if VerQueryValueW(data.as_ptr() as _, &q, &mut ptr, &mut len).as_bool() && len > 1 {
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16, len as usize - 1));
                if let Some(s) = nonempty(s) {
                    return Some(s);
                }
            }
        }
        None
    }
}

pub fn launch(path: &str, args: Option<&str>) {
    unsafe {
        let file = HSTRING::from(path);
        let params = args.map(HSTRING::from);
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_ASYNCOK,
            lpVerb: w!("open"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: params.as_ref().map(|p| PCWSTR(p.as_ptr())).unwrap_or(PCWSTR::null()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let _ = ShellExecuteExW(&mut sei);
    }
}

pub fn open_location(path: &str) {
    if path.to_lowercase().starts_with(&APPS_FOLDER.to_lowercase()) {
        launch("shell:AppsFolder", None);
    } else {
        launch("explorer.exe", Some(&format!("/select,\"{path}\"")));
    }
}

pub fn activate(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0));
        }
        crate::zorder::bring_to_front(hwnd);
    }
}

pub fn minimize(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
    }
}

pub fn close(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Ventana raíz (sin dueño) de la que está en primer plano.
pub fn foreground_root() -> HWND {
    unsafe {
        let fg = GetForegroundWindow();
        let r = GetAncestor(fg, GA_ROOTOWNER);
        if r.is_invalid() { fg } else { r }
    }
}

/// Simula una combinación de teclas (p. ej. Win, Win+X).
pub fn send_keys(keys: &[VIRTUAL_KEY]) {
    let mk = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
    };
    let mut v: Vec<INPUT> = keys.iter().map(|&k| mk(k, false)).collect();
    v.extend(keys.iter().rev().map(|&k| mk(k, true)));
    unsafe {
        SendInput(&v, size_of::<INPUT>() as i32);
    }
}

/// ¿El menú Inicio (o la búsqueda) está abierto en primer plano?
pub fn start_menu_open() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() || class_name(fg) != "Windows.UI.Core.CoreWindow" {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return false;
        }
        let exe = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
        exe.ends_with("startmenuexperiencehost.exe") || exe.ends_with("searchhost.exe")
    }
}

thread_local! {
    static VDM: std::cell::RefCell<Option<IVirtualDesktopManager>> = const { std::cell::RefCell::new(None) };
}

/// ¿La ventana está en el escritorio virtual actual? (true si no se puede saber)
pub fn on_current_desktop(hwnd: HWND) -> bool {
    VDM.with(|v| {
        if v.borrow().is_none() {
            *v.borrow_mut() = unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_INPROC_SERVER).ok() };
        }
        match v.borrow().as_ref() {
            Some(m) => unsafe { m.IsWindowOnCurrentVirtualDesktop(hwnd).map(|b| b.as_bool()).unwrap_or(true) },
            None => true,
        }
    })
}

/// Documentos recientes de una app (jump list). Vacío si la app no tiene AUMID o lista.
pub fn recent_docs(aumid: &str, max: u32) -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(adl) = CoCreateInstance::<_, IApplicationDocumentLists>(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER) else { return out };
        if adl.SetAppID(&HSTRING::from(aumid)).is_err() {
            return out;
        }
        let Ok(arr) = adl.GetList::<windows::Win32::UI::Shell::Common::IObjectArray>(ADLT_RECENT, max) else { return out };
        for i in 0..arr.GetCount().unwrap_or(0) {
            let Ok(item) = arr.GetAt::<IShellItem>(i) else { continue };
            let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok().map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                s
            });
            let path = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok().map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                s
            });
            if let (Some(n), Some(p)) = (name, path) {
                out.push((n, p));
            }
        }
    }
    out
}

/// Ejecutable asociado a una extensión (".txt" → notepad.exe), en minúsculas.
fn assoc_exe(ext: &str) -> Option<String> {
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    let hr = unsafe { AssocQueryStringW(ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_EXECUTABLE, &HSTRING::from(ext), PCWSTR::null(), Some(PWSTR(buf.as_mut_ptr())), &mut len) };
    if hr.is_err() {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len.saturating_sub(1) as usize]).to_lowercase())
}

/// Recientes desde "Elementos recientes" de Windows, filtrados por la app que los abre.
/// Para el Explorador devuelve carpetas recientes.
pub fn recent_for_exe(exe: &str, max: usize) -> Vec<(String, String)> {
    let exe = exe.to_lowercase();
    let is_explorer = exe.ends_with(r"\explorer.exe");
    let Some(appdata) = std::env::var_os("APPDATA") else { return Vec::new() };
    let dir = std::path::Path::new(&appdata).join(r"Microsoft\Windows\Recent");
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut links: Vec<(std::time::SystemTime, std::path::PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    links.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = Vec::new();
    let mut assoc_cache: std::collections::HashMap<String, Option<String>> = Default::default();
    for (_, lnk) in links.into_iter().take(80) {
        let Some(target) = (unsafe { lnk_target(&lnk.to_string_lossy()) }) else { continue };
        let p = std::path::Path::new(&target);
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let ok = if is_explorer {
            p.is_dir()
        } else if let Some(ext) = p.extension().map(|x| format!(".{}", x.to_string_lossy().to_lowercase())) {
            let a = assoc_cache.entry(ext.clone()).or_insert_with(|| assoc_exe(&ext)).clone();
            a.is_some_and(|a| a == exe) && p.exists()
        } else {
            false
        };
        if ok && !out.iter().any(|(_, t): &(String, String)| t.eq_ignore_ascii_case(&target)) {
            out.push((name, target));
            if out.len() >= max {
                break;
            }
        }
    }
    out
}

unsafe fn lnk_target(path: &str) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let s = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
        if s.is_empty() { None } else { Some(s) }
    }
}
