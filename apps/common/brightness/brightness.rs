//! Built-in display brightness through WMI (the documented way on laptops). COM must be started on the thread.
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::*;
use windows::core::{BSTR, w};

pub struct Wmi { svc: IWbemServices }

impl Wmi {
    pub fn connect() -> Option<Self> {
        unsafe {
            let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
            let svc = loc.ConnectServer(&BSTR::from("ROOT\\WMI"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None).ok()?;
            let _ = CoSetProxyBlanket(&svc, 10, 0, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE);
            Some(Wmi { svc })
        }
    }

    fn first(&self, q: &str) -> Option<IWbemClassObject> {
        unsafe {
            let en = self.svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(q), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None).ok()?;
            let mut objs = [None];
            let mut n = 0u32;
            let _ = en.Next(WBEM_INFINITE, &mut objs, &mut n);
            objs[0].take()
        }
    }

    pub fn get(&self) -> Option<u8> {
        let o = self.first("SELECT CurrentBrightness FROM WmiMonitorBrightness")?;
        let mut v = VARIANT::default();
        unsafe { o.Get(w!("CurrentBrightness"), 0, &mut v, None, None).ok()?; }
        i32::try_from(&v).ok().map(|x| x.clamp(0, 100) as u8) // VT_UI1 coerces
    }

    pub fn set(&self, level: u8) {
        unsafe {
            let Some(inst) = self.first("SELECT * FROM WmiMonitorBrightnessMethods") else { return };
            let mut path = VARIANT::default();
            if inst.Get(w!("__PATH"), 0, &mut path, None, None).is_err() { return; }
            let Ok(path) = BSTR::try_from(&path) else { return };
            let mut class = None;
            if self.svc.GetObject(&BSTR::from("WmiMonitorBrightnessMethods"), WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut class), None).is_err() { return; }
            let Some(class) = class else { return };
            let mut sig = None;
            if class.GetMethod(w!("WmiSetBrightness"), 0, &mut sig, std::ptr::null_mut()).is_err() { return; }
            let Some(sig) = sig else { return };
            let Ok(args) = sig.SpawnInstance(0) else { return };
            let _ = args.Put(w!("Timeout"), 0, &VARIANT::from(1i32), 0);
            let _ = args.Put(w!("Brightness"), 0, &VARIANT::from(level as i32), 0);
            let _ = self.svc.ExecMethod(&path, &BSTR::from("WmiSetBrightness"), WBEM_GENERIC_FLAG_TYPE(0), None, &args, None, None);
        }
    }
}
