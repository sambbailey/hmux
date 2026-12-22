//! Claude models: the default model for new agents (Settings → Agents), the
//! agent's last known model on restart, and how either becomes a
//! `--model <model>` flag next to the user's own `claude` flags. A model is
//! a family alias (`opus`) or a full id (`claude-fable-5-2`); the UI's list
//! of choices comes from the user's own Claude Code (see
//! `hmux_runtime::acp_runtime::claude_models`).

/// The aliases Claude Code accepts for `--model` and `/model`.
pub const ALIASES: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];

/// True for one of [`ALIASES`].
pub fn valid_alias(alias: &str) -> bool {
    ALIASES.contains(&alias)
}

/// True for a model `--model` can safely be given: one of [`ALIASES`] or a
/// full `claude-…` id (lowercase letters, digits, `.` and `-`; at most 64
/// characters after the prefix). Matches `validModelValue` in the UI.
pub fn valid_model(model: &str) -> bool {
    if valid_alias(model) {
        return true;
    }
    let Some(rest) = model.strip_prefix("claude-") else {
        return false;
    };
    rest.len() <= 63
        && rest.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && rest
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

/// The alias for a full model id (`claude-opus-5-5` → `opus`), if it names a
/// known family. Case-insensitive; `None` for anything else.
pub fn alias_for(model_id: &str) -> Option<&'static str> {
    let id = model_id.to_ascii_lowercase();
    ALIASES.into_iter().find(|a| id.contains(a))
}

/// True when the user's `claude` flags already choose a model
/// (`--model x` or `--model=x`).
pub fn has_model_flag(claude_args: &str) -> bool {
    claude_args
        .split_whitespace()
        .any(|t| t == "--model" || t.starts_with("--model="))
}

/// The model a new agent is explicitly launched with, for its
/// `model_choice`: the user's own `--model` flag in `claude_args` when it
/// is a [`valid_model`], else a valid `default_model`, else `None`
/// (Claude Code's default). Mirrors [`launch_args`] for a fresh agent.
pub fn initial_choice(claude_args: &str, default_model: Option<&str>) -> Option<String> {
    let mut words = claude_args.split_whitespace();
    while let Some(w) = words.next() {
        let flag = if w == "--model" {
            words.next()
        } else {
            w.strip_prefix("--model=")
        };
        if let Some(v) = flag {
            return valid_model(v).then(|| v.to_string());
        }
    }
    default_model.filter(|m| valid_model(m)).map(str::to_string)
}

/// The `claude` flags an agent launches with: the user's `claude_args`, plus
/// `--model <model>` for the agent's last known model (`last_model_id`, on
/// restart: the exact id when it is a [`valid_model`], else its family
/// alias) or else `default_model` — unless `claude_args` already has a
/// `--model` (the user's flags win) or neither gives a valid model.
pub fn launch_args(
    claude_args: &str,
    default_model: Option<&str>,
    last_model_id: Option<&str>,
) -> String {
    let args = claude_args.trim();
    if has_model_flag(args) {
        return args.to_string();
    }
    let alias = last_model_id
        .and_then(|id| {
            if valid_model(id) {
                Some(id)
            } else {
                alias_for(id)
            }
        })
        .or(default_model.filter(|m| valid_model(m)));
    match alias {
        Some(a) if args.is_empty() => format!("--model {a}"),
        Some(a) => format!("{args} --model {a}"),
        None => args.to_string(),
    }
}

/// Claude Code's effort levels (`--effort`, `/effort`), lowest first.
pub const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// True for one of [`EFFORT_LEVELS`].
pub fn valid_effort(level: &str) -> bool {
    EFFORT_LEVELS.contains(&level)
}

/// True when the user's `claude` flags already set an effort
/// (`--effort x` or `--effort=x`).
pub fn has_effort_flag(claude_args: &str) -> bool {
    claude_args
        .split_whitespace()
        .any(|t| t == "--effort" || t.starts_with("--effort="))
}

/// `args` plus `--effort <level>` for a valid `effort`, unless the user's own
/// flags already set one.
pub fn with_effort(args: &str, effort: Option<&str>) -> String {
    let args = args.trim();
    match effort.filter(|e| valid_effort(e)) {
        Some(e) if !has_effort_flag(args) => {
            if args.is_empty() {
                format!("--effort {e}")
            } else {
                format!("{args} --effort {e}")
            }
        }
        _ => args.to_string(),
    }
}

