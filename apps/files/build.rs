//! Embeds the app icon (resource id 1) so Explorer, the taskbar and "Default apps" show it, and
//! builds RARLAB's UnRAR code (vendor/unrar, licence in vendor/README.md) for unpacking .rar files.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/files.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    unrar();
    let dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let (rc, out) = (dir.join("files.rc"), dir.join("files_res.o"));
    std::fs::write(&rc, resources()).unwrap();
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "/opt/llvm-mingw/bin/llvm-windres".into());
    let ok = Command::new(windres)
        .arg(windres_target()).args(["-I", "assets", "-O", "coff"]).arg(&rc).arg("-o").arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok { println!("cargo:rustc-link-arg={}", out.display()); }
}

/// The icon, and the version Windows shows under Properties > Details (setups compare it, too).
fn resources() -> String {
    let v = std::env::var("CARGO_PKG_VERSION").unwrap();
    let n = v.split('.').chain(["0"]).collect::<Vec<_>>().join(",");
    let text: String = [("CompanyName", "Cosmos Suite"), ("FileDescription", "Cosmos Files"), ("FileVersion", &v), ("InternalName", "GalaxyFiles"),
        ("OriginalFilename", "GalaxyFiles.exe"), ("ProductName", "Cosmos Files"), ("ProductVersion", &v)]
        .iter().map(|(k, v)| format!("      VALUE \"{k}\", \"{v}\\0\"\n")).collect();
    format!("1 ICON \"files.ico\"\n1 VERSIONINFO\n FILEVERSION {n}\n PRODUCTVERSION {n}\n FILEOS 0x40004\n FILETYPE 0x1\nBEGIN\n  BLOCK \"StringFileInfo\"\n  BEGIN\n    BLOCK \"040904b0\"\n    BEGIN\n{text}    END\n  END\n  BLOCK \"VarFileInfo\"\n  BEGIN\n    VALUE \"Translation\", 0x409, 1200\n  END\nEND\n")
}

/// llvm-windres must emit COFF for the architecture being built (ARM64 laptop or x64 desktop).
fn windres_target() -> &'static str {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") { "--target=x86_64-w64-mingw32" } else { "--target=aarch64-w64-mingw32" }
}

/// UnRAR as a static library, with the C++ runtime linked in: only libunwind.dll stays outside.
fn unrar() {
    println!("cargo:rerun-if-changed=vendor");
    const FILES: &[&str] = &[
        "archive", "arcread", "blake2s", "cmddata", "consio", "crc", "crypt", "dll", "encname", "errhnd", "extinfo",
        "extract", "filcreat", "file", "filefn", "filestr", "find", "getbits", "global", "hash", "headers", "isnt",
        "largepage", "list", "match", "motw", "options", "pathfn", "qopen", "rarvm", "rawread", "rdwrfn", "rijndael",
        "rs16", "scantree", "secpassword", "sha1", "sha256", "smallfn", "strfn", "strlist", "system", "threadpool",
        "timefn", "ui", "unicode", "unpack", "volume",
    ];
    let triple = if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") { "x86_64-w64-mingw32" } else { "aarch64-w64-mingw32" };
    let tc = PathBuf::from(std::env::var("LLVM_MINGW").unwrap_or_else(|_| "/opt/llvm-mingw".into()));
    cc::Build::new()
        .cpp(true)
        .compiler(tc.join("bin").join(format!("{triple}-clang++")))
        .archiver(tc.join("bin/llvm-ar"))
        .cpp_link_stdlib(None)
        .std("c++14")
        .opt_level(2)
        .warnings(false)
        .flag("-w")
        .define("RARDLL", None)
        .define("RAR_SMP", None)
        .define("UNICODE", None)
        .define("_UNICODE", None)
        .files(FILES.iter().map(|f| format!("vendor/unrar/{f}.cpp")))
        .file("vendor/rar_shim.cpp")
        .compile("galaxy_unrar");
    println!("cargo:rustc-link-search=native={}", tc.join(triple).join("lib").display());
    println!("cargo:rustc-link-lib=static=c++");
    for l in ["powrprof", "shell32", "shlwapi", "advapi32", "user32", "ole32"] { println!("cargo:rustc-link-lib={l}"); }
}
