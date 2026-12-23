//! Summaries.
//! - Extractive (instant, no model): TextRank over the document's sentences (Mihalcea & Tarau 2004:
//!   sentence graph weighted by shared content words, PageRank), lightly biased to the start
//!   because documents (letters, invoices, papers) front-load their point. 3–5 sentences, in the
//!   document's own language by construction.
//! - Abstractive: a local Qwen2.5 model (see `models::llm`), on demand or while indexing on AC.

use std::collections::HashSet;

/// Split into sentences (also at paragraph breaks: PDFs often have headings without full stops).
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split("\n\n") {
        let para = dehyphenate(para).split_whitespace().collect::<Vec<_>>().join(" ");
        let chars: Vec<char> = para.chars().collect();
        let mut start = 0;
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if matches!(c, '.' | '!' | '?' | '…') && i + 2 < chars.len() && chars[i + 1] == ' ' {
                let next = chars[i + 2];
                // not after a single letter/number ("z. B.", "Nr. 5", "3. Mai"): next must start a sentence
                let prev_word: String = chars[start..i].iter().rev().take_while(|c| !c.is_whitespace()).collect();
                let abbrev = prev_word.chars().count() <= 2 || prev_word.chars().all(|c| c.is_ascii_digit());
                if (next.is_uppercase() || next == '"' || next == '„') && !abbrev {
                    out.push(chars[start..=i].iter().collect::<String>().trim().to_string());
                    start = i + 2;
                }
            }
            i += 1;
        }
        let rest: String = chars[start.min(chars.len())..].iter().collect();
        if !rest.trim().is_empty() { out.push(rest.trim().to_string()); }
    }
    out
}

/// Undo PDF line-end hyphenation ("Rech-\nnung" → "Rechnung"); real compounds keep their hyphen
/// ("E-\nMail" → "E-Mail", continuation upper case); anything else is left alone.
fn dehyphenate(para: &str) -> std::borrow::Cow<'_, str> {
    if !para.contains("-\n") { return std::borrow::Cow::Borrowed(para); }
    let parts: Vec<&str> = para.split("-\n").collect();
    let mut out = String::with_capacity(para.len());
    let mut joined = false;
    for (i, part) in parts.iter().enumerate() {
        // after a join, the continuation's indentation would split the word again
        out.push_str(if joined { part.trim_start_matches([' ', '\t', '\r']) } else { part });
        let Some(next) = parts.get(i + 1) else { break };
        let after_letter = part.chars().last().is_some_and(char::is_alphabetic);
        let first = next.trim_start().chars().next();
        joined = after_letter && first.is_some_and(char::is_alphabetic);
        // lower case goes on: a split word; upper case: a real compound ("E-Mail", "Kunden-Service")
        if !joined { out.push_str("-\n"); } else if first.is_some_and(char::is_uppercase) { out.push('-'); }
    }
    std::borrow::Cow::Owned(out)
}

#[cfg(test)]
mod polish_tests {
    #[test]
    fn hyphens() {
        assert_eq!(super::dehyphenate("Die Rech-\n  nung kommt"), "Die Rechnung kommt");
        assert_eq!(super::dehyphenate("per E-\nMail"), "per E-Mail");
        assert_eq!(super::dehyphenate("1-\n2"), "1-\n2");
    }
}

/// Worth showing as a summary sentence? (not a header, page number or table row)
fn usable(s: &str) -> bool {
    let words = s.split_whitespace().count();
    let letters = s.chars().filter(|c| c.is_alphabetic()).count();
    (5..=70).contains(&words) && letters * 2 > s.chars().count()
}

