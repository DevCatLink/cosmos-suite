//! Embeds the app icon (resource id 1), the version from Cargo.toml and the manifest (per-monitor DPI v2, Windows 10/11 compatibility).
use std::path::PathBuf;
use std::process::Command;

fn main() {
    for f in ["assets/display.rc", "assets/display.ico", "assets/app.manifest"] { println!("cargo:rerun-if-changed={f}"); }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("display_res.o");
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "/opt/llvm-mingw/bin/llvm-windres".into());
    // display.rc takes its numbers from here: "0.2.9" and 0,2,9,0
    let ver = std::env::var("CARGO_PKG_VERSION").unwrap();
    let ver_rc = out.with_file_name("version.rc");
    std::fs::write(&ver_rc, format!("#define VER_STR \"{ver}\"\n#define VER_NUM {},0\n#include \"display.rc\"\n", ver.replace('.', ","))).unwrap();
    let ok = Command::new(windres)
        .arg(windres_target()).args(["-I", "assets", "-O", "coff"])
        .arg(&ver_rc).arg("-o").arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    // without it the exe would have no icon, version or per-monitor DPI
    assert!(ok, "llvm-windres failed on assets/display.rc");
    println!("cargo:rustc-link-arg={}", out.display());
}

/// llvm-windres must emit COFF for the architecture being built (ARM64 laptop or x64 desktop).
fn windres_target() -> &'static str {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") { "--target=x86_64-w64-mingw32" } else { "--target=aarch64-w64-mingw32" }
}
