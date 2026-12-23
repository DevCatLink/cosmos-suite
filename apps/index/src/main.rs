// No console window: the worker and server run invisibly; command-line modes attach to the
// terminal they were started from.
#![windows_subsystem = "windows"]

use galaxy_index::*;

const USAGE: &str = "Cosmos Index — on-device AI search for Cosmos Suite

  GalaxyIndex.exe --install-models recommended          (photo + document search + summaries, ~2.1 GB)
  GalaxyIndex.exe --install-models vision|text|llm-small|llm-base|onnx|runtime|npu [--force-metered]
  GalaxyIndex.exe --remove-models <pack>
  GalaxyIndex.exe --status
  GalaxyIndex.exe --bench                    time every backend on this laptop, write bench.json
  GalaxyIndex.exe --search \"cat on a tree\" [--kinds image,pdf,file]
  GalaxyIndex.exe --summary <file.pdf> [--llm]
  GalaxyIndex.exe --index-now                index now (ignores the idle rule)
  GalaxyIndex.exe --index-all start|pause|stop   photos and documents on all drives, now
  GalaxyIndex.exe --models-info recommended  what is missing, as one JSON line
  GalaxyIndex.exe --worker                   background indexer (AC + idle only)
  GalaxyIndex.exe --serve                    query server (started by the apps on demand)
  GalaxyIndex.exe --autostart on|off         start the worker with Windows
  GalaxyIndex.exe --set backend=auto|candle-cpu|ort-cpu|ort-cpu-int8|ort-cpu-int8cal|ort-dml|ort-qnn …
  GalaxyIndex.exe --npu-smoke [--out <name>]    does the Hexagon DSP run Qualcomm's v66 code? (npu-smoke.json/.txt)
  GalaxyIndex.exe --probe-stubs [versions…] --accept-qualcomm-licence   which release's DSP stubs fit this FastRPC driver
  GalaxyIndex.exe --probe-qairt [versions or zip URLs…]   which Qualcomm release has a Windows v66 DSP runtime
  GalaxyIndex.exe --fetch-converter [<folder>] --accept-qualcomm-licence   (NPU model conversion kit)
  GalaxyIndex.exe --export-quant-kit [<folder>]   fp32 model + calibration for the int8 pack (build machine)
  GalaxyIndex.exe --export-calibration <folder> [--n 100] [--nchw]
  Add --perf (or set GALAXY_PERF=1) to write one perf.jsonl line per second.";

