//! Embeds the app icon (resource id 1) and the manifest (per-monitor DPI v2, Windows 10/11 compatibility) and
//! a VERSIONINFO made from CARGO_PKG_VERSION (Explorer, Task Manager and Cosmos Update read it).
use std::path::PathBuf;
use std::process::Command;

fn main() {
    for f in ["assets/select.rc", "assets/select.ico", "assets/app.manifest"] { println!("cargo:rerun-if-changed={f}"); }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let v = std::env::var("CARGO_PKG_VERSION").unwrap();
    let nums: Vec<u32> = v.split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).chain([0, 0, 0]).take(3).collect();
    let rc = format!(
        "#include \"select.rc\"\n1 VERSIONINFO\nFILEVERSION {a},{b},{c},0\nPRODUCTVERSION {a},{b},{c},0\nFILEOS 0x40004\nFILETYPE 0x1\nBEGIN\n  BLOCK \"StringFileInfo\"\n  BEGIN\n    BLOCK \"040904B0\"\n    BEGIN\n      VALUE \"CompanyName\", \"Cosmos Suite\"\n      VALUE \"FileDescription\", \"Cosmos Select\"\n      VALUE \"ProductName\", \"Cosmos Suite\"\n      VALUE \"FileVersion\", \"{v}\"\n      VALUE \"ProductVersion\", \"{v}\"\n      VALUE \"OriginalFilename\", \"GalaxySelect.exe\"\n    END\n  END\n  BLOCK \"VarFileInfo\"\n  BEGIN\n    VALUE \"Translation\", 0x409, 1200\n  END\nEND\n",
        a = nums[0], b = nums[1], c = nums[2]);
    let rc_path = out_dir.join("select_full.rc");
    std::fs::write(&rc_path, rc).unwrap();
    let out = out_dir.join("select_res.o");
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "/opt/llvm-mingw/bin/llvm-windres".into());
    let ok = Command::new(windres)
        .arg(windres_target()).args(["-I", "assets", "-O", "coff"])
        .arg(&rc_path).arg("-o").arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    // only GalaxySelect.exe gets it: Cosmos Taskbar links the library and has its own icon and version
    if ok { println!("cargo:rustc-link-arg-bins={}", out.display()); } else { println!("cargo:warning=windres failed: GalaxySelect.exe has no icon"); }
}

/// llvm-windres must emit COFF for the architecture being built (ARM64 laptop or x64 desktop).
fn windres_target() -> &'static str {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") { "--target=x86_64-w64-mingw32" } else { "--target=aarch64-w64-mingw32" }
}
