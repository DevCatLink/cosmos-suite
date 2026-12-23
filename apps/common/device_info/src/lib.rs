//! What PC this is: name, processor and core layout, read from Windows once per run.
//!
//! `cfg!(target_arch = "aarch64")` only says that the build is for ARM. It must not be used to mean
//! one particular laptop: ARM laptops differ in name, number of cores, core types, memory type,
//! graphics and cooling. Ask this crate instead, and say nothing about what it doesn't know.

use std::sync::OnceLock;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    /// "SAMSUNG ELECTRONICS CO., LTD."
    pub maker: String,
    /// "940XMA"
    pub product: String,
    /// "Galaxy Book4 Edge"
    pub family: String,
    /// Processor name as Windows shows it.
    pub cpu: String,
    /// Windows' efficiency class per logical processor (higher = faster). Empty when unknown.
    pub classes: Vec<u8>,
}

/// Samsung ARM laptops by the start of their model code, for firmware without a readable family name.
const MODELS: &[(&str, &str)] = &[
    ("767XC", "Galaxy Book S"),
    ("750XQ", "Galaxy Book4 Edge"), ("940XM", "Galaxy Book4 Edge"), ("960XM", "Galaxy Book4 Edge"),
];

impl Device {
    pub fn samsung(&self) -> bool { self.maker.to_ascii_lowercase().contains("samsung") }

    /// Name to show people: "Galaxy Book4 Edge", else None (then use the Windows PC name).
    pub fn product_name(&self) -> Option<String> {
        if !self.samsung() { return None; }
        let code = self.product.trim().to_ascii_uppercase();
        let code = code.strip_prefix("NP").or_else(|| code.strip_prefix("NT")).unwrap_or(&code);
        if let Some((_, n)) = MODELS.iter().find(|(m, _)| code.starts_with(m)) { return Some((*n).into()); }
        let f = self.family.trim();
        // "Galaxy Book Series" and the like name no model
        (f.starts_with("Galaxy") && !f.to_ascii_lowercase().contains("series")).then(|| f.to_string())
    }

    /// True when Windows sorts the cores into faster and slower ones (Snapdragon 8cx: 4 + 4;
    /// Snapdragon X Elite: 8 + 4, although all are Oryon). False for one kind of core (Ryzen) and when Windows doesn't tell; then don't show "performance" and "efficiency" groups.
    pub fn mixed_cores(&self) -> bool { self.classes.iter().any(|c| *c != self.classes[0]) }

    /// Is this logical processor one of the fastest kind? With one kind of core, all are.
    pub fn fast_core(&self, i: usize) -> bool {
        let max = self.classes.iter().max().copied().unwrap_or(0);
        self.classes.get(i).is_none_or(|c| *c == max)
    }

    pub fn fast_cores(&self) -> usize { (0..self.classes.len()).filter(|i| self.fast_core(*i)).count() }
}

/// This PC. The first call reads the registry and the core list (well under a millisecond).
pub fn device() -> &'static Device {
    static D: OnceLock<Device> = OnceLock::new();
    D.get_or_init(read)
}

/// Name for other devices (phone, tablet, game host): the product, else the Windows PC name.
pub fn device_name() -> String {
    device().product_name()
        .or_else(|| std::env::var("COMPUTERNAME").ok().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()))
        .unwrap_or_else(|| "Windows PC".into())
}

/// 8-bit matrix instructions (Snapdragon X has them, the Snapdragon 8cx doesn't). Language models on
/// the processor gain most from them. Ask before starting code that was built with +i8mm.
pub fn i8mm() -> bool {
    #[cfg(target_arch = "aarch64")]
    { std::arch::is_aarch64_feature_detected!("i8mm") }
    #[cfg(not(target_arch = "aarch64"))]
    { false }
}

#[cfg(not(windows))]
fn read() -> Device { Device::default() }

