//! Everything that reads or changes Windows, one module per area.

pub mod about;
pub mod appcfg;
pub mod appx;
pub mod audio;
pub mod battery;
pub mod btdev;
pub mod buds;
pub mod defender;
pub mod diet;
pub mod display;
pub mod displaymode;
pub mod eventlog;
pub mod handover;
pub mod indexall;
pub mod input;
pub mod installed;
pub mod intl;
pub mod monitor;
pub mod network;
pub mod notif;
pub mod pins;
pub mod pointers;
pub mod powercfg;
pub mod procs;
pub mod services;
pub mod shell;
pub mod startup;
pub mod storage;
pub mod suite;
pub mod taskmgr;
pub mod tasks;
pub mod timezone;
pub mod visual;
pub mod wallpaper;
pub mod wifi;
pub mod wmi;

/// System Restore point (elevated helper only), like Checkpoint-Computer.
pub fn restore_point() -> Result<(), String> {
    use wmi::V;
    let w = wmi::Wmi::connect(r"ROOT\DEFAULT").map_err(|e| e.message())?;
    let out = w.call("SystemRestore", "SystemRestore", "CreateRestorePoint", &[
        ("Description", V::Str("Cosmos Settings: before Process diet".into())),
        ("RestorePointType", V::Int(12)), // MODIFY_SETTINGS
        ("EventType", V::Int(100)),       // BEGIN_SYSTEM_CHANGE
    ]).map_err(|e| e.message())?;
    match out.and_then(|o| wmi::get_u32(&o, "ReturnValue")) { Some(0) => Ok(()), Some(e) => Err(format!("System Restore error {e}")), None => Err("no answer from System Restore".into()) }
}
