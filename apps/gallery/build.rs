//! Embeds the app icon (resource id 1), so Explorer, the taskbar and "Default apps" show it, and a
//! VERSIONINFO resource made from CARGO_PKG_VERSION, so other apps can read the version from the exe.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/gallery.rc");
    println!("cargo:rerun-if-changed=assets/gallery.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let v = std::env::var("CARGO_PKG_VERSION").unwrap();
    let n: Vec<u32> = v.split(['.', '-', '+']).map(|p| p.parse().unwrap_or(0)).chain([0, 0, 0]).take(3).collect();
    let num = format!("{},{},{},0", n[0], n[1], n[2]);
    let rc = out_dir.join("gallery_full.rc");
    std::fs::write(&rc, format!(r#"#include "gallery.rc"
1 VERSIONINFO
FILEVERSION {num}
PRODUCTVERSION {num}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Cosmos Suite"
      VALUE "FileDescription", "Cosmos Gallery"
      VALUE "ProductName", "Cosmos Suite"
      VALUE "FileVersion", "{v}"
      VALUE "ProductVersion", "{v}"
      VALUE "OriginalFilename", "GalaxyGallery.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#)).unwrap();
    let out = out_dir.join("gallery_res.o");
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "/opt/llvm-mingw/bin/llvm-windres".into());
    let ok = Command::new(windres)
        .arg(windres_target()).args(["-I", "assets", "-O", "coff"])
        .arg(&rc).arg("-o").arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok { println!("cargo:rustc-link-arg={}", out.display()); } else { println!("cargo:warning=windres failed: the exe has no icon or version"); }
}

/// llvm-windres must emit COFF for the architecture being built (ARM64 laptop or x64 desktop).
fn windres_target() -> &'static str {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") { "--target=x86_64-w64-mingw32" } else { "--target=aarch64-w64-mingw32" }
}
