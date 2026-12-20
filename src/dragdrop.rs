//! Destino OLE: soltar .exe / .lnk / carpetas sobre el dock para anclarlos.

use std::cell::Cell;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::*;
use windows_core::{Interface, Ref, Result, implement};

#[implement(IDropTarget)]
pub struct DropTarget {
    ok: Cell<bool>,
}

impl DropTarget {
    pub fn new() -> Self {
        Self { ok: Cell::new(false) }
    }
}

/// Lo soltado como elementos del shell: rutas reales o apps del menú Inicio.
fn dropped(data: &IDataObject) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let Ok(arr) = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data) else { return out };
        for i in 0..arr.GetCount().unwrap_or(0) {
            let Ok(item) = arr.GetItemAt(i) else { continue };
            if let Ok(p) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                if std::path::Path::new(&s).exists() {
                    out.push(s);
                    continue;
                }
            }
            if let Ok(item2) = item.cast::<IShellItem2>() {
                if let Ok(p) = item2.GetString(&crate::shell::PKEY_APP_USER_MODEL_ID) {
                    let s = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as _));
                    if !s.is_empty() {
                        out.push(format!("{}{}", crate::shell::APPS_FOLDER, s));
                    }
                }
            }
        }
    }
    out
}

fn acceptable(data: &IDataObject) -> bool {
    unsafe { SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data) }.is_ok()
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let ok = data.as_ref().is_some_and(acceptable);
        self.ok.set(ok);
        if ok {
            crate::with_dock(|d| d.ext_drag_over(Some((pt.x, pt.y))));
        }
        unsafe { *effect = if ok { DROPEFFECT_LINK } else { DROPEFFECT_NONE } };
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        if self.ok.get() {
            crate::with_dock(|d| d.ext_drag_over(Some((pt.x, pt.y))));
        }
        unsafe { *effect = if self.ok.get() { DROPEFFECT_LINK } else { DROPEFFECT_NONE } };
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        crate::with_dock(|d| d.ext_drag_over(None));
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let list = data.as_ref().map(dropped).unwrap_or_default();
        let (x, y) = (pt.x, pt.y);
        crate::with_dock(move |d| {
            if list.is_empty() {
                d.ext_drag_over(None);
            } else {
                d.ext_drop(list, x, y);
            }
        });
        unsafe { *effect = DROPEFFECT_LINK };
        Ok(())
    }
}