/// True when the user's `claude` flags already pass `--settings`.
pub fn has_settings_flag(claude_args: &str) -> bool {
    claude_args
        .split_whitespace()
        .any(|t| t == "--settings" || t.starts_with("--settings="))
}

/// `args` plus `--settings '{"theme":"dark"|"light"}'`: Claude Code's own
/// colour theme for this process only (nothing is written to the user's
/// Claude config). Left alone when the user's flags already pass `--settings`.
pub fn with_claude_theme(args: &str, dark: bool) -> String {
    let args = args.trim();
    if has_settings_flag(args) {
        return args.to_string();
    }
    let flag = if dark {
        "--settings '{\"theme\":\"dark\"}'"
    } else {
        "--settings '{\"theme\":\"light\"}'"
    };
    if args.is_empty() {
        flag.to_string()
    } else {
        format!("{args} {flag}")
    }
}

/// `args` plus `--teammate-mode tmux` (agent-team teammates as tmux panes),
/// unless the user's own flags already set a mode.
pub fn with_teammate_mode(args: &str) -> String {
    let args = args.trim();
    if args
        .split_whitespace()
        .any(|t| t == "--teammate-mode" || t.starts_with("--teammate-mode="))
    {
        return args.to_string();
    }
    if args.is_empty() {
        "--teammate-mode tmux".to_string()
    } else {
        format!("{args} --teammate-mode tmux")
    }
}

