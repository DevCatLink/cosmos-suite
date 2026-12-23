//! Splitting an app's UninstallString into the program and its arguments, the way Windows' own
//! "Apps" page starts it (quoted path, or everything up to ".exe", or up to the first space).

pub fn split_command(cmd: &str) -> (String, String) {
    let c = cmd.trim();
    if let Some(rest) = c.strip_prefix('"') {
        if let Some(end) = rest.find('"') { return (rest[..end].to_string(), rest[end + 1..].trim().to_string()); }
    }
    let lower = c.to_lowercase();
    if let Some(i) = lower.find(".exe") { return (c[..i + 4].to_string(), c[i + 4..].trim().to_string()); }
    match c.split_once(' ') { Some((a, b)) => (a.to_string(), b.trim().to_string()), None => (c.to_string(), String::new()) }
}

/// A Windows computer name Cosmos Settings accepts: 1–15 letters, digits or hyphens, not only
/// digits, no hyphen at either end.
pub fn valid_pc_name(n: &str) -> bool {
    (1..=15).contains(&n.len()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !n.chars().all(|c| c.is_ascii_digit()) && !n.starts_with('-') && !n.ends_with('-')
}

/// Windows Update active hours "8-17" → (8, 17): both hours 0–23, 1–18 h apart (Windows' limit).
pub fn parse_hours(v: &str) -> Option<(u32, u32)> {
    let (a, b) = v.split_once('-')?;
    let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
    if a >= 24 || b >= 24 { return None; }
    let span = (b + 24 - a) % 24;
    (1..=18).contains(&span).then_some((a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstall_strings() {
        assert_eq!(split_command(r#""C:\Program Files\Git\unins000.exe""#), (r"C:\Program Files\Git\unins000.exe".into(), "".into()));
        assert_eq!(split_command(r#""C:\x y\un.exe" /a /b"#), (r"C:\x y\un.exe".into(), "/a /b".into()));
        assert_eq!(split_command("MsiExec.exe /X{1234-5678}"), ("MsiExec.exe".into(), "/X{1234-5678}".into()));
        assert_eq!(split_command(r"C:\Program Files\App\Uninstall.EXE --remove"), (r"C:\Program Files\App\Uninstall.EXE".into(), "--remove".into()));
        assert_eq!(split_command("rundll32 shell32.dll"), ("rundll32".into(), "shell32.dll".into()));
    }

    #[test]
    fn active_hours() {
        assert_eq!(parse_hours("8-17"), Some((8, 17)));
        assert_eq!(parse_hours("22-6"), Some((22, 6)));
        assert_eq!(parse_hours("8-8"), None);
        assert_eq!(parse_hours("6-1"), None); // 19 h
        assert_eq!(parse_hours("24-3"), None);
        assert_eq!(parse_hours("x"), None);
    }

    #[test]
    fn pc_names() {
        assert!(valid_pc_name("GalaxyBookS"));
        assert!(valid_pc_name("Galaxy-Book-1"));
        assert!(!valid_pc_name(""));
        assert!(!valid_pc_name("1234"));
        assert!(!valid_pc_name("-book"));
        assert!(!valid_pc_name("a name"));
        assert!(!valid_pc_name("ThisNameIsTooLong1"));
        assert!(!valid_pc_name("Bücher"));
    }
}
