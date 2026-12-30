//! This machine's own settings, shared by every checkout and by the check
//! scripts: `~/.config/hmux/machine.conf`, on macOS and Linux, read and never
//! run. See docs/machine-settings.md. An example:
//!
//! ```text
//! # ~/.config/hmux/machine.conf
//! HMUX_CHECKS_NIGHT_START=23:00
//! HMUX_CHECKS_NIGHT_END=07:00
//! HMUX_FULL_RUNS=1
//! ```

use std::path::PathBuf;

/// Names another settings file.
pub const PATH_ENV: &str = "HMUX_MACHINE_CONF";

fn set(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

/// Where the settings file is.
pub fn path() -> Option<PathBuf> {
    set(PATH_ENV).map(PathBuf::from).or_else(|| {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/hmux/machine.conf"))
    })
}

/// The value of `key` in a settings file's text: `KEY=value` lines, spaces
/// around both ignored, `#` starting a comment line, the last line winning.
pub fn value_in(text: &str, key: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .filter(|(k, _)| k.trim() == key)
        .last()
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// The setting `key`: the environment variable when not empty, else the file's.
pub fn value(key: &str) -> Option<String> {
    set(key).or_else(|| value_in(&std::fs::read_to_string(path()?).ok()?, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_spaces_and_other_lines_are_skipped() {
        let text = "# A=1\n  # A=2\nnot a setting\n  A = 3  \n";
        assert_eq!(value_in(text, "A").as_deref(), Some("3"));
    }

    #[test]
    fn the_last_line_for_a_key_wins() {
        assert_eq!(value_in("A=1\nA=2\n", "A").as_deref(), Some("2"));
        assert_eq!(value_in("A=1\nA=\n", "A"), None);
    }

    #[test]
    fn only_the_whole_key_matches() {
        let text = "HMUX_FULL_RUNS_X=4\nHMUX_FULL_RUNS=2\n";
        assert_eq!(value_in(text, "HMUX_FULL_RUNS").as_deref(), Some("2"));
        assert_eq!(value_in("HMUX_FULL_RUNS_X=4\n", "HMUX_FULL_RUNS"), None);
        assert_eq!(value_in(text, "HMUX_FULL"), None);
    }
}
