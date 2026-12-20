//! Descripciones de efectos de Direct2D para `Compositor::CreateEffectFactory`.
//!
//! Windows.UI.Composition acepta un grafo de `IGraphicsEffect`; normalmente se
//! arma con Win2D, pero acá lo implementamos directo en Rust vía
//! `IGraphicsEffectD2D1Interop` (CLSID + propiedades + fuentes).

use std::cell::RefCell;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::UI::Composition::CompositionEffectSourceParameter;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::System::WinRT::Graphics::Direct2D::*;
use windows_core::{GUID, HSTRING, Interface, PCWSTR, Result, implement};

enum Prop {
    F32(f32),
    U32(u32),
    F32s(Vec<f32>),
}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
pub struct Effect {
    clsid: GUID,
    name: RefCell<HSTRING>,
    props: Vec<Prop>,
    sources: Vec<IGraphicsEffectSource>,
    /// (nombre animable, índice de propiedad, mapeo)
    mapping: Vec<(&'static str, u32, GRAPHICS_EFFECT_PROPERTY_MAPPING)>,
}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }
    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.borrow_mut() = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for Effect_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.clsid)
    }

    fn GetNamedPropertyMapping(&self, name: &PCWSTR, index: *mut u32, mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        let n = unsafe { name.to_string() }.unwrap_or_default();
        for (k, i, m) in &self.mapping {
            if k.eq_ignore_ascii_case(&n) {
                unsafe {
                    *index = *i;
                    *mapping = *m;
                }
                return Ok(());
            }
        }
        Err(E_INVALIDARG.into())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.props.len() as u32)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        let p = self.props.get(index as usize).ok_or(windows_core::Error::from(E_INVALIDARG))?;
        let v = match p {
            Prop::F32(f) => PropertyValue::CreateSingle(*f)?,
            Prop::U32(u) => PropertyValue::CreateUInt32(*u)?,
            Prop::F32s(a) => PropertyValue::CreateSingleArray(a)?,
        };
        v.cast()
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        self.sources.get(index as usize).cloned().ok_or(E_INVALIDARG.into())
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.sources.len() as u32)
    }
}

const CLSID_GAUSSIAN_BLUR: GUID = GUID::from_u128(0x1feb6d69_2fe6_4ac9_8c58_1d7f93e7a6a5);
const CLSID_SATURATION: GUID = GUID::from_u128(0x5cb2d9cf_327d_459f_a0ce_40c0b2086bf7);
const CLSID_FLOOD: GUID = GUID::from_u128(0x61c23c20_ae69_4d8e_94cf_50078df638f2);
const CLSID_COMPOSITE: GUID = GUID::from_u128(0x48fc9f51_f6ac_48f1_8b58_3b28ac46f76d);
const CLSID_EXPOSURE: GUID = GUID::from_u128(0xb56c8cfa_f634_41ee_bee0_ffa617106004);

fn make(clsid: GUID, name: &str, props: Vec<Prop>, sources: Vec<IGraphicsEffectSource>, mapping: Vec<(&'static str, u32, GRAPHICS_EFFECT_PROPERTY_MAPPING)>) -> IGraphicsEffectSource {
    let e: IGraphicsEffect = Effect { clsid, name: RefCell::new(HSTRING::from(name)), props, sources, mapping }.into();
    e.cast().unwrap()
}

/// Fuente con nombre: se enlaza luego con `brush.SetSourceParameter(name, ...)`.
pub fn source(name: &str) -> Result<IGraphicsEffectSource> {
    CompositionEffectSourceParameter::Create(&HSTRING::from(name))?.cast()
}

pub fn blur(name: &str, input: IGraphicsEffectSource, amount: f32) -> IGraphicsEffectSource {
    // StandardDeviation, Optimization=balanced, BorderMode=hard
    make(CLSID_GAUSSIAN_BLUR, name, vec![Prop::F32(amount), Prop::U32(1), Prop::U32(1)], vec![input], vec![("BlurAmount", 0, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT)])
}

pub fn saturation(name: &str, input: IGraphicsEffectSource, s: f32) -> IGraphicsEffectSource {
    make(CLSID_SATURATION, name, vec![Prop::F32(s)], vec![input], vec![("Saturation", 0, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT)])
}

pub fn exposure(name: &str, input: IGraphicsEffectSource, ev: f32) -> IGraphicsEffectSource {
    make(CLSID_EXPOSURE, name, vec![Prop::F32(ev)], vec![input], vec![("Exposure", 0, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT)])
}

/// Color sólido (RGBA 0..1, no premultiplicado). Animable como `name.Color`.
pub fn flood(name: &str, rgba: [f32; 4]) -> IGraphicsEffectSource {
    make(CLSID_FLOOD, name, vec![Prop::F32s(rgba.to_vec())], vec![], vec![("Color", 0, GRAPHICS_EFFECT_PROPERTY_MAPPING_COLOR_TO_VECTOR4)])
}

/// Composición SourceOver: la última fuente queda arriba.
pub fn composite(name: &str, inputs: Vec<IGraphicsEffectSource>) -> IGraphicsEffectSource {
    make(CLSID_COMPOSITE, name, vec![Prop::U32(0)], inputs, vec![])
}
