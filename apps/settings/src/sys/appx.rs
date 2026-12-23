//! Store (Appx) packages of the current user: is it installed, remove it, put it back.
//! Removal is per user (no admin). Putting back first tries to re-register the package if Windows
//! still has it staged, otherwise opens its Microsoft Store page.

use windows::Management::Deployment::{DeploymentOptions, PackageManager};
use windows::core::HSTRING;

fn packages(family: &str) -> Vec<HSTRING> {
    let Ok(pm) = PackageManager::new() else { return vec![] };
    let Ok(it) = pm.FindPackagesByUserSecurityIdPackageFamilyName(&HSTRING::new(), &HSTRING::from(family)) else { return vec![] };
    it.into_iter().filter_map(|p| p.Id().ok()?.FullName().ok()).collect()
}

pub fn installed(family: &str) -> bool { !packages(family).is_empty() }

/// Remove every version of the package for this user (blocking; call on a worker).
pub fn remove(family: &str) -> Result<(), String> {
    let pm = PackageManager::new().map_err(|e| e.to_string())?;
    let list = packages(family);
    if list.is_empty() { return Ok(()); }
    for full in list {
        let r = pm.RemovePackageAsync(&full).and_then(|op| op.join()).map_err(|e| e.message())?;
        if let Ok(e) = r.ExtendedErrorCode() { if e.is_err() { return Err(r.ErrorText().map(|t| t.to_string_lossy()).unwrap_or_else(|_| e.message())); } }
    }
    Ok(())
}

/// Put a removed package back for this user. Ok(true) = re-registered, Ok(false) = Store page opened.
pub fn restore(family: &str) -> Result<bool, String> {
    if installed(family) { return Ok(true); }
    if let Ok(pm) = PackageManager::new() {
        let r = pm.RegisterPackageByFamilyNameAndOptionalPackagesAsync(&HSTRING::from(family), None, DeploymentOptions::None, None, None).and_then(|op| op.join());
        if let Ok(r) = r { if r.ExtendedErrorCode().map(|e| e.is_ok()).unwrap_or(false) && installed(family) { return Ok(true); } }
    }
    crate::sys::shell::open(&format!("ms-windows-store://pdp/?PFN={family}"));
    Ok(false)
}
