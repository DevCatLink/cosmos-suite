//! Embeds the icons, the manifest (per-monitor DPI v2, Windows 10/11 compatibility) and the version
//! that Explorer and Task Manager show.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    for f in ["assets/record.rc", "assets/record.ico", "assets/recording.ico", "assets/app.manifest"] { println!("cargo:rerun-if-changed={f}"); }
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let (rc, out) = (dir.join("record.rc"), dir.join("record_res.o"));
    let icons = std::fs::read_to_string("assets/record.rc").expect("assets/record.rc");
    std::fs::write(&rc, icons + &version(&std::env::var("CARGO_PKG_VERSION").unwrap())).expect("write record.rc");
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "/opt/llvm-mingw/bin/llvm-windres".into());
    let ok = Command::new(windres)
        .arg(windres_target()).args(["-I", "assets", "-O", "coff"])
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
      VALUE "FileDescription", "Cosmos Record"
      VALUE "ProductName", "Cosmos Suite"
      VALUE "FileVersion", "{v}"
      VALUE "ProductVersion", "{v}"
      VALUE "OriginalFilename", "GalaxyRecord.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#)
}

/// llvm-windres must emit COFF for the architecture being built (ARM64 laptop or x64 desktop).
fn windres_target() -> &'static str {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") { "--target=x86_64-w64-mingw32" } else { "--target=aarch64-w64-mingw32" }
}