fn arg_after(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    paths::ensure();
    let perf_on = has("--perf") || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1");
    let mode = args.first().map(String::as_str).unwrap_or("--worker");
    let interactive = !matches!(mode, "--worker" | "--serve" | "--extract" | "--live-action" | "--npu-smoke-step" | "--bench-threads");
    if interactive { sys::attach_console(); }
    if perf_on { perf::start(match mode { "--serve" => "serve", "--bench" => "bench", _ => "worker" }); }
    let code = match mode {
        "--worker" => { indexer::worker_main(has("--now")); 0 }
        "--index-now" => {
            if !sys::signal("GalaxyIndex-Now") { let _ = sys::spawn_self(&["--worker", "--now"]); }
            println!("Indexing started (it runs in the background; --status shows progress).");
            0
        }
        "--index-all" => match args.get(1).and_then(|c| alldrives::Cmd::parse(c)) {
            Some(c) => match alldrives::request(c) { Ok(()) => 0, Err(e) => { println!("{e}"); 1 } },
            None => { println!("--index-all start|pause|stop"); 2 }
        },
        "--models-info" => match install::info(args.get(1).map(String::as_str).unwrap_or("recommended")) { Some(v) => { println!("{v}"); 0 } None => { println!("unknown pack"); 1 } },
        "--check-storage" => match store::self_check() { Ok(()) => { println!("Storage check: OK"); 0 } Err(e) => { println!("Storage check failed. {e}"); 1 } },
        "--serve" => { server::serve_main(); 0 }
        "--extract" => {
            match args.get(1) { Some(p) => extract::child_main(std::path::Path::new(p), has("--ocr")), None => println!("{{\"error\":\"no file\"}}") }
            0
        }
        "--bench" => { bench::run(); 0 }
        // one step of --bench, in its own process: prints the time per photo with this many threads
        "--bench-threads" => { bench::threads_step(args.get(1).and_then(|n| n.parse().ok()).unwrap_or(1), has("--eco")); 0 }
        "--install-models" => {
            let pack = args.get(1).cloned().unwrap_or_default();
            if pack == "npu" && !has("--accept-qualcomm-licence") && !has("--accept-qualcomm-license") {
                if sys::new_npu() {
                    println!("The files for the AI chip come in Microsoft's package Microsoft.ML.OnnxRuntime.QNN {v} from nuget.org.\n\
                              ONNX Runtime has the MIT licence. Qualcomm's files in it have Qualcomm's own licence (Qualcomm_LICENSE.pdf in\n\
                              the package: https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime.QNN/{v}). Downloading them means\n\
                              accepting it. Read it, then run again with --accept-qualcomm-licence.", v = install::QNN_VERSION);
                } else { println!("The Hexagon DSP runtime comes from Qualcomm's AI Runtime SDK and is covered by Qualcomm's licence\n\
                          (https://softwarecenter.qualcomm.com → Qualcomm AI Runtime SDK). Read it, then run again with --accept-qualcomm-licence."); }
                1
            } else {
                sys::com_init();
                match install::install(&pack, has("--force-metered")) {
                    Ok(()) => 0,
                    Err(e) => { println!("{}", serde_json::json!({ "t": "error", "error": e })); 1 }
                }
            }
        }
        "--fetch-converter" => {
            if !has("--accept-qualcomm-licence") && !has("--accept-qualcomm-license") {
                println!("This downloads parts of Qualcomm's AI Runtime SDK (Qualcomm licence). Read it, then run again with --accept-qualcomm-licence.");
                1
            } else {
                sys::com_init();
                let dir = args.get(1).filter(|a| !a.starts_with("--")).map(std::path::PathBuf::from).unwrap_or_else(|| paths::exe_dir().join("convert"));
                match install::fetch_converter(&dir, has("--force-metered")) {
                    Ok(()) => 0,
                    Err(e) => { println!("{}", serde_json::json!({ "t": "error", "error": e })); 1 }
                }
            }
        }
        #[cfg(target_arch = "aarch64")]
        "--npu-smoke" => npu_smoke::run(&arg_after(&args, "--out").unwrap_or_else(|| "npu-smoke".into())),
        #[cfg(target_arch = "aarch64")]
        "--npu-smoke-step" => npu_smoke::step_main(args.get(1).map(String::as_str).unwrap_or("")),
        #[cfg(target_arch = "aarch64")]
        "--probe-stubs" => {
            if !has("--accept-qualcomm-licence") && !has("--accept-qualcomm-license") {
                println!("This reads parts of Qualcomm's AI Runtime SDK (Qualcomm licence). Read it, then run again with --accept-qualcomm-licence.");
                1
            } else {
                sys::com_init();
                let vers: Vec<String> = args[1..].iter().filter(|a| !a.starts_with("--") || a.starts_with("https://")).cloned().collect();
                match install::probe_stubs(&vers) {
                    Ok(Some(v)) => { println!("QAIRT {v}: its SNPE v66 stub works with this laptop's FastRPC library."); 0 }
                    Ok(None) => { println!("No probed release has an SNPE v66 stub that works with this laptop's FastRPC library."); 1 }
                    Err(e) => { println!("{e}"); 1 }
                }
            }
        }
        "--probe-qairt" => {
            sys::com_init();
            let vers: Vec<String> = args[1..].iter().filter(|a| !a.starts_with("--") || a.starts_with("https://")).cloned().collect();
            match install::probe_qairt(&vers) {
                Ok(Some(p)) => { println!("best: {} (Windows v66 stub + signed skel: {})", p.version, p.complete()); 0 }
                Ok(None) => { println!("No release with a Windows v66 DSP stub found."); 1 }
                Err(e) => { println!("{e}"); 1 }
            }
        }
        "--export-quant-kit" => {
            sys::com_init();
            let dir = args.get(1).filter(|a| !a.starts_with("--")).map(std::path::PathBuf::from).unwrap_or_else(|| paths::exe_dir().join("quant"));
            match install::export_quant_kit(&dir) { Ok(()) => 0, Err(e) => { println!("{}", serde_json::json!({ "t": "error", "error": e })); 1 } }
        }
        "--remove-models" => match install::remove(args.get(1).map(String::as_str).unwrap_or("")) { Ok(()) => 0, Err(e) => { println!("{e}"); 1 } },
        "--status" => {
            sys::com_init();
            let mut v = server::status_json();
            v["index"] = search::Core::open().stats();
            v["simple"] = server::simple_status(&v);
            println!("{}", serde_json::to_string_pretty(&v).unwrap());
            0
        }
        "--search" => {
            let q = args.get(1).cloned().unwrap_or_default();
            let kinds: Vec<galaxy_index_client::Kind> = arg_after(&args, "--kinds").map(|k| k.split(',').filter_map(|s| match s.trim() {
                "image" => Some(galaxy_index_client::Kind::Image), "pdf" => Some(galaxy_index_client::Kind::Pdf), "file" => Some(galaxy_index_client::Kind::File), _ => None,
            }).collect()).unwrap_or_default();
            let t = std::time::Instant::now();
            match galaxy_index_client::search(&q, &kinds, 20) {
                Ok(hits) => {
                    for h in &hits { println!("{:.3}  {:<5} {}  {}", h.score, format!("{:?}", h.kind).to_lowercase(), h.path.display(), h.snippet.clone().unwrap_or_default()); }
                    println!("{} results in {} ms (including connecting)", hits.len(), t.elapsed().as_millis());
                    0
                }
                Err(e) => { println!("{e}"); 1 }
            }
        }
        "--summary" => {
            let p = std::path::PathBuf::from(args.get(1).cloned().unwrap_or_default());
            let r = if has("--llm") { galaxy_index_client::summarize_with_ai(&p) } else { galaxy_index_client::summary(&p) };
            match r { Ok(s) => { println!("[{} · {} pages · {}]\n{}", s.model, s.pages, s.lang, s.text); 0 } Err(e) => { println!("{e}"); 1 } }
        }
        "--live-action" => { live::action(args.get(1).map(String::as_str).unwrap_or(""), args.get(2).map(String::as_str).unwrap_or("")); 0 }
        "--autostart" => match sys::set_autostart(args.get(1).map(String::as_str) != Some("off")) { Ok(()) => 0, Err(e) => { println!("{e}"); 1 } },
        "--set" => {
            let changes: Vec<(&str, serde_json::Value)> = args[1..].iter().filter_map(|kv| kv.split_once('='))
                .map(|(k, val)| (k, serde_json::from_str(val).unwrap_or(serde_json::Value::String(val.to_string())))).collect();
            match settings::Settings::change(&changes) {
                Ok(s) => { println!("{}", serde_json::to_string_pretty(&s).unwrap()); 0 }
                Err(e) => { println!("{e}"); 1 }
            }
        }
        "--export-calibration" => {
            sys::com_init();
            let dir = std::path::PathBuf::from(args.get(1).cloned().unwrap_or_else(|| "calibration".into()));
            let n = arg_after(&args, "--n").and_then(|n| n.parse().ok()).unwrap_or(100);
            match indexer::export_calibration(&dir, n, !has("--nchw")) {
                Ok(k) => { println!("wrote {k} calibration inputs + input_list.txt to {}", dir.display()); 0 }
                Err(e) => { println!("{e}"); 1 }
            }
        }
        _ => { println!("{USAGE}"); if mode == "--help" || mode == "-h" { 0 } else { 2 } }
    };
    if interactive { use std::io::Write; let _ = std::io::stdout().flush(); }
    std::process::exit(code);
}