/// 3–5 most central sentences, in document order.
pub fn extractive(text: &str) -> String {
    let all = sentences(text);
    let cand: Vec<(usize, &String)> = all.iter().enumerate().filter(|(_, s)| usable(s)).take(400).collect();
    if cand.is_empty() {
        // no proper sentences (a form, a slide deck): first lines instead
        return text.lines().map(str::trim).filter(|l| !l.is_empty()).take(4).collect::<Vec<_>>().join(" · ");
    }
    let bags: Vec<HashSet<String>> = cand.iter().map(|(_, s)| crate::lang::terms(s).into_iter().map(|w| stem(&w)).collect()).collect();
    let n = cand.len();
    let mut w = vec![0f32; n * n];
    for i in 0..n {
        for j in i + 1..n {
            let common = bags[i].intersection(&bags[j]).count() as f32;
            if common == 0.0 { continue; }
            let d = ((bags[i].len().max(2)) as f32).ln() + ((bags[j].len().max(2)) as f32).ln();
            let s = common / d;
            w[i * n + j] = s;
            w[j * n + i] = s;
        }
    }
    let out_sum: Vec<f32> = (0..n).map(|i| w[i * n..(i + 1) * n].iter().sum::<f32>()).collect();
    let mut r = vec![1.0f32 / n as f32; n];
    for _ in 0..40 {
        let mut nr = vec![0.15 / n as f32; n];
        for j in 0..n {
            if out_sum[j] == 0.0 { continue; }
            let share = 0.85 * r[j] / out_sum[j];
            for i in 0..n { nr[i] += w[j * n + i] * share; }
        }
        r = nr;
    }
    let total = all.len().max(1) as f32;
    let mut order: Vec<usize> = (0..n).collect();
    let score = |i: usize| r[i] * (1.0 + 0.35 * (1.0 - cand[i].0 as f32 / total));
    order.sort_by(|&a, &b| score(b).total_cmp(&score(a))); // total order: a NaN rank can't panic
    let k = (n / 12).clamp(3, 5).min(n);
    let mut pick: Vec<usize> = Vec::new();
    for i in order {
        if pick.len() >= k { break; }
        // skip near-duplicates of what we already have
        if pick.iter().any(|&p| { let c = bags[i].intersection(&bags[p]).count() as f32; c / (bags[i].len().min(bags[p].len()).max(1) as f32) > 0.7 }) { continue; }
        pick.push(i);
    }
    pick.sort_by_key(|&i| cand[i].0);
    let mut s = pick.iter().map(|&i| cand[i].1.as_str()).collect::<Vec<_>>().join(" ");
    if s.chars().count() > 900 {
        // cut at a word boundary, not mid-word
        let cut: String = s.chars().take(897).collect();
        s = match cut.rfind(' ') { Some(i) if i > 600 => cut[..i].trim_end_matches([',', ';', ':']).to_string(), _ => cut } + "…";
    }
    s
}

/// Crude stemmer shared by German and English: enough to match "Rechnungen" with "Rechnung".
fn stem(w: &str) -> String {
    let n = w.chars().count();
    if n <= 5 { return w.to_string(); }
    for suf in ["ungen", "ung", "en", "er", "es", "ing", "ed", "s", "e", "n"] {
        if let Some(s) = w.strip_suffix(suf) && s.chars().count() >= 4 { return s.to_string(); }
    }
    w.to_string()
}

/// The text given to the LLM: start of the document, then the most central later sentences, so a
/// 40-page PDF fits the small context we can afford on the CPU (~1200 tokens).
pub fn llm_input(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars { return text.to_string(); }
    let head: String = text.chars().take(max_chars * 2 / 3).collect();
    let rest: String = text.chars().skip(max_chars * 2 / 3).collect();
    let tail = extractive(&rest);
    let tail: String = tail.chars().take(max_chars / 3).collect();
    format!("{head}\n[…]\n{tail}")
}

/// (system, user) messages for the abstractive summary, in the document's language. The instruction
/// comes again *after* the document: small models otherwise just continue the document (seen on the
/// laptop: Qwen2.5-0.5B echoed a letter instead of summarizing it).
pub fn llm_messages(doc: &str, lang: &str) -> (String, String) {
    match lang {
        "de" => ("Du fasst Dokumente zusammen. Antworte in 2–3 kurzen Sätzen auf Deutsch, in eigenen Worten. \
                  Keine Anrede, keine Grußformel, nichts wörtlich abschreiben.".into(),
                 format!("Dokument:\n\"\"\"\n{doc}\n\"\"\"\n\nFasse dieses Dokument in 2–3 Sätzen zusammen: worum geht es, wer, wichtige Beträge und Daten.")),
        "en" | "" => ("You summarize documents. Answer in 2–3 short sentences in English, in your own words. \
                  No greeting, no sign-off, do not copy sentences.".into(),
                 format!("Document:\n\"\"\"\n{doc}\n\"\"\"\n\nSummarize this document in 2–3 sentences: what it is about, who, key amounts and dates.")),
        l => {
            let name = crate::lang::language_name(l);
            (format!("You summarize documents. Answer in 2–3 short sentences written in {name}, in your own words. Do not copy sentences."),
             format!("Document:\n\"\"\"\n{doc}\n\"\"\"\n\nSummarize this document in 2–3 sentences, in {name}."))
        }
    }
}

/// Share of the summary's word 4-grams that appear verbatim in the source (0..1). A real summary
/// paraphrases; > 0.5 means the model copied the document.
pub fn copy_ratio(summary: &str, source: &str) -> f32 {
    let grams = |t: &str| -> Vec<String> { let w = crate::lang::words(t); w.windows(4).map(|g| g.join(" ")).collect() };
    let s = grams(summary);
    if s.is_empty() { return 0.0; }
    let src: std::collections::HashSet<String> = grams(source).into_iter().collect();
    s.iter().filter(|g| src.contains(*g)).count() as f32 / s.len() as f32
}

/// Cut a generation that ran into the token limit back to its last complete sentence.
pub fn trim_to_sentence(s: &str) -> String {
    let s = s.trim();
    match s.rfind(['.', '!', '?']) { Some(i) if i > s.len() / 3 => s[..=i].to_string(), _ => s.to_string() }
}
