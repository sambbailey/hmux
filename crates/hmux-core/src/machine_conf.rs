//! This machine's own settings, shared by every checkout and by the check
//! scripts: `~/.config/hmux/machine.conf`, on macOS and Linux, read and never
//! run. See docs/machine-settings.md. An example:
//!
//! ```text
//! # ~/.config/hmux/machine.conf
//! HMUX_CHECKS_NIGHT_START=23:00
//! HMUX_CHECKS_NIGHT_END=07:00
//! HMUX_FULL_RUNS=1
//! HMUX_DISK_STOP_GB=20
//! ```
//!
//! The disk limits it sets are read in [`crate::disk::limits`].

use std::path::{Path, PathBuf};

use anyhow::Context;

/// Names another settings file.
pub const PATH_ENV: &str = "HMUX_MACHINE_CONF";

/// The environment variable `key`, when set and not empty.
pub fn env_value(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

/// Where the settings file is.
pub fn path() -> Option<PathBuf> {
    env_value(PATH_ENV).map(PathBuf::from).or_else(|| {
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
        .rfind(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// The setting `key`: the environment variable when not empty, else the file's.
pub fn value(key: &str) -> Option<String> {
    env_value(key).or_else(|| value_in(&std::fs::read_to_string(path()?).ok()?, key))
}

/// Whether `line` (without its ending) sets `key`.
fn sets(line: &str, key: &str) -> bool {
    let line = line.trim();
    !line.starts_with('#') && line.split_once('=').is_some_and(|(k, _)| k.trim() == key)
}

/// `line` without its line ending.
fn body(line: &str) -> &str {
    line.strip_suffix('\n')
        .map_or(line, |l| l.strip_suffix('\r').unwrap_or(l))
}

/// `text` with `key` set to `value`: the last line that sets it is replaced,
/// keeping its line ending, or `KEY=value` is added at the end. Every other
/// byte stays.
pub fn with_value(text: &str, key: &str, value: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    match lines.iter().rposition(|l| sets(body(l), key)) {
        Some(i) => {
            let line = lines[i];
            let ending = &line[body(line).len()..];
            let mut out = String::with_capacity(text.len() + value.len());
            for (j, l) in lines.iter().enumerate() {
                if j == i {
                    out.push_str(&format!("{key}={value}{ending}"));
                } else {
                    out.push_str(l);
                }
            }
            out
        }
        None => {
            let mut out = text.to_string();
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&format!("{key}={value}\n"));
            out
        }
    }
}

/// Set `key` to `value` in the settings file at `path`, keeping the rest of
/// it. A missing file counts as empty; one that cannot be read is left alone.
/// A link stays a link: the file it points to is replaced.
pub fn save(path: &Path, key: &str, value: &str) -> anyhow::Result<()> {
    let (text, target) = match std::fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes)
                .with_context(|| format!("{} is not UTF-8 text", path.display()))?;
            let target = std::fs::canonicalize(path)
                .with_context(|| format!("resolving {}", path.display()))?;
            (text, target)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), path.to_path_buf()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    crate::atomic::write(&target, with_value(&text, key, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_value_replaces_the_last_line_and_keeps_the_rest() {
        let text = "# notes\nA=1\nB=2\n  A = 3 \n# end\n";
        assert_eq!(
            with_value(text, "A", "5"),
            "# notes\nA=1\nB=2\nA=5\n# end\n"
        );
    }

    #[test]
    fn with_value_ignores_a_commented_out_key() {
        assert_eq!(with_value("# A=1\n", "A", "2"), "# A=1\nA=2\n");
    }

    #[test]
    fn with_value_appends_to_an_empty_or_unfinished_file() {
        assert_eq!(with_value("", "A", "2"), "A=2\n");
        assert_eq!(with_value("B=1", "A", "2"), "B=1\nA=2\n");
        assert_eq!(with_value("A=1", "A", "2"), "A=2");
    }

    #[test]
    fn with_value_keeps_crlf() {
        assert_eq!(
            with_value("B=1\r\nA=1\r\nC=3\r\n", "A", "2"),
            "B=1\r\nA=2\r\nC=3\r\n"
        );
    }

    #[test]
    fn save_creates_a_missing_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub/machine.conf");
        save(&p, "A", "2").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "A=2\n");
    }

    #[test]
    fn save_keeps_a_link() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real.conf");
        let link = d.path().join("machine.conf");
        std::fs::write(&real, "# mine\nA=1\n").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        save(&link, "A", "2").unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "# mine\nA=2\n");
    }

    #[test]
    fn save_leaves_a_file_it_cannot_read() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("machine.conf");
        let bytes = b"A=1\n\xff\xfe\n";
        std::fs::write(&p, bytes).unwrap();
        assert!(save(&p, "A", "2").is_err());
        assert_eq!(std::fs::read(&p).unwrap(), bytes);
    }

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
