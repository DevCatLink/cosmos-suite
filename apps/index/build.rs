//! Embeds the icon and version info so Task Manager and Startup apps show "Cosmos Index" (the worker has no window).
//! The version comes from CARGO_PKG_VERSION: Cosmos Update reads it from the exe before anything else.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/index.rc");
    println!("cargo:rerun-if-changed=assets/index.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let v = std::env::var("CARGO_PKG_VERSION").unwrap();
    let n: Vec<u32> = v.split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).chain([0, 0, 0]).take(3).collect();
    let rc = format!(r#"#include "index.rc"
1 VERSIONINFO
FILEVERSION {a},{b},{c},0
PRODUCTVERSION {a},{b},{c},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Cosmos Suite"
      VALUE "FileDescription", "Cosmos Index"
      VALUE "ProductName", "Cosmos Suite"
      VALUE "FileVersion", "{v}"
      VALUE "ProductVersion", "{v}"
      VALUE "OriginalFilename", "GalaxyIndex.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#, a = n[0], b = n[1], c = n[2]);
    let rc_path = out_dir.join("index_full.rc");
    std::fs::write(&rc_path, rc).unwrap();
    let out = out_dir.join("index_res.o");
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "/opt/llvm-mingw/bin/llvm-windres".into());
    // resource object for the target being built (aarch64 laptop, x86_64 desktop)
    let target = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "--target=x86_64-w64-mingw32",
        _ => "--target=aarch64-w64-mingw32",
    };
    let ok = Command::new(windres)
        .args([target, "-I", "assets", "-O", "coff"])
        .arg(&rc_path).arg("-o").arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok { println!("cargo:rustc-link-arg-bins={}", out.display()); } else { println!("cargo:warning=windres failed: GalaxyIndex.exe has no icon or version"); }
}
