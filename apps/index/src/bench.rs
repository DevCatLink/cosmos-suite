//! `--bench`: times every inference backend present on this laptop on fixed inputs bundled in the
//! exe, checks that they agree, sanity-checks the text encoders, OCR, PDF reading and the LLMs,
//! and writes `bench.json`. "Auto" backend = the fastest CPU backend that agrees with the reference
//! (cosine ≥ 0.97, int8 included); the GPU only wins if it is at least 1.5× faster than that, the
//! AI chip (cosine ≥ 0.98 vs fp32 required) whenever it is faster.
//!
//! The result belongs to the processor it was measured on. Copied to another PC it is ignored.

use std::time::Instant;

use serde_json::{Value, json};

use crate::models::{CLIP_DIM, dot};

fn ms(t: Instant) -> f64 { crate::perf::round1(t.elapsed().as_secs_f64() * 1000.0) }

fn say(s: &str) { println!("{s}"); }

/// The last measurement, if it was made on this processor.
fn saved() -> Option<Value> {
    let v: Value = serde_json::from_slice(&std::fs::read(crate::paths::bench_file()).ok()?).ok()?;
    belongs_here(&v, crate::sys::cpu_name(), crate::sys::new_npu()).then_some(v)
}

/// Up to 0.5.2 the processor wasn't saved. Such a file on a newer Snapdragon came from the older laptop.
fn belongs_here(v: &Value, cpu: &str, new_chip: bool) -> bool { v["cpu"].as_str().map_or(!new_chip, |c| c == cpu) }

/// Is there a measurement from another processor? (`--status` says that a new one is due.)
pub fn from_other_pc() -> bool { crate::paths::bench_file().exists() && saved().is_none() }

/// Threads that were fastest here: "best_threads", or "best_threads_background" in efficiency mode.
pub fn best_threads(key: &str) -> Option<usize> { saved()?[key].as_u64().map(|n| (n as usize).clamp(1, 16)) }

/// `--bench-threads <n> [--eco]`: best time per photo on the CPU with `n` threads, `eco` = as in the worker. A process of its own, because the
/// number of threads can't be changed later.
pub fn threads_step(n: usize, eco: bool) {
    if eco { crate::sys::eco_process(); }
    crate::models::set_threads(n);
    let mut chw = Vec::new();
    for (_, px) in crate::imaging::sample_images().iter().cycle().take(8) { crate::imaging::to_chw(px, &mut chw); }
    let Ok(mut enc) = crate::models::open_backend("candle-cpu", n) else { return };
    let mut best = f64::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        if enc.embed(&chw, 8).is_err() { return; }
        best = best.min(t.elapsed().as_secs_f64() * 1000.0 / 8.0);
    }
    println!("{best:.2}");
}

/// Which numbers of threads to try. None where the default is known to be right: x64, and older Snapdragons with
/// fast and slow cores.
fn thread_steps(cores: usize, fast: usize, mixed: bool, new_chip: bool, eco: bool) -> Vec<usize> {
    if cores < 4 || (mixed && !new_chip) { return Vec::new(); }
    let mut v = vec![cores / 2, fast.min(cores - 2), cores - 2];
    if eco && mixed { v.push(cores - fast); } // efficiency mode may use only the slow cores
    v.retain(|n| (1..=16).contains(n));
    v.sort_unstable();
    v.dedup();
    v
}

fn measure_threads(eco: bool) -> Option<Vec<(usize, f64)>> {
    let d = galaxy_device_info::device();
    if !cfg!(target_arch = "aarch64") || !crate::install::installed("vision") { return None; }
    let exe = std::env::current_exe().ok()?;
    thread_steps(d.classes.len(), d.fast_cores(), d.mixed_cores(), crate::sys::new_npu(), eco).into_iter().map(|n| {
        let (n_arg, mut c) = (n.to_string(), std::process::Command::new(&exe));
        c.args(["--bench-threads", &n_arg]);
        if eco { c.arg("--eco"); }
        let ms: f64 = String::from_utf8_lossy(&c.output().ok()?.stdout).trim().parse().ok()?;
        say(&format!("{n} threads{}: {ms:.1} ms/image", if eco { " in the background" } else { "" }));
        Some((n, ms))
    }).collect()
}

