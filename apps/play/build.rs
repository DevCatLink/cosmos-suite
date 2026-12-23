//! Build script:
//!  1. moonlight-common-c (GPL-3.0; RTSP, ENet control stream, RTP video/audio with FEC, input
//!     packets) with its enet and nanors submodules. PlatformCrypto.c (OpenSSL) and Pairing.c
//!     (expat + OpenSSL) are left out: the stream crypto is exported from Rust (src/stream/crypto.rs)
//!     and pairing is done in Rust (src/nv/pair.rs).
//!  2. libopus 1.5.2 (BSD) for the audio stream (multistream decoder for stereo and 5.1).
//!  3. csrc/glue.c (printf-style log callback → Rust).
//!  4. The app icon, the manifest (per-monitor DPI v2) and the version Windows shows for the exe.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=csrc/glue.c");
    for f in ["assets/play.rc", "assets/play.ico", "assets/app.manifest"] { println!("cargo:rerun-if-changed={f}"); }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }

    let ml = Path::new("third_party/moonlight-common-c");
    let opus = Path::new("third_party/opus");
    moonlight(ml);
    libopus(opus);
    let mut g = cc::Build::new();
    g.file("csrc/glue.c").include(ml.join("src")).warnings(false).compile("gpglue");
    for lib in ["ws2_32", "winmm", "iphlpapi", "bcrypt"] { println!("cargo:rustc-link-lib={lib}"); }
    resources();
}

fn moonlight(ml: &Path) {
    let mut b = cc::Build::new();
    let skip = ["Pairing.c", "PlatformCrypto.c"];
    for e in std::fs::read_dir(ml.join("src")).expect("moonlight-common-c sources (git submodule)") {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "c") && !skip.iter().any(|s| p.file_name().unwrap() == *s) { b.file(p); }
    }
    for f in ["callbacks.c", "compress.c", "host.c", "list.c", "packet.c", "peer.c", "protocol.c", "win32.c"] { b.file(ml.join("enet").join(f)); }
    for f in ["rs.c", "deps/obl/oblas_common.c", "deps/obl/oblas_lite.c"] { b.file(ml.join("nanors").join(f)); }
    b.include(ml.join("src")).include(ml.join("enet/include")).include(ml.join("nanors"))
        .include(ml.join("nanors/deps")).include(ml.join("nanors/deps/obl"))
        .define("NDEBUG", None).define("HAS_SOCKLEN_T", None)
        // mingw's qos2.h already declares these (enet/win32.c would redeclare them otherwise)
        .define("HAS_QOS_FLOWID", None).define("HAS_PQOS_FLOWID", None)
        .flag_if_supported("-std=c11").warnings(false).opt_level(2)
        .compile("moonlight_common_c");
    println!("cargo:rerun-if-changed={}", ml.join("src").display());
}

/// Source lists straight from opus' own makefile fragments, so they match the release exactly.
fn mk_list(file: &Path, vars: &[&str]) -> Vec<String> {
    let text = std::fs::read_to_string(file).expect("opus makefile fragment").replace("\\\n", " ");
    let mut out = vec![];
    for line in text.lines() {
        let Some((name, rest)) = line.split_once('=') else { continue };
        if vars.contains(&name.trim()) { out.extend(rest.split_whitespace().map(str::to_string)); }
    }
    out
}

fn libopus(opus: &Path) {
    let mut files = mk_list(&opus.join("opus_sources.mk"), &["OPUS_SOURCES", "OPUS_SOURCES_FLOAT"]);
    files.extend(mk_list(&opus.join("silk_sources.mk"), &["SILK_SOURCES", "SILK_SOURCES_FLOAT"]));
    files.extend(mk_list(&opus.join("celt_sources.mk"), &["CELT_SOURCES"]));
    let mut b = cc::Build::new();
    for f in &files { b.file(opus.join(f)); }
    b.include(opus.join("include")).include(opus.join("celt")).include(opus.join("silk"))
        .include(opus.join("silk/float")).include(opus.join("src")).include(opus)
        .define("OPUS_BUILD", None).define("USE_ALLOCA", None).define("HAVE_LRINTF", None).define("HAVE_LRINT", None)
        .define("PACKAGE_VERSION", Some("\"1.5.2\"")).define("NDEBUG", None)
        .warnings(false).opt_level(2)
        .compile("opus");
}

fn resources() {
    let dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let (rc, out) = (dir.join("play_res.rc"), dir.join("play_res.o"));
    let v = std::env::var("CARGO_PKG_VERSION").unwrap();
    let n = v.replace('.', ",");
    std::fs::write(&rc, format!("#include \"play.rc\"\n1 VERSIONINFO\nFILEVERSION {n},0\nPRODUCTVERSION {n},0\nFILEOS 0x40004\nFILETYPE 0x1\nBEGIN\n  BLOCK \"StringFileInfo\"\n  BEGIN\n    BLOCK \"040904B0\"\n    BEGIN\n      VALUE \"CompanyName\", \"Cosmos Suite\"\n      VALUE \"FileDescription\", \"Cosmos Play\"\n      VALUE \"ProductName\", \"Cosmos Play\"\n      VALUE \"FileVersion\", \"{v}\"\n      VALUE \"ProductVersion\", \"{v}\"\n      VALUE \"OriginalFilename\", \"GalaxyPlay.exe\"\n    END\n  END\n  BLOCK \"VarFileInfo\"\n  BEGIN\n    VALUE \"Translation\", 0x409, 1200\n  END\nEND\n")).unwrap();
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "/opt/llvm-mingw/bin/llvm-windres".into());
    let ok = Command::new(windres)
        .arg(windres_target()).args(["-I", "assets", "-O", "coff"]).arg(&rc).arg("-o").arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok { println!("cargo:rustc-link-arg={}", out.display()); }
    else { println!("cargo:warning=llvm-windres not found or failed (set WINDRES): the exe gets no icon, manifest or version"); }
}

/// llvm-windres must emit COFF for the architecture being built (ARM64 laptop or x64 desktop).
fn windres_target() -> &'static str {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") { "--target=x86_64-w64-mingw32" } else { "--target=aarch64-w64-mingw32" }
}
