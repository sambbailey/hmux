//! The window Claude Code compacts in: what hmux starts it with, and what
//! it uses by itself.
//! <https://code.claude.com/docs/en/model-config.md#set-the-auto-compact-window>

use std::path::Path;

use serde_json::Value;

use crate::models::window_key;
use crate::settings::Settings;

/// The window Claude Code compacts in; over its saved setting, command and flag.
pub const WINDOW_ENV: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";

/// Compact at this percent of the window; it never compacts later than by itself.
pub const PERCENT_ENV: &str = "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE";

/// Claude Code's own window on `auto`, on current models with a native 1M one.
const DEFAULT_ON_1M: u64 = 400_000;

/// What Claude Code keeps free: with a 400k window it compacts at about 367k.
const RESERVE: u64 = 33_000;

/// The smallest window Claude Code takes.
const MIN_WINDOW: u64 = 100_000;

/// What a Claude process is started with so it compacts mid-turn as hmux's
/// Settings ask. Nothing on Auto, and nothing with hmux's auto-compact off:
/// either could make it compact earlier than it would by itself.
pub fn launch_env(s: &Settings) -> Vec<(String, String)> {
    let Some(window) = s.context_window.filter(|_| s.auto_compact) else {
        return Vec::new();
    };
    let mut env = vec![(WINDOW_ENV.to_string(), window.to_string())];
    let at = u64::from(s.auto_compact_threshold);
    if window * at / 100 < window.saturating_sub(RESERVE) {
        env.push((PERCENT_ENV.to_string(), at.to_string()));
    }
    env
}