#[cfg(windows)]
fn read() -> Device {
    const BIOS: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
    Device {
        maker: reg(BIOS, "SystemManufacturer"),
        product: reg(BIOS, "SystemProductName"),
        family: reg(BIOS, "SystemFamily"),
        cpu: reg(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString"),
        classes: classes(),
    }
}

#[cfg(windows)]
fn reg(key: &str, value: &str) -> String {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::HSTRING;
    let mut buf = [0u16; 256];
    let mut len = std::mem::size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from(key), &HSTRING::from(value), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len)) };
    if r.is_err() { return String::new(); }
    let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n]).trim().to_string()
}

#[cfg(windows)]
fn classes() -> Vec<u8> {
    use windows::Win32::System::SystemInformation::*;
    let mut out: Vec<(u8, u8)> = Vec::new();
    unsafe {
        let mut need = 0u32;
        let _ = GetSystemCpuSetInformation(None, 0, &mut need, None, None);
        // u64 storage: the records need 8-byte alignment
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        if need == 0 || !GetSystemCpuSetInformation(Some(buf.as_mut_ptr() as *mut SYSTEM_CPU_SET_INFORMATION), need, &mut need, None, None).as_bool() { return Vec::new(); }
        let (mut off, end) = (0usize, (need as usize).min(buf.len() * 8));
        while off + std::mem::size_of::<SYSTEM_CPU_SET_INFORMATION>() <= end {
            let e = &*((buf.as_ptr() as *const u8).add(off) as *const SYSTEM_CPU_SET_INFORMATION);
            if e.Size == 0 { break; }
            if e.Type == CpuSetInformation {
                let c = e.Anonymous.CpuSet;
                if c.Group == 0 { out.push((c.LogicalProcessorIndex, c.EfficiencyClass)); }
            }
            off += e.Size as usize;
        }
    }
    out.sort_unstable();
    out.into_iter().map(|c| c.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(product: &str, family: &str, classes: &[u8]) -> Device {
        Device { maker: "SAMSUNG ELECTRONICS CO., LTD.".into(), product: product.into(), family: family.into(), cpu: String::new(), classes: classes.into() }
    }

    #[test]
    fn names() {
        assert_eq!(d("940XMA", "Galaxy Book4 Edge", &[]).product_name().unwrap(), "Galaxy Book4 Edge");
        assert_eq!(d("NP750XQB-KA2UK", "", &[]).product_name().unwrap(), "Galaxy Book4 Edge");
        // as a 14-inch Book4 Edge reports it
        assert_eq!(d("Galaxy Book4 Edge", "Galaxy Book4 Edge", &[]).product_name().unwrap(), "Galaxy Book4 Edge");
        assert_eq!(d("767XCM", "Galaxy Book Series", &[]).product_name().unwrap(), "Galaxy Book S");
        assert_eq!(d("999ZZZ", "Galaxy Book9 Ultra", &[]).product_name().unwrap(), "Galaxy Book9 Ultra");
        assert_eq!(d("999ZZZ", "Galaxy Book Series", &[]).product_name(), None);
        assert_eq!(Device { maker: "Micro-Star".into(), product: "940XMA".into(), ..Default::default() }.product_name(), None);
    }

    #[test]
    fn cores() {
        let book_s = d("", "", &[0, 0, 0, 0, 1, 1, 1, 1]);
        assert!(book_s.mixed_cores() && !book_s.fast_core(0) && book_s.fast_core(7));
        assert_eq!(book_s.fast_cores(), 4);
        let x_elite = d("", "", &[0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1]);
        assert!(x_elite.mixed_cores() && !x_elite.fast_core(3) && x_elite.fast_core(4));
        assert_eq!(x_elite.fast_cores(), 8);
        for n in [8, 10, 12] {
            let x = d("", "", &vec![0; n]);
            assert!(!x.mixed_cores() && x.fast_core(0));
            assert_eq!(x.fast_cores(), n);
        }
        let unknown = d("", "", &[]);
        assert!(!unknown.mixed_cores() && unknown.fast_core(3));
    }
}