/// More threads mean more heat and less left for other programs, so each step up has to save at least 10 %.
fn choose_threads(m: &[(usize, f64)]) -> Option<usize> {
    let mut best = *m.first()?;
    for x in &m[1..] { if x.1 <= best.1 * 0.9 { best = *x; } }
    Some(best.0)
}

pub fn best_backend() -> Option<String> {
    let v = saved()?;
    v["best_backend"].as_str().map(str::to_string)
}

pub fn llm_tok_s(pack: &str) -> Option<f64> {
    let v = saved()?;
    v["llm"][pack]["gen_tok_s"].as_f64()
}

pub fn run() -> Value {
    let s = crate::settings::Settings::load();
    let t_all = Instant::now();
    let (measured, eco) = (measure_threads(false), measure_threads(true));
    let best = measured.as_deref().and_then(choose_threads);
    let threads = if s.threads == 0 { best.unwrap_or_else(crate::settings::default_threads) } else { s.threads() };
    crate::models::set_threads(threads);
    crate::sys::com_init();
    let mut out = json!({ "when": crate::sys::now_unix(), "cpu": crate::sys::cpu_name(), "threads": threads, "best_threads": best, "ms_by_threads": measured,
        "best_threads_background": eco.as_deref().and_then(choose_threads), "ms_by_threads_background": eco, "packs": crate::install::summary() });
    let samples = crate::imaging::sample_images();
    let mut chw = Vec::new();
    for (_, px) in &samples { crate::imaging::to_chw(px, &mut chw); }
    let n = samples.len();

    // ---- image encoder backends
    let mut reference: Option<Vec<f32>> = None;
    let mut rows = Vec::new();
    let mut passed: Vec<(f64, String)> = Vec::new();
    // embeddings of every backend that ran, for the per-backend zero-shot check below
    let mut ran: Vec<(String, Vec<f32>)> = Vec::new();
    for b in crate::models::backends() {
        say(&format!("image encoder: {b} …"));
        let tl = Instant::now();
        let mut enc = match crate::models::open_backend(b, threads) {
            Ok(e) => e,
            Err(e) => {
                say(&format!("  unavailable: {e}"));
                rows.push(json!({ "backend": b, "available": false, "reason": e, "detail": snpe_detail(b) }));
                continue;
            }
        };
        let load_ms = ms(tl);
        let r = (|| -> Result<Value, String> {
            let t = Instant::now();
            enc.embed(&chw[..3 * 224 * 224], 1)?;
            let first_ms = ms(t);
            let reps = 4;
            let t = Instant::now();
            for i in 0..reps { let k = i % n; enc.embed(&chw[k * 3 * 224 * 224..(k + 1) * 3 * 224 * 224], 1)?; }
            let single = t.elapsed().as_secs_f64() * 1000.0 / reps as f64;
            let t = Instant::now();
            let mut all = Vec::new();
            for c in (0..n).collect::<Vec<_>>().chunks(enc.batch()) {
                all.extend(enc.embed(&chw[c[0] * 3 * 224 * 224..(c[c.len() - 1] + 1) * 3 * 224 * 224], c.len())?);
            }
            let batched = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
            // agreement with the CPU reference
            let agree = reference.as_ref().map(|rf| (0..n).map(|i| dot(&rf[i * CLIP_DIM..(i + 1) * CLIP_DIM], &all[i * CLIP_DIM..(i + 1) * CLIP_DIM])).fold(1.0f32, f32::min));
            if reference.is_none() && b == "candle-cpu" { reference = Some(all.clone()); }
            ran.push((b.to_string(), all.clone()));
            // what calculates less precisely (8 bit, or fp16 on the AI chip) must still match the fp32 reference closely
            let need = if matches!(b, "ort-qnn" | "snpe-dsp" | "snpe-aip" | "ort-cpu-int8cal") { 0.98 } else { 0.97 };
            let ok = agree.is_none_or(|a| a >= need);
            Ok(json!({ "backend": b, "available": true, "ok": ok, "load_ms": load_ms, "first_ms": first_ms,
                "ms_per_image_batch1": crate::perf::round1(single), "ms_per_image_batched": crate::perf::round1(batched),
                "batch": enc.batch(), "images_per_min": crate::perf::round1(60_000.0 / batched.min(single)),
                "min_cosine_vs_candle": agree, "runs_on": runs_on(b), "detail": snpe_detail(b) }))
        })();
        match r {
            Ok(v) => {
                say(&format!("  {:.1} ms/image (batch {}), load {:.0} ms, agreement {:?}", v["ms_per_image_batched"].as_f64().unwrap_or(0.0), v["batch"], load_ms, v["min_cosine_vs_candle"]));
                if v["ok"].as_bool() == Some(true) {
                    let t = v["ms_per_image_batched"].as_f64().unwrap_or(f64::MAX).min(v["ms_per_image_batch1"].as_f64().unwrap_or(f64::MAX));
                    passed.push((t, b.to_string()));
                }
                crate::perf::event("bench_backend", v.clone());
                rows.push(v);
            }
            Err(e) => { say(&format!("  failed: {e}")); rows.push(json!({ "backend": b, "available": true, "ok": false, "reason": e })); }
        }
        drop(enc);
    }
    out["backends"] = json!(rows);

    // ---- text encoders + zero-shot sanity check (proves image and text side match)
    if crate::models::text::ClipText::available() {
        let t = Instant::now();
        match crate::models::text::ClipText::load() {
            Ok(ct) => {
                let load = ms(t);
                let queries = ["cat on a tree", "Katze auf einem Baum", "sunset at the beach", "Sonnenuntergang am Strand", "receipt", "Kassenbon von Edeka"];
                let t = Instant::now();
                let qv: Vec<Vec<f32>> = queries.iter().map(|q| ct.embed(q).unwrap_or_default()).collect();
                let per_query = t.elapsed().as_secs_f64() * 1000.0 / queries.len() as f64;
                let cross = dot(&qv[0], &qv[1]);
                let mut correct = 0;
                if let Some(rf) = &reference {
                    let caps: Vec<Vec<f32>> = samples.iter().map(|(c, _)| ct.embed(c).unwrap_or_default()).collect();
                    for i in 0..n {
                        let img = &rf[i * CLIP_DIM..(i + 1) * CLIP_DIM];
                        let pick = (0..n).max_by(|&a, &b| dot(img, &caps[a]).total_cmp(&dot(img, &caps[b]))).unwrap();
                        if pick == i { correct += 1; }
                    }
                }
                // every backend must find the right caption as often as the fp32 reference does
                let caps: Vec<Vec<f32>> = samples.iter().map(|(c, _)| ct.embed(c).unwrap_or_default()).collect();
                let zero_shot = |e: &[f32]| (0..n).filter(|&i| {
                    let img = &e[i * CLIP_DIM..(i + 1) * CLIP_DIM];
                    (0..n).max_by(|&a, &b| dot(img, &caps[a]).total_cmp(&dot(img, &caps[b]))) == Some(i)
                }).count();
                let mut zs = serde_json::Map::new();
                for (b, e) in &ran {
                    let c = zero_shot(e);
                    zs.insert(b.clone(), json!(c));
                    if reference.is_some() && c < correct {
                        say(&format!("  {b}: zero-shot {c}/{n} < reference {correct}/{n}, not used by auto"));
                        passed.retain(|(_, p)| p != b);
                    }
                }
                out["zero_shot_by_backend"] = Value::Object(zs);
                say(&format!("CLIP text encoder: load {load:.0} ms, {per_query:.1} ms/query, EN↔DE similarity {cross:.2}, zero-shot {correct}/{n}"));
                out["clip_text"] = json!({ "load_ms": load, "ms_per_query": crate::perf::round1(per_query), "en_de_cosine": cross,
                    "zero_shot_correct": correct, "zero_shot_total": n, "ok": cross > 0.7 && (reference.is_none() || correct * 2 >= n) });
            }
            Err(e) => out["clip_text"] = json!({ "error": e }),
        }
    }
    out["best_backend"] = json!(choose_backend(&passed));
    if crate::models::text::MiniLm::available() {
        let t = Instant::now();
        match crate::models::text::MiniLm::load() {
            Ok(m) => {
                let load = ms(t);
                let t = Instant::now();
                let p = m.embed(SAMPLE_DE).unwrap_or_default();
                let passage = ms(t);
                let a = m.embed("Rechnung für Reparatur der Waschmaschine").unwrap_or_default();
                let b = m.embed("invoice for washing machine repair").unwrap_or_default();
                let c = m.embed("sunset at the beach").unwrap_or_default();
                let (ab, ac) = (dot(&a, &b), dot(&a, &c));
                say(&format!("MiniLM: load {load:.0} ms, {passage:.0} ms/passage, DE↔EN {ab:.2} vs unrelated {ac:.2}"));
                out["minilm"] = json!({ "load_ms": load, "ms_per_passage": passage, "de_en_cosine": ab, "unrelated_cosine": ac, "ok": ab > ac + 0.2, "passage_dim": p.len() });
            }
            Err(e) => out["minilm"] = json!({ "error": e }),
        }
    }

    // ---- OCR
    match crate::ocr::Ocr::new() {
        Ok(o) => {
            let r = crate::ocr::sample_text_bitmap().and_then(|bmp| { let t = Instant::now(); o.recognize(&bmp).map(|s| (s, ms(t))) });
            match r {
                Ok((text, t)) => {
                    let ok = text.to_uppercase().contains("EDEKA");
                    say(&format!("OCR ({}): {t:.0} ms, read correctly: {ok}", o.language()));
                    out["ocr"] = json!({ "language": o.language(), "ms": t, "ok": ok, "text": text });
                }
                Err(e) => out["ocr"] = json!({ "error": e }),
            }
        }
        Err(e) => out["ocr"] = json!({ "error": e }),
    }

    // ---- PDF: extraction (child process), rendering + OCR, extractive summary
    let pdf = std::env::temp_dir().join("GalaxyIndex-bench.pdf");
    if std::fs::write(&pdf, sample_pdf()).is_ok() {
        let t = Instant::now();
        let x = crate::extract::extract(&pdf, false, std::time::Duration::from_secs(30), &|| false);
        let extract_ms = ms(t);
        let render = crate::ocr::Ocr::new().and_then(|o| crate::ocr::Pdf::open(&pdf).and_then(|d| { let t = Instant::now(); d.ocr_page(&o, 0, 150.0).map(|s| (s, ms(t))) }));
        let t = Instant::now();
        let summary = crate::summarize::extractive(SAMPLE_DE);
        let sum_ms = ms(t);
        say(&format!("PDF: extract {extract_ms:.0} ms ({}), page render+OCR {:?} ms, extractive summary {sum_ms:.1} ms",
            if x.as_ref().is_ok_and(|x| x.text.contains("Galaxy")) { "ok" } else { "FAILED" }, render.as_ref().map(|r| r.1).ok()));
        out["pdf"] = json!({ "extract_ms": extract_ms, "extract_ok": x.as_ref().is_ok_and(|x| x.text.contains("Galaxy")), "extract_error": x.err(),
            "render_ocr_ms_per_page": render.as_ref().ok().map(|r| r.1), "render_ocr_ok": render.as_ref().is_ok_and(|r| r.0.contains("Galaxy")),
            "extractive_ms": sum_ms, "extractive_summary": summary });
        let _ = std::fs::remove_file(&pdf);
    }

    // ---- LLMs
    let mut llm = serde_json::Map::new();
    for pack in ["llm-small", "llm-base"] {
        if !crate::models::llm::Llm::installed(pack) { continue; }
        say(&format!("{pack}: summarizing the bundled German text …"));
        match crate::models::llm::Llm::load(pack) {
            Ok((mut l, load)) => {
                // raw generation (also when the copy check would reject it) for speed + the check itself
                let (system, user) = crate::summarize::llm_messages(SAMPLE_DE, "de");
                match l.complete(&system, &user, 96, &|| false) {
                    Ok((raw, st)) => {
                        let text = crate::summarize::trim_to_sentence(&raw);
                        let copy = crate::summarize::copy_ratio(&text, SAMPLE_DE);
                        let ok = copy <= 0.5 && text.chars().count() >= 20;
                        say(&format!("  load {load:.0} ms, prompt {:.1} tok/s, generation {:.1} tok/s, copy ratio {copy:.2} → summary_ok {ok}", st.prompt_tok_s, st.gen_tok_s));
                        llm.insert(pack.into(), json!({ "model": l.name, "load_ms": crate::perf::round1(load), "prompt_tokens": st.prompt_tokens,
                            "prompt_tok_s": crate::perf::round1(st.prompt_tok_s), "gen_tokens": st.gen_tokens, "gen_tok_s": crate::perf::round1(st.gen_tok_s),
                            "summary": text, "copy_ratio": copy, "summary_ok": ok }));
                    }
                    Err(e) => { llm.insert(pack.into(), json!({ "error": e })); }
                }
            }
            Err(e) => { llm.insert(pack.into(), json!({ "error": e })); }
        }
    }
    let base_fast = llm.get("llm-base").and_then(|v| v["gen_tok_s"].as_f64()).is_some_and(|t| t >= 5.0);
    out["llm_default"] = json!(if base_fast { "llm-base" } else if llm.contains_key("llm-small") { "llm-small" } else { "none" });
    out["llm"] = Value::Object(llm);

    // ---- search latency on the real index
    let mut core = crate::search::Core::open();
    if core.images.count() > 0 || !core.texts.recs.is_empty() {
        let t = Instant::now();
        core.load_encoders(true);
        let load = ms(t);
        let t = Instant::now();
        let first = core.search("cat on a tree", &[], 30).map(|h| h.len());
        let first_ms = ms(t);
        let t = Instant::now();
        for q in ["Katze auf einem Baum", "sunset at the beach", "receipt", "Rechnung"] { let _ = core.search(q, &[], 30); }
        let warm = t.elapsed().as_secs_f64() * 1000.0 / 4.0;
        say(&format!("search: {} photos, {} documents indexed: encoders {load:.0} ms, first query {first_ms:.0} ms, then {warm:.0} ms", core.images.count(), core.texts.recs.len()));
        out["search"] = json!({ "photos": core.images.count(), "texts": core.texts.recs.len(), "encoder_load_ms": load, "first_query_ms": first_ms,
            "warm_query_ms": crate::perf::round1(warm), "hits": first.ok() });
    }
    let (_, peak) = crate::sys::memory_mb();
    out["ram_peak_mb"] = json!(crate::perf::round1(peak));
    out["total_s"] = json!(crate::perf::round1(t_all.elapsed().as_secs_f64()));
    crate::paths::ensure();
    let _ = std::fs::write(crate::paths::bench_file(), serde_json::to_string_pretty(&out).unwrap());
    say(&format!("best backend: {}  → {}", out["best_backend"], crate::paths::bench_file().display()));
    out
}

