//! Language guess, word folding and stopwords (German/English first; others fall back gracefully).

/// Fold for matching: lowercase, umlauts/accents removed, ß → ss ("Düsseldorf" matches "dusseldorf").
pub fn fold(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' | 'à' | 'á' | 'â' | 'ã' | 'å' => o.push('a'),
            'ö' | 'ò' | 'ó' | 'ô' | 'õ' | 'ø' => o.push('o'),
            'ü' | 'ù' | 'ú' | 'û' => o.push('u'),
            'é' | 'è' | 'ê' | 'ë' => o.push('e'),
            'í' | 'ì' | 'î' | 'ï' => o.push('i'),
            'ç' => o.push('c'),
            'ñ' => o.push('n'),
            'ß' => o.push_str("ss"),
            c => o.push(c),
        }
    }
    o
}

/// Folded words separated by single spaces: what keyword search looks through. Nothing in it needs
/// escaping in JSON, so it can be searched inside the index file.
pub fn fold_words(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for w in fold(s).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        if !o.is_empty() { o.push(' '); }
        o.push_str(w);
    }
    o
}

/// Folded alphanumeric words.
pub fn words(s: &str) -> Vec<String> {
    fold(s).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

const DE: &[&str] = &["der", "die", "das", "und", "ist", "nicht", "ein", "eine", "einer", "einem", "einen", "zu", "den", "dem", "des", "mit",
    "von", "auf", "fur", "sich", "im", "in", "auch", "es", "an", "als", "wird", "werden", "wurde", "sind", "bei", "oder", "nach", "aus", "wie",
    "sie", "er", "wir", "ich", "ihr", "ihre", "ihnen", "uber", "durch", "noch", "nur", "bis", "kann", "vom", "zum", "zur", "dass", "so", "aber",
    "hat", "haben", "sein", "diese", "dieser", "dieses", "wenn", "am", "um", "man", "mehr", "sehr", "einen", "keine", "kein", "unter", "sowie"];
const EN: &[&str] = &["the", "and", "of", "to", "a", "in", "is", "that", "for", "it", "on", "with", "as", "was", "be", "by", "this", "are", "or",
    "at", "from", "an", "not", "have", "has", "had", "but", "which", "they", "you", "we", "he", "she", "his", "her", "their", "will", "would",
    "can", "been", "were", "all", "if", "there", "so", "no", "its", "into", "than", "then", "these", "those", "also", "our", "your", "more", "any"];
const FR: &[&str] = &["le", "la", "les", "et", "des", "est", "une", "un", "du", "que", "qui", "dans", "pour", "pas", "sur", "par", "avec", "au", "ce", "sont"];
const ES: &[&str] = &["el", "la", "los", "las", "y", "que", "del", "en", "un", "una", "por", "con", "para", "es", "se", "no", "su", "al", "lo", "como"];
const IT: &[&str] = &["il", "di", "che", "e", "la", "per", "un", "una", "non", "sono", "del", "della", "con", "gli", "le", "nel", "si", "da", "al", "come"];

/// Best guess among de/en/fr/es/it ("" when there's too little text).
pub fn detect(text: &str) -> &'static str {
    let mut counts = [0usize; 5];
    let mut n = 0;
    for w in words(text).into_iter().take(4000) {
        n += 1;
        for (i, list) in [DE, EN, FR, ES, IT].iter().enumerate() { if list.contains(&w.as_str()) { counts[i] += 1; } }
    }
    let (best, &c) = counts.iter().enumerate().max_by_key(|(_, c)| **c).unwrap();
    if n < 8 || c * 20 < n { return ""; }
    ["de", "en", "fr", "es", "it"][best]
}

pub fn is_stopword(w: &str) -> bool { DE.contains(&w) || EN.contains(&w) || FR.contains(&w) || ES.contains(&w) || IT.contains(&w) }

/// Content words of a query or sentence (folded, no stopwords, length ≥ 2).
pub fn terms(s: &str) -> Vec<String> {
    words(s).into_iter().filter(|w| w.chars().count() >= 2 && !is_stopword(w)).collect()
}

pub fn language_name(code: &str) -> &'static str {
    match code { "de" => "German", "en" => "English", "fr" => "French", "es" => "Spanish", "it" => "Italian", _ => "" }
}