/// The window Claude Code compacts `model` in, as far as hmux can know it.
/// `files` are the settings files its session loads, lowest precedence first;
/// `model_window` the model's context window; `used` the tokens in the
/// context; `picked` the window Settings has.
pub fn in_use(
    files: &[impl AsRef<Path>],
    model: Option<&str>,
    model_window: u64,
    used: u64,
    picked: Option<u64>,
) -> u64 {
    let model = model.map(bare);
    let (mut env, mut saved) = (None, None);
    for file in files {
        let Some(v) = std::fs::read(file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        else {
            continue;
        };
        env = v["env"][WINDOW_ENV].as_str().and_then(tokens).or(env);
        let per_model = model.as_deref().and_then(|m| {
            v["modelSettings"]
                .as_object()?
                .iter()
                .find(|(k, _)| bare(k) == m)?
                .1["autoCompactWindow"]
                .as_u64()
        });
        saved = per_model.or(v["autoCompactWindow"].as_u64()).or(saved);
    }
    if let Some(set) = env.or(picked).or(saved) {
        return set.min(model_window);
    }
    let auto = match model {
        Some(m) if model_window >= 1_000_000 && compacts_early(&m) => DEFAULT_ON_1M,
        _ => model_window,
    };
    // Past it, Claude Code has raised the window (a long conversation resumed,
    // a very large system prompt).
    if used > auto {
        model_window
    } else {
        auto
    }
}

/// A model id without its date or `[1m]`.
fn bare(model: &str) -> String {
    let key = window_key(model);
    key.split('[').next().unwrap_or_default().to_string()
}

/// Opus 4.7, Sonnet 5 and later; older 1M models compact at their limit.
fn compacts_early(model: &str) -> bool {
    model.starts_with("claude-")
        && !["-4", "-4-0", "-4-1", "-4-5", "-4-6"]
            .iter()
            .any(|old| model.ends_with(old))
}

/// The variable's value as Claude Code reads it: `200000`, `200k`, `1M`.
fn tokens(value: &str) -> Option<u64> {
    let v = value.trim().to_ascii_lowercase();
    let (number, unit) = match v.strip_suffix('k') {
        Some(n) => (n, 1_000),
        None => match v.strip_suffix('m') {
            Some(n) => (n, 1_000_000),
            None => (v.as_str(), 1),
        },
    };
    let n: u64 = number.parse().ok()?;
    Some(n.saturating_mul(unit).max(MIN_WINDOW))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(window: Option<u64>, auto_compact: bool, at: u8) -> Vec<(String, String)> {
        launch_env(&Settings {
            context_window: window,
            auto_compact,
            auto_compact_threshold: at,
            ..Settings::default()
        })
    }

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_picked_window_is_passed_and_auto_is_not() {
        assert_eq!(
            picked(Some(400_000), true, 95),
            pairs(&[(WINDOW_ENV, "400000")])
        );
        assert_eq!(picked(None, true, 50), pairs(&[]));
    }

    #[test]
    fn a_compact_at_below_claudes_own_point_is_passed() {
        // 400k compacts at 367k by itself, 200k at 167k.
        assert_eq!(
            picked(Some(400_000), true, 90),
            pairs(&[(WINDOW_ENV, "400000"), (PERCENT_ENV, "90")])
        );
        assert_eq!(
            picked(Some(200_000), true, 85),
            pairs(&[(WINDOW_ENV, "200000")])
        );
        assert_eq!(
            picked(Some(200_000), true, 80),
            pairs(&[(WINDOW_ENV, "200000"), (PERCENT_ENV, "80")])
        );
    }

    #[test]
    fn auto_compact_off_passes_nothing() {
        assert_eq!(picked(Some(200_000), false, 50), pairs(&[]));
    }

    struct Files {
        dir: tempfile::TempDir,
    }
    impl Files {
        fn new() -> Self {
            Files {
                dir: tempfile::tempdir().unwrap(),
            }
        }
        fn write(&self, name: &str, json: &str) -> std::path::PathBuf {
            let p = self.dir.path().join(name);
            std::fs::write(&p, json).unwrap();
            p
        }
    }

    fn used_window(
        files: &[std::path::PathBuf],
        model: &str,
        size: u64,
        used: u64,
        picked: Option<u64>,
    ) -> u64 {
        in_use(files, Some(model), size, used, picked)
    }

    #[test]
    fn a_picked_window_is_capped_at_the_models() {
        assert_eq!(
            used_window(&[], "claude-opus-5-5", 1_000_000, 0, Some(400_000)),
            400_000
        );
        assert_eq!(
            used_window(&[], "claude-haiku-4-5", 200_000, 0, Some(1_000_000)),
            200_000
        );
    }

    #[test]
    fn auto_is_claude_codes_default_for_the_model() {
        for m in [
            "claude-opus-5-5",
            "claude-sonnet-5",
            "claude-opus-4-7",
            "claude-fable-5-2[1m]",
        ] {
            assert_eq!(used_window(&[], m, 1_000_000, 0, None), 400_000, "{m}");
        }
        // Older models with extended context compact at their limit.
        for m in ["claude-opus-4-6[1m]", "claude-sonnet-4-5-20250929"] {
            assert_eq!(used_window(&[], m, 1_000_000, 0, None), 1_000_000, "{m}");
        }
        assert_eq!(
            used_window(&[], "claude-haiku-4-5", 200_000, 0, None),
            200_000
        );
        assert_eq!(
            used_window(&[], "my-gateway", 1_000_000, 0, None),
            1_000_000
        );
    }

    #[test]
    fn a_context_past_the_default_means_claude_uses_the_whole_model() {
        // A conversation resumed past 400k runs to 1M until it compacts.
        assert_eq!(
            used_window(&[], "claude-opus-5-5", 1_000_000, 447_000, None),
            1_000_000
        );
    }

    #[test]
    fn auto_reads_the_saved_window_the_way_claude_does() {
        let f = Files::new();
        let user = f.write(
            "user.json",
            r#"{"autoCompactWindow": 300000,
                "modelSettings": {"claude-opus-5-5": {"autoCompactWindow": 1000000}}}"#,
        );
        let all = [user.clone()];
        assert_eq!(
            used_window(&all, "claude-opus-5-5-20261101", 1_000_000, 0, None),
            1_000_000
        );
        assert_eq!(
            used_window(&all, "claude-sonnet-5-5", 1_000_000, 0, None),
            300_000
        );
        assert_eq!(
            used_window(&all, "claude-haiku-4-5", 200_000, 0, None),
            200_000
        );
        // A project's file wins over the user's.
        let project = f.write("project.json", r#"{"autoCompactWindow": 500000}"#);
        let all = [user, project, f.dir.path().join("absent.json")];
        assert_eq!(
            used_window(&all, "claude-opus-5-5", 1_000_000, 0, None),
            500_000
        );
        // The picked window is passed in the environment, over every saved one.
        assert_eq!(
            used_window(&all, "claude-opus-5-5", 1_000_000, 0, Some(200_000)),
            200_000
        );
    }

    #[test]
    fn a_window_in_the_settings_env_wins_over_the_picked_one() {
        // Claude Code puts a settings file's `env` over the launch environment.
        let f = Files::new();
        let user = f.write(
            "u.json",
            r#"{"env": {"CLAUDE_CODE_AUTO_COMPACT_WINDOW": "600k"}}"#,
        );
        assert_eq!(
            used_window(&[user], "claude-opus-5-5", 1_000_000, 0, Some(200_000)),
            600_000
        );
        let bad = f.write(
            "b.json",
            r#"{"env": {"CLAUDE_CODE_AUTO_COMPACT_WINDOW": "lots"}}"#,
        );
        assert_eq!(
            used_window(&[bad], "claude-opus-5-5", 1_000_000, 0, Some(200_000)),
            200_000
        );
        let small = f.write(
            "s.json",
            r#"{"env": {"CLAUDE_CODE_AUTO_COMPACT_WINDOW": "200"}}"#,
        );
        assert_eq!(
            used_window(&[small], "claude-opus-5-5", 1_000_000, 0, None),
            100_000
        );
        let broken = f.write("x.json", "not json");
        assert_eq!(
            used_window(&[broken], "claude-opus-5-5", 1_000_000, 0, None),
            400_000
        );
    }
}