/// Fastest passing CPU backend; the GPU only if ≥ 1.5× faster than it (it heats a thin laptop), the
/// AI chip whenever it is faster (it also takes the load off the CPU at a fraction of the energy).
/// "Passing" already includes cosine ≥ 0.98 for the AI chip. On a PC with a discrete GPU or without a
/// battery (the desktop) the GPU only has to be faster.
fn choose_backend(passed: &[(f64, String)]) -> Option<String> {
    let fastest = |f: &dyn Fn(&str) -> bool| passed.iter().filter(|(_, b)| f(b)).min_by(|a, b| a.0.total_cmp(&b.0)).cloned();
    let cpu = fastest(&|b| runs_on(b) == "CPU");
    let npu = fastest(&|b| runs_on(b).starts_with("NPU"));
    let gpu = fastest(&|b| runs_on(b).starts_with("GPU"));
    let Some(c) = cpu else { return npu.or(gpu).map(|x| x.1) };
    if let Some(d) = npu && d.0 < c.0 { return Some(d.1); }
    let gpu_factor = if crate::sys::discrete_gpu() || crate::sys::no_battery() { 1.0 } else { 1.5 };
    if let Some(g) = gpu && g.0 * gpu_factor < c.0 { return Some(g.1); }
    Some(c.1)
}

