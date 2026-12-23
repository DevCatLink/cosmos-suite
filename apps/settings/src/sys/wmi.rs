//! Minimal WMI client (brightness, restore points). Calls block for tens of milliseconds, so they
//! only run on worker threads (or the elevated helper), never on the UI thread.

use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::*;
use windows::Win32::System::Wmi::*;
use windows::core::{BSTR, HSTRING, PCWSTR};

/// A WMI value (this windows crate version has no VARIANT conversions, so they're done here).
#[derive(Clone, Debug, PartialEq)]
pub enum V { Bool(bool), Int(i64), U8(u8), Str(String), StrArray(Vec<String>) }

/// A VARIANT we own (cleared on drop).
pub struct Var(pub VARIANT);

impl Drop for Var { fn drop(&mut self) { unsafe { let _ = VariantClear(&mut self.0); } } }

impl Var {
    pub fn new(v: &V) -> windows::core::Result<Var> {
        let mut out = VARIANT::default();
        unsafe {
            let x = &mut *out.Anonymous.Anonymous;
            match v {
                V::Bool(b) => { x.vt = VT_BOOL; x.Anonymous.boolVal = VARIANT_BOOL(if *b { -1 } else { 0 }); }
                V::Int(i) => { x.vt = VT_I4; x.Anonymous.lVal = *i as i32; }
                V::U8(b) => { x.vt = VT_UI1; x.Anonymous.bVal = *b; }
                V::Str(s) => { x.vt = VT_BSTR; x.Anonymous.bstrVal = std::mem::ManuallyDrop::new(BSTR::from(s.as_str())); }
                V::StrArray(items) => {
                    use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
                    let sa = SafeArrayCreateVector(VT_BSTR, 0, items.len() as u32);
                    if sa.is_null() { return Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x8007000Eu32 as i32))); }
                    for (i, s) in items.iter().enumerate() {
                        let b = BSTR::from(s.as_str());
                        SafeArrayPutElement(sa, &(i as i32), b.as_ptr() as _)?;
                    }
                    x.vt = VARENUM(VT_ARRAY.0 | VT_BSTR.0);
                    x.Anonymous.parray = sa;
                }
            }
        }
        Ok(Var(out))
    }

    pub fn value(&self) -> Option<V> {
        unsafe {
            let x = &*self.0.Anonymous.Anonymous;
            let a = &x.Anonymous;
            Some(match x.vt {
                VT_BOOL => V::Bool(a.boolVal.0 != 0),
                VT_I1 => V::Int(a.cVal as i64),
                VT_UI1 => V::Int(a.bVal as i64),
                VT_I2 => V::Int(a.iVal as i64),
                VT_UI2 => V::Int(a.uiVal as i64),
                VT_I4 | VT_INT => V::Int(a.lVal as i64),
                VT_UI4 | VT_UINT => V::Int(a.ulVal as i64),
                VT_I8 => V::Int(a.llVal),
                VT_UI8 => V::Int(a.ullVal as i64),
                VT_BSTR => V::Str(String::from_utf16_lossy(&a.bstrVal[..])),
                _ => return None,
            })
        }
    }
}

pub struct Wmi { svc: IWbemServices }

impl Wmi {
    /// Connect to a namespace (e.g. `ROOT\WMI`). COM must be initialised on this thread.
    pub fn connect(ns: &str) -> windows::core::Result<Self> {
        unsafe {
            let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let svc = loc.ConnectServer(&BSTR::from(ns), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
            CoSetProxyBlanket(&svc, 10 /* RPC_C_AUTHN_WINNT */, 0 /* RPC_C_AUTHZ_NONE */, None, RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
            Ok(Wmi { svc })
        }
    }

    /// First object of a WQL query.
    pub fn first(&self, wql: &str) -> Option<IWbemClassObject> {
        unsafe {
            let en = self.svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(wql), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None).ok()?;
            let mut objs = [None];
            let mut n = 0u32;
            let _ = en.Next(WBEM_INFINITE, &mut objs, &mut n);
            if n == 0 { return None; }
            objs[0].take()
        }
    }

    /// Number of objects a WQL query returns.
    pub fn count(&self, wql: &str) -> usize {
        unsafe {
            let Ok(en) = self.svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(wql), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None) else { return 0 };
            let mut n = 0usize;
            loop {
                let mut objs = [None];
                let mut got = 0u32;
                let _ = en.Next(WBEM_INFINITE, &mut objs, &mut got);
                if got == 0 { break n; }
                n += 1;
            }
        }
    }

    /// Call a method with input parameters on an object path. Returns the output object.
    pub fn call(&self, class: &str, path: &str, method: &str, args: &[(&str, V)]) -> windows::core::Result<Option<IWbemClassObject>> {
        unsafe {
            let mut cls = None;
            self.svc.GetObject(&BSTR::from(class), WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut cls), None)?;
            let cls = cls.ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(-1)))?;
            let mut sig = None;
            let m = HSTRING::from(method);
            cls.GetMethod(PCWSTR(m.as_ptr()), 0, &mut sig, std::ptr::null_mut())?;
            let inst = match sig { Some(s) => Some(s.SpawnInstance(0)?), None => None };
            if let Some(i) = &inst {
                for (k, v) in args {
                    let k = HSTRING::from(*k);
                    let var = Var::new(v)?;
                    i.Put(PCWSTR(k.as_ptr()), 0, &var.0, 0)?;
                }
            }
            let mut out = None;
            self.svc.ExecMethod(&BSTR::from(path), &BSTR::from(method), WBEM_GENERIC_FLAG_TYPE(0), None, inst.as_ref(), Some(&mut out), None)?;
            Ok(out)
        }
    }
}

pub fn get(o: &IWbemClassObject, name: &str) -> Option<V> {
    let n = HSTRING::from(name);
    let mut v = Var(VARIANT::default());
    unsafe { o.Get(PCWSTR(n.as_ptr()), 0, &mut v.0, None, None).ok()?; }
    v.value()
}

pub fn get_u32(o: &IWbemClassObject, name: &str) -> Option<u32> {
    match get(o, name)? { V::Int(i) => Some(i as u32), _ => None }
}

pub fn get_bool(o: &IWbemClassObject, name: &str) -> Option<bool> {
    match get(o, name)? { V::Bool(b) => Some(b), _ => None }
}

pub fn get_string(o: &IWbemClassObject, name: &str) -> Option<String> {
    match get(o, name)? { V::Str(s) => Some(s), _ => None }
}
