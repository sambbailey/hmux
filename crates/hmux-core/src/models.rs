//! Claude model aliases: the default model for new agents (Settings →
//! Agents), the agent's last known model on restart, and how either becomes
//! a `--model <alias>` flag next to the user's own `claude` flags.

/// The aliases Claude Code accepts for `--model` and `/model`.
pub const ALIASES: [&str; 3] = ["opus", "sonnet", "haiku"];

/// True for one of [`ALIASES`].
pub fn valid_alias(alias: &str) -> bool {
    ALIASES.contains(&alias)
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

/// The `claude` flags an agent launches with: the user's `claude_args`, plus
/// `--model <alias>` for the agent's last known model (`last_model_id`, on
/// restart) or else `default_model` — unless `claude_args` already has a
/// `--model` (the user's flags win) or neither gives a valid alias.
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
        .and_then(alias_for)
        .or(default_model.filter(|a| valid_alias(a)));
    match alias {
        Some(a) if args.is_empty() => format!("--model {a}"),
        Some(a) => format!("{args} --model {a}"),
        None => args.to_string(),
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(launch_args(" --verbose ", Some("haiku"), None), "--verbose --model haiku");
        assert_eq!(launch_args("--verbose", None, None), "--verbose");
        assert_eq!(launch_args("", None, None), "");
        assert_eq!(launch_args("", Some("gpt"), None), "", "invalid default ignored");
    }

    #[test]
    fn claude_args_model_wins() {
        assert_eq!(launch_args("--model sonnet", Some("opus"), None), "--model sonnet");
        assert_eq!(
            launch_args("--model=haiku -c", Some("opus"), Some("claude-opus-5-5")),
            "--model=haiku -c"
        );
    }

    #[test]
    fn last_model_beats_default() {
        assert_eq!(launch_args("", Some("opus"), Some("claude-haiku-4-5")), "--model haiku");
        assert_eq!(launch_args("", None, Some("claude-sonnet-4-5")), "--model sonnet");
        assert_eq!(
            launch_args("", Some("opus"), Some("some-custom-model")),
            "--model opus",
            "unknown last model → default"
        );
    }
}