#[cfg(target_arch = "aarch64")]
fn snpe_detail(b: &str) -> Option<String> {
    b.starts_with("snpe").then(|| crate::models::snpe::info().unwrap_or_else(|| format!("libcdsprpc: {:?}", crate::models::snpe::find_cdsprpc())))
}
#[cfg(not(target_arch = "aarch64"))]
fn snpe_detail(_: &str) -> Option<String> { None }

fn runs_on(b: &str) -> &'static str {
    match b { "ort-dml" if crate::sys::discrete_gpu() => "GPU (discrete)", "ort-dml" | "snpe-gpu" => "GPU", "ort-qnn" | "snpe-dsp" | "snpe-aip" => "NPU", _ => "CPU" }
}

/// A German text of the kind the user files away (an invoice letter), used for summaries and LLM speed.
pub const SAMPLE_DE: &str = "Sehr geehrter Herr Muster, vielen Dank für Ihren Auftrag vom 3. Dezember. \
Wie besprochen haben wir die Waschmaschine in Ihrer Wohnung in Musterstadt am 12. Dezember repariert. \
Dabei wurde die defekte Laugenpumpe ausgetauscht und der Flusensieb gereinigt. \
Die Maschine wurde anschließend in einem vollständigen Waschgang getestet und funktioniert wieder einwandfrei. \
Für die Reparatur berechnen wir Ihnen 89,00 Euro Arbeitszeit sowie 46,50 Euro für das Ersatzteil. \
Der Gesamtbetrag beläuft sich damit auf 135,50 Euro inklusive Mehrwertsteuer. \
Bitte überweisen Sie den Betrag innerhalb von 14 Tagen auf das unten angegebene Konto. \
Auf die ausgetauschte Pumpe gewähren wir zwölf Monate Garantie. \
Sollten Sie Fragen zur Rechnung haben, erreichen Sie uns werktags von 8 bis 17 Uhr telefonisch. \
Wir bedanken uns für Ihr Vertrauen und wünschen Ihnen schöne Feiertage.";

