//! Embeds the app icon (resource id 1), the manifest (per-monitor DPI v2, Windows 10/11 compatibility)
//! and the version that Explorer, Task Manager and Cosmos Update show.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    for f in ["assets/taskbar.rc", "assets/taskbar.ico", "assets/app.manifest"] { println!("cargo:rerun-if-changed={f}"); }
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let (rc, out) = (dir.join("taskbar.rc"), dir.join("taskbar_res.o"));
    let icon = std::fs::read_to_string("assets/taskbar.rc").expect("assets/taskbar.rc");
    std::fs::write(&rc, icon + &version(&std::env::var("CARGO_PKG_VERSION").unwrap())).expect("write taskbar.rc");
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "/opt/llvm-mingw/bin/llvm-windres".into());
    // COFF for the architecture being built (ARM64 laptop or x64 desktop)
    let target = if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") { "--target=x86_64-w64-mingw32" } else { "--target=aarch64-w64-mingw32" };
    let ok = Command::new(windres)
        .args([target, "-I", "assets", "-O", "coff"])
        .arg(&rc).arg("-o").arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok { println!("cargo:rustc-link-arg={}", out.display()); } else { println!("cargo:warning=no icon, manifest and version: llvm-windres failed"); }
}

fn version(v: &str) -> String {
    let n = format!("{},0", v.replace('.', ","));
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
      VALUE "CompanyName", "Cosmos Suite"
      VALUE "FileDescription", "Cosmos Taskbar"
      VALUE "CosmosFeatures", "islands-v1"
      VALUE "ProductName", "Cosmos Suite"
      VALUE "FileVersion", "{v}"
      VALUE "ProductVersion", "{v}"
      VALUE "OriginalFilename", "GalaxyTaskbar.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#)
}
