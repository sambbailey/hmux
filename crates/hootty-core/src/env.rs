//! Hootty's environment variables, with the pre-rename `AGMEN_*` names as
//! fallbacks: agent sessions started by Agmen keep `AGMEN_*` in their env
//! for as long as they run, and their hooks must still reach the app.

/// Current prefix.
pub const PREFIX: &str = "HOOTTY_";
/// Pre-rename prefix, read only as a fallback.
pub const LEGACY_PREFIX: &str = "AGMEN_";

/// `HOOTTY_<suffix>` if set and non-empty, else `AGMEN_<suffix>` if set and
/// non-empty.
pub fn var(suffix: &str) -> Option<String> {
    var_with(suffix, |k| std::env::var(k).ok())
}

/// Like [`var`] but returns the raw `OsString` (paths).
pub fn var_os(suffix: &str) -> Option<std::ffi::OsString> {
    [PREFIX, LEGACY_PREFIX]
        .iter()
        .filter_map(|p| std::env::var_os(format!("{p}{suffix}")))
        .find(|v| !v.is_empty())
}

/// [`var`] over an arbitrary lookup (testable without touching the process env).
pub fn var_with(suffix: &str, get: impl Fn(&str) -> Option<String>) -> Option<String> {
    [PREFIX, LEGACY_PREFIX]
        .iter()
        .filter_map(|p| get(&format!("{p}{suffix}")))
        .find(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> =
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn new_name_wins() {
        let g = lookup(&[("HOOTTY_SOCKET", "/new"), ("AGMEN_SOCKET", "/old")]);
        assert_eq!(var_with("SOCKET", g).as_deref(), Some("/new"));
    }

    #[test]
    fn legacy_name_is_a_fallback() {
        let g = lookup(&[("AGMEN_AGENT_ID", "a1")]);
        assert_eq!(var_with("AGENT_ID", g).as_deref(), Some("a1"));
    }

    #[test]
    fn empty_values_are_unset() {
        let g = lookup(&[("HOOTTY_SPOOL", ""), ("AGMEN_SPOOL", "/old")]);
        assert_eq!(var_with("SPOOL", &g).as_deref(), Some("/old"));
        let g = lookup(&[("HOOTTY_SPOOL", ""), ("AGMEN_SPOOL", "")]);
        assert_eq!(var_with("SPOOL", g), None);
        assert_eq!(var_with("SPOOL", lookup(&[])), None);
    }
}