/// A one-page PDF with real text (Helvetica, WinAnsi), built with correct xref offsets.
fn sample_pdf() -> Vec<u8> {
    let text = ["Cosmos Index Testdokument", "Die Waschmaschine wurde am 12. Dezember repariert.", "Der Gesamtbetrag betraegt 135,50 Euro."];
    let mut stream = String::from("BT /F1 18 Tf 72 720 Td ");
    for (i, t) in text.iter().enumerate() {
        if i > 0 { stream.push_str("0 -30 Td "); }
        stream.push_str(&format!("({}) Tj ", t.replace('(', "\\(").replace(')', "\\)")));
    }
    stream.push_str("ET");
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
    ];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs { pdf.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes()); }
    pdf.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    pdf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_measurement_belongs_to_its_processor() {
        let new = json!({ "cpu": "Snapdragon X", "best_backend": "ort-qnn" });
        assert!(belongs_here(&new, "Snapdragon X", true) && !belongs_here(&new, "Ryzen", false));
        let old = json!({ "best_backend": "ort-cpu" });
        assert!(belongs_here(&old, "Snapdragon 8cx", false) && !belongs_here(&old, "Snapdragon X", true));
    }

    #[test]
    fn ai_chip_only_when_faster() {
        let p = |v: &[(f64, &str)]| choose_backend(&v.iter().map(|x| (x.0, x.1.to_string())).collect::<Vec<_>>());
        assert_eq!(p(&[(40.0, "candle-cpu"), (30.0, "ort-cpu"), (6.0, "ort-qnn")]).as_deref(), Some("ort-qnn"));
        assert_eq!(p(&[(40.0, "candle-cpu"), (30.0, "ort-cpu"), (31.0, "ort-qnn")]).as_deref(), Some("ort-cpu"));
        assert_eq!(p(&[(40.0, "candle-cpu")]).as_deref(), Some("candle-cpu"));
        assert_eq!(p(&[]), None);
    }

    #[test]
    fn more_threads_must_pay_off() {
        assert_eq!(choose_threads(&[(6, 50.0), (8, 40.0), (10, 38.0)]), Some(8));
        assert_eq!(choose_threads(&[(6, 50.0), (8, 48.0), (10, 40.0)]), Some(10));
        assert_eq!(choose_threads(&[(4, 50.0), (6, 60.0)]), Some(4));
        assert_eq!(choose_threads(&[]), None);
        assert_eq!(thread_steps(12, 8, true, true, false), [6, 8, 10]); // Snapdragon X Elite
        assert_eq!(thread_steps(12, 8, true, true, true), [4, 6, 8, 10]);
        assert_eq!(thread_steps(8, 8, false, true, true), [4, 6]);
        assert!(thread_steps(8, 4, true, false, false).is_empty()); // Snapdragon 8cx
    }
}
