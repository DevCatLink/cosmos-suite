//! The undo journal's merge rules: one entry per setting, and repeated changes of the same
//! setting keep the value from *before the first change*.

/// Add `new` changes to an entry: a target already recorded keeps its original "before" value,
/// targets not seen yet are appended.
pub fn merge_changes<T>(existing: &mut Vec<T>, new: Vec<T>, same_target: impl Fn(&T, &T) -> bool) {
    for c in new {
        if !existing.iter().any(|o| same_target(o, &c)) { existing.push(c); }
    }
}

/// "A: x → y" then "A: y → z" becomes "A: x → z"; labels without an arrow take the new one.
pub fn merge_label(old: &str, new: &str) -> String {
    match (old.split_once(" → "), new.rsplit_once(" → ")) {
        (Some((from, _)), Some((_, to))) => format!("{from} → {to}"),
        _ => new.to_string(),
    }
}

/// Two settings-file changes touch the same thing when they edit the same key of the same app's file.
pub fn same_cfg_target(app_a: &str, path_a: &[String], app_b: &str, path_b: &[String]) -> bool {
    app_a.eq_ignore_ascii_case(app_b) && path_a == path_b
}

/// The entry "Undo last change" puts back: the most recent one that isn't waiting for UAC.
/// `entries` = (id, when, pending).
pub fn last_entry(entries: &[(u64, u64, bool)]) -> Option<u64> {
    entries.iter().filter(|e| !e.2).max_by_key(|e| (e.1, e.0)).map(|e| e.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Clone)]
    struct C { target: &'static str, prev: i32 }

    #[test]
    fn first_prev_wins() {
        let mut e = vec![C { target: "size", prev: 48 }];
        merge_changes(&mut e, vec![C { target: "size", prev: 56 }, C { target: "align", prev: 0 }], |a, b| a.target == b.target);
        assert_eq!(e, vec![C { target: "size", prev: 48 }, C { target: "align", prev: 0 }]);
    }

    #[test]
    fn labels_chain() {
        assert_eq!(merge_label("Size: Medium → Large", "Size: Large → Small"), "Size: Medium → Small");
        assert_eq!(merge_label("Pins changed", "Size: Large → Small"), "Size: Large → Small");
        assert_eq!(merge_label("Size: Medium → Large", "Pins changed"), "Pins changed");
    }

    #[test]
    fn cfg_targets() {
        let p = |s: &str| s.split('.').map(String::from).collect::<Vec<_>>();
        assert!(same_cfg_target("Taskbar", &p("size"), "taskbar", &p("size")));
        assert!(!same_cfg_target("Taskbar", &p("size"), "Desktop", &p("size")));
        assert!(!same_cfg_target("Desktop", &p("wallpaper.mode"), "Desktop", &p("wallpaper.video")));
    }

    #[test]
    fn last_skips_pending() {
        assert_eq!(last_entry(&[(1, 100, false), (2, 300, true), (3, 200, false)]), Some(3));
        assert_eq!(last_entry(&[(1, 100, false), (4, 100, false)]), Some(4));
        assert_eq!(last_entry(&[(2, 300, true)]), None);
        assert_eq!(last_entry(&[]), None);
    }
}
