//! Minimal WMI client (display brightness). Calls block for tens of milliseconds, so they only run
//! on worker threads, never on the UI thread.

use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::*;
use windows::core::{BSTR, HSTRING, PCWSTR};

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

    /// Call a method with input parameters on an object path. Returns the output object.
    pub fn call(&self, class: &str, path: &str, method: &str, args: &[(&str, VARIANT)]) -> windows::core::Result<Option<IWbemClassObject>> {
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
                    i.Put(PCWSTR(k.as_ptr()), 0, v, 0)?;
                }
            }
            let mut out = None;
            self.svc.ExecMethod(&BSTR::from(path), &BSTR::from(method), WBEM_GENERIC_FLAG_TYPE(0), None, inst.as_ref(), Some(&mut out), None)?;
            Ok(out)
        }
    }
}

pub fn get(o: &IWbemClassObject, name: &str) -> Option<VARIANT> {
    let n = HSTRING::from(name);
    let mut v = VARIANT::default();
    unsafe { o.Get(PCWSTR(n.as_ptr()), 0, &mut v, None, None).ok()?; }
    Some(v)
}

pub fn get_u32(o: &IWbemClassObject, name: &str) -> Option<u32> {
    let v = get(o, name)?;
    i64::try_from(&v).ok().map(|x| x as u32).or_else(|| u32::try_from(&v).ok()).or_else(|| i32::try_from(&v).ok().map(|x| x as u32))
}

pub fn get_string(o: &IWbemClassObject, name: &str) -> Option<String> {
    let v = get(o, name)?;
    BSTR::try_from(&v).ok().map(|b| String::from_utf16_lossy(&b))
}
