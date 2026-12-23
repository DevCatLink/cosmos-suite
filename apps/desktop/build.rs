//! Embeds the app icon (resource id 1), the version from Cargo.toml and the manifest (per-monitor DPI v2, Windows 10/11 compatibility).
use std::path::PathBuf;
use std::process::Command;

fn main() {
    for f in ["assets/desktop.rc", "assets/desktop.ico", "assets/app.manifest"] { println!("cargo:rerun-if-changed={f}"); }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("desktop_res.o");
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "/opt/llvm-mingw/bin/llvm-windres".into());
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let defines = [format!("-DVER_NUM={},0", version.replace('.', ",")), format!("-DVER_STR=\\\"{version}\\\"")];
    let ok = Command::new(windres)
        .arg(windres_target()).args(&defines).args(["-I", "assets", "-O", "coff", "assets/desktop.rc", "-o"])
        .arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    // without it the setup can't tell which exe is newer: not something to lose quietly
    assert!(ok, "llvm-windres failed: no icon, version and manifest");
    println!("cargo:rustc-link-arg={}", out.display());
}

/// llvm-windres must emit COFF for the architecture being built (ARM64 laptop or x64 desktop).
fn windres_target() -> &'static str {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") { "--target=x86_64-w64-mingw32" } else { "--target=aarch64-w64-mingw32" }
}
