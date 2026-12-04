//! hmux's environment variables, with the pre-rename `MAVVY_*` and
//! `AGMEN_*` names as fallbacks: agent sessions started by Mavvy (or Agmen
//! before it) keep those in their env for as long as they run, and their
//! hooks must still reach the app.

/// Current prefix.
pub const PREFIX: &str = "HMUX_";
/// Pre-rename prefixes, newest first, read only as fallbacks.
pub const LEGACY_PREFIXES: [&str; 2] = ["MAVVY_", "AGMEN_"];

/// Every prefix in lookup order: current, then legacy newest first.
const PREFIXES: [&str; 3] = [PREFIX, LEGACY_PREFIXES[0], LEGACY_PREFIXES[1]];

/// The first non-empty of `HMUX_<suffix>`, `MAVVY_<suffix>`,
/// `AGMEN_<suffix>`.
pub fn var(suffix: &str) -> Option<String> {
    var_with(suffix, |k| std::env::var(k).ok())
}

/// Like [`var`] but returns the raw `OsString` (paths).
pub fn var_os(suffix: &str) -> Option<std::ffi::OsString> {
    PREFIXES
        .iter()
        .filter_map(|p| std::env::var_os(format!("{p}{suffix}")))
        .find(|v| !v.is_empty())
}

/// [`var`] over an arbitrary lookup (testable without touching the process env).
pub fn var_with(suffix: &str, get: impl Fn(&str) -> Option<String>) -> Option<String> {
    PREFIXES
        .iter()
        .filter_map(|p| get(&format!("{p}{suffix}")))
        .find(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn new_name_wins() {
        let g = lookup(&[("HMUX_SOCKET", "/new"), ("AGMEN_SOCKET", "/old")]);
        assert_eq!(var_with("SOCKET", g).as_deref(), Some("/new"));
    }

    #[test]
    fn legacy_name_is_a_fallback() {
        let g = lookup(&[("AGMEN_AGENT_ID", "a1")]);
        assert_eq!(var_with("AGENT_ID", g).as_deref(), Some("a1"));
        let g = lookup(&[("MAVVY_AGENT_ID", "m1")]);
        assert_eq!(var_with("AGENT_ID", g).as_deref(), Some("m1"));
    }

    #[test]
    fn lookup_order_is_hmux_mavvy_agmen() {
        let all = [
            ("HMUX_SOCKET", "/h"),
            ("MAVVY_SOCKET", "/m"),
            ("AGMEN_SOCKET", "/a"),
        ];
        assert_eq!(var_with("SOCKET", lookup(&all)).as_deref(), Some("/h"));
        assert_eq!(var_with("SOCKET", lookup(&all[1..])).as_deref(), Some("/m"));
        assert_eq!(var_with("SOCKET", lookup(&all[2..])).as_deref(), Some("/a"));
        let g = lookup(&[
            ("HMUX_SOCKET", ""),
            ("MAVVY_SOCKET", ""),
            ("AGMEN_SOCKET", "/a"),
        ]);
        assert_eq!(var_with("SOCKET", g).as_deref(), Some("/a"));
    }

    #[test]
    fn empty_values_are_unset() {
        let g = lookup(&[("HMUX_SPOOL", ""), ("AGMEN_SPOOL", "/old")]);
        assert_eq!(var_with("SPOOL", &g).as_deref(), Some("/old"));
        let g = lookup(&[("HMUX_SPOOL", ""), ("AGMEN_SPOOL", "")]);
        assert_eq!(var_with("SPOOL", g), None);
        assert_eq!(var_with("SPOOL", lookup(&[])), None);
    }
}
