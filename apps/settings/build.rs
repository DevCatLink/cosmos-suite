//! Embeds the app icon (resource id 1), the manifest (per-monitor DPI v2, Windows 10/11 compatibility)
//! and the version from Cargo.toml (Windows shows it in Properties; the setup compares it).
use std::path::PathBuf;
use std::process::Command;

fn main() {
    for f in ["assets/settings.rc", "assets/settings.ico", "assets/app.manifest"] { println!("cargo:rerun-if-changed={f}"); }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let out = dir.join("settings_res.o");
    let rc = dir.join("settings.rc");
    std::fs::write(&rc, std::fs::read_to_string("assets/settings.rc").unwrap() + &version_info(&std::env::var("CARGO_PKG_VERSION").unwrap())).unwrap();
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "/opt/llvm-mingw/bin/llvm-windres".into());
    let ok = Command::new(windres)
        .arg(windres_target()).args(["-I", "assets", "-O", "coff"]).arg(&rc).arg("-o")
        .arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok { println!("cargo:rustc-link-arg={}", out.display()); }
}

fn version_info(v: &str) -> String {
    let mut n: Vec<&str> = v.split('.').collect();
    n.resize(4, "0");
    let n = n.join(",");
    format!(r#"
1 VERSIONINFO
FILEVERSION {n}
PRODUCTVERSION {n}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Cosmos Settings"
      VALUE "FileVersion", "{v}"
      VALUE "InternalName", "GalaxySettings"
      VALUE "OriginalFilename", "GalaxySettings.exe"
      VALUE "ProductName", "Cosmos Settings"
      VALUE "ProductVersion", "{v}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 0x4B0
  END
END
"#)
}

/// llvm-windres must emit COFF for the architecture being built (ARM64 laptop or x64 desktop).
fn windres_target() -> &'static str {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") { "--target=x86_64-w64-mingw32" } else { "--target=aarch64-w64-mingw32" }
}