/// The key a model's context window is remembered under: the id
/// lowercased, without a `-YYYYMMDD` date suffix. A `[1m]` marker stays, as
/// that variant has its own window.
pub fn window_key(model_id: &str) -> String {
    let id = model_id.trim().to_ascii_lowercase();
    let (base, marker) = match id.find('[') {
        Some(i) => id.split_at(i),
        None => (id.as_str(), ""),
    };
    let base = match base.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => base,
    };
    format!("{base}{marker}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn claude_theme_flag_is_per_process_json() {
        assert_eq!(
            with_claude_theme("", false),
            "--settings '{\"theme\":\"light\"}'"
        );
        assert_eq!(
            with_claude_theme("--verbose", true),
            "--verbose --settings '{\"theme\":\"dark\"}'"
        );
    }

    #[test]
    fn claude_theme_flag_yields_to_the_users_settings_flag() {
        assert_eq!(
            with_claude_theme("--settings x.json", false),
            "--settings x.json"
        );
        assert_eq!(
            with_claude_theme("--settings=x.json -c", true),
            "--settings=x.json -c"
        );
    }

    use super::*;

    #[test]
    fn aliases_from_ids() {
        assert_eq!(alias_for("claude-opus-5-5"), Some("opus"));
        assert_eq!(alias_for("claude-sonnet-4-5-20250929"), Some("sonnet"));
        assert_eq!(alias_for("Claude-Haiku-4-5"), Some("haiku"));
        assert_eq!(alias_for("gpt-5"), None);
        assert_eq!(alias_for(""), None);
    }

    #[test]
    fn initial_choice_from_flags_else_default() {
        assert_eq!(initial_choice("", None), None);
        assert_eq!(
            initial_choice("", Some("claude-opus-5-5")).as_deref(),
            Some("claude-opus-5-5")
        );
        assert_eq!(initial_choice("", Some("gpt")), None, "invalid default");
        assert_eq!(
            initial_choice("--verbose --model sonnet", Some("opus")).as_deref(),
            Some("sonnet")
        );
        assert_eq!(
            initial_choice("--model=haiku", None).as_deref(),
            Some("haiku")
        );
        assert_eq!(
            initial_choice("--model weird", Some("opus")),
            None,
            "flag wins even if unknown"
        );
    }

    #[test]
    fn model_flag_detection() {
        assert!(has_model_flag("--model opus"));
        assert!(has_model_flag("--verbose --model=sonnet"));
        assert!(!has_model_flag("--verbose"));
        assert!(!has_model_flag("--models x"));
        assert!(!has_model_flag(""));
    }

    #[test]
    fn default_model_appended() {
        assert_eq!(launch_args("", Some("opus"), None), "--model opus");
        assert_eq!(
            launch_args(" --verbose ", Some("haiku"), None),
            "--verbose --model haiku"
        );
        assert_eq!(launch_args("--verbose", None, None), "--verbose");
        assert_eq!(launch_args("", None, None), "");
        assert_eq!(
            launch_args("", Some("gpt"), None),
            "",
            "invalid default ignored"
        );
        assert_eq!(
            launch_args("", Some("claude-fable-5-2"), None),
            "--model claude-fable-5-2"
        );
        assert_eq!(
            launch_args("", Some("claude-x; rm -rf"), None),
            "",
            "unsafe default ignored"
        );
    }

    #[test]
    fn model_validation() {
        for ok in [
            "opus",
            "sonnet",
            "haiku",
            "fable",
            "claude-opus-5-5",
            "claude-sonnet-5",
            "claude-haiku-4-5-20251001",
        ] {
            assert!(valid_model(ok), "{ok}");
        }
        for bad in [
            "",
            "default",
            "gpt-5",
            "claude-",
            "claude-Opus",
            "claude-x y",
            "claude-x;y",
            "claude-opus-5-5[1m]",
        ] {
            assert!(!valid_model(bad), "{bad}");
        }
        assert!(!valid_model(&format!("claude-{}", "a".repeat(64))));
    }

    #[test]
    fn claude_args_model_wins() {
        assert_eq!(
            launch_args("--model sonnet", Some("opus"), None),
            "--model sonnet"
        );
        assert_eq!(
            launch_args("--model=haiku -c", Some("opus"), Some("claude-opus-5-5")),
            "--model=haiku -c"
        );
    }

    #[test]
    fn last_model_beats_default() {
        assert_eq!(
            launch_args("", Some("opus"), Some("claude-haiku-4-5")),
            "--model claude-haiku-4-5"
        );
        assert_eq!(
            launch_args("", None, Some("claude-sonnet-4-5")),
            "--model claude-sonnet-4-5"
        );
        assert_eq!(
            launch_args("", None, Some("claude-opus-5-5[1m]")),
            "--model opus",
            "an id that isn't safe to pass → its family alias"
        );
        assert_eq!(
            launch_args("", Some("opus"), Some("some-custom-model")),
            "--model opus",
            "unknown last model → default"
        );
    }

    #[test]
    fn effort_levels_validate() {
        for ok in ["low", "medium", "high", "xhigh", "max"] {
            assert!(valid_effort(ok), "{ok}");
        }
        for bad in ["", "ultracode", "High", "high ", "extra", "--effort"] {
            assert!(!valid_effort(bad), "{bad:?}");
        }
    }

    #[test]
    fn effort_flag_detection() {
        assert!(has_effort_flag("--effort high"));
        assert!(has_effort_flag("--verbose --effort=low"));
        assert!(!has_effort_flag("--efforts x"));
        assert!(!has_effort_flag("--model opus"));
        assert!(!has_effort_flag(""));
    }

    #[test]
    fn with_teammate_mode_appends_tmux_unless_user_set() {
        assert_eq!(with_teammate_mode(""), "--teammate-mode tmux");
        assert_eq!(
            with_teammate_mode(" --verbose "),
            "--verbose --teammate-mode tmux"
        );
        assert_eq!(
            with_teammate_mode("--teammate-mode auto"),
            "--teammate-mode auto"
        );
        assert_eq!(
            with_teammate_mode("--teammate-mode=in-process --x"),
            "--teammate-mode=in-process --x"
        );
    }

    #[test]
    fn with_effort_appends_unless_user_set() {
        assert_eq!(with_effort("", Some("high")), "--effort high");
        assert_eq!(
            with_effort("--verbose", Some("max")),
            "--verbose --effort max"
        );
        assert_eq!(
            with_effort("  --verbose ", Some("low")),
            "--verbose --effort low"
        );
        assert_eq!(with_effort("--effort=low", Some("high")), "--effort=low");
        assert_eq!(with_effort("--verbose", None), "--verbose");
        assert_eq!(with_effort("--verbose", Some("bogus")), "--verbose");
        assert_eq!(with_effort("", None), "");
    }

    #[test]
    fn window_key_drops_date_keeps_1m_marker() {
        assert_eq!(window_key("claude-opus-5-5"), "claude-opus-5-5");
        assert_eq!(
            window_key(" Claude-Haiku-4-5-20251001 "),
            "claude-haiku-4-5"
        );
        assert_eq!(window_key("claude-opus-5-5[1m]"), "claude-opus-5-5[1m]");
        assert_eq!(
            window_key("claude-sonnet-4-5-20250929[1m]"),
            "claude-sonnet-4-5[1m]"
        );
        assert_eq!(window_key("claude-fable-5-2"), "claude-fable-5-2");
    }
}
