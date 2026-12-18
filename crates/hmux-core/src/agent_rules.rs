//! Settings → Agents choices that shape how a Claude agent works, and how
//! each becomes launch flags (Claude Code tabs) or session options (Claude
//! tabs):
//!
//! - **Advisor**: Claude Code's server-side advisor (`--advisor <model>`). The
//!   main model consults a stronger one before committing to a plan, on a
//!   repeated error and before calling a task done.
//! - **Haiku explorers**: read-only search and docs subagents run on Haiku, so
//!   the main model's rate isn't spent on reading files.
//! - **Ask threshold**: the agent rates each question for the user from 1 to
//!   10 and asks only above the threshold; below it, it decides and says what
//!   it assumed.

use serde_json::{json, Value};

/// The lowest and highest ask threshold.
pub const MIN_ASK_THRESHOLD: u8 = 1;
pub const MAX_ASK_THRESHOLD: u8 = 10;
/// Ask only about questions rated above 4.
pub const DEFAULT_ASK_THRESHOLD: u8 = 4;

/// Family aliases `--advisor` accepts (a full `claude-…` id works too).
pub const ADVISOR_ALIASES: [&str; 3] = ["opus", "fable", "sonnet"];

/// True for a model `--advisor` can be given: one of [`ADVISOR_ALIASES`] or a
/// full `claude-…` id (see [`crate::models::valid_model`]).
pub fn valid_advisor(model: &str) -> bool {
    ADVISOR_ALIASES.contains(&model)
        || (model.starts_with("claude-") && crate::models::valid_model(model))
}

/// True for a threshold in `MIN_ASK_THRESHOLD..=MAX_ASK_THRESHOLD`.
pub fn valid_ask_threshold(t: u8) -> bool {
    (MIN_ASK_THRESHOLD..=MAX_ASK_THRESHOLD).contains(&t)
}

/// True when a question rated `importance` should reach the user. Ratings
/// outside 1–10 are clamped first, so a wild rating can't dodge the rule.
pub fn should_ask(importance: i64, threshold: u8) -> bool {
    let i = importance.clamp(MIN_ASK_THRESHOLD as i64, MAX_ASK_THRESHOLD as i64);
    i > threshold as i64
}

/// The name of the Haiku explorer subagent. Named after Claude Code's
/// built-in Explore so it takes its place: Claude already reaches for
/// Explore to search code and read docs.
pub const EXPLORER_NAME: &str = "Explore";

/// The `--agents` / SDK `agents` definition of the Haiku explorer.
pub fn explorer_agents() -> Value {
    json!({
        EXPLORER_NAME: {
            "description": "Fast read-only explorer on Haiku. Use it to map the repo, find files and call sites, and pull API references or docs before changing code. Say how thorough to be (quick, medium or very thorough).",
            "prompt": "You are a read-only explorer. Find what the caller asked for: map the relevant parts of the repo, find files, definitions and call sites, or read the docs or API reference it names. Never edit anything. Search broadly first, then read only the excerpts you need. Reply with what you found: file paths with line numbers, the short excerpts that matter, and a one-line conclusion. Say plainly what you looked for and did not find.",
            "tools": ["Read", "Grep", "Glob", "WebFetch", "WebSearch"],
            "model": "haiku"
        }
    })
}

/// The instructions hmux adds to a Claude agent's system prompt, or `None`
/// when there are none. `advisor`: an advisor is on. `haiku_spawn_hint`: the
/// agent starts subagents through hmux's `spawn` tool (Claude's own Explore
/// is off), so it is told to pass `model: haiku` for read-only work.
pub fn system_prompt_append(
    ask_threshold: u8,
    advisor: bool,
    haiku_spawn_hint: bool,
) -> Option<String> {
    let mut parts = Vec::new();
    let t = ask_threshold.clamp(MIN_ASK_THRESHOLD, MAX_ASK_THRESHOLD);
    let decide = if advisor {
        "make the call yourself (consult the advisor if you are unsure)"
    } else {
        "make the call yourself"
    };
    parts.push(format!(
        "Questions for the user: before you ask the user anything (AskUserQuestion, ticket_ask, or a question that ends your turn), rate how much the answer matters from 1 to 10. 1-2: cosmetic, with an obvious default (naming, wording). 3-4: a sensible default exists and is cheap to change later (equivalent libraries, a layout detail). 5-6: changes what users see or the scope; undoable with rework. 7-8: hard or costly to undo (schema, public API, deleting things, security, money). 9-10: irreversible or reaches outside the repo (data loss, push, deploy, sending, privacy). Add 1-2 if you cannot tell what the user wants; subtract 1-2 if you are confident. Ask only when it rates above {t}. Otherwise {decide}, carry on, and state the assumption in one line so the user can correct it later. This rule is about questions, not permission prompts."
    ));
    if advisor {
        parts.push(
            "Advisor: consult the advisor before you commit to a plan, when the same error shows up twice, and before you call a task done."
                .to_string(),
        );
    }
    if haiku_spawn_hint {
        parts.push(
            "Subagents: when a subagent only searches the code, finds call sites or reads docs, start it with model: haiku. Keep your own model for subagents that write code."
                .to_string(),
        );
    }
    Some(parts.join("\n\n"))
}

/// `s` as one single-quoted shell word.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// True when the user's `claude` flags already pass `flag` (`--x v` or `--x=v`).
fn has_flag(args: &str, flag: &str) -> bool {
    let eq = format!("{flag}=");
    args.split_whitespace()
        .any(|t| t == flag || t.starts_with(&eq))
}

fn push(args: &str, more: &str) -> String {
    let args = args.trim();
    if args.is_empty() {
        more.to_string()
    } else {
        format!("{args} {more}")
    }
}

/// The flags a Claude Code tab gets for these choices, on their own: an
/// `--advisor`, the Haiku explorer (`--agents`) and the system-prompt rules
/// (`--append-system-prompt`). Each is left out when `user_args` (the user's
/// own `claude` flags) already pass it, so theirs win.
pub fn agent_flags(
    user_args: &str,
    advisor: Option<&str>,
    haiku_explorers: bool,
    ask_threshold: u8,
) -> String {
    let mut out = String::new();
    let advisor = advisor.filter(|m| valid_advisor(m));
    if let Some(m) = advisor {
        if !has_flag(user_args, "--advisor") {
            out = push(&out, &format!("--advisor {m}"));
        }
    }
    if haiku_explorers && !has_flag(user_args, "--agents") {
        out = push(
            &out,
            &format!("--agents {}", sh_quote(&explorer_agents().to_string())),
        );
    }
    if let Some(text) = system_prompt_append(ask_threshold, advisor.is_some(), false) {
        if !has_flag(user_args, "--append-system-prompt") && !has_flag(user_args, "--system-prompt")
        {
            out = push(&out, &format!("--append-system-prompt {}", sh_quote(&text)));
        }
    }
    out
}

/// `args` plus [`agent_flags`] (decided against `args`).
pub fn with_agent_flags(
    args: &str,
    advisor: Option<&str>,
    haiku_explorers: bool,
    ask_threshold: u8,
) -> String {
    push(
        args,
        &agent_flags(args, advisor, haiku_explorers, ask_threshold),
    )
    .trim()
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advisor_values() {
        assert!(valid_advisor("opus"));
        assert!(valid_advisor("fable"));
        assert!(valid_advisor("claude-opus-5-5"));
        assert!(!valid_advisor("haiku"), "Haiku cannot advise");
        assert!(!valid_advisor("gpt"));
        assert!(!valid_advisor("opus; rm -rf ~"));
    }

    #[test]
    fn threshold_range() {
        assert!(!valid_ask_threshold(0));
        assert!(valid_ask_threshold(1));
        assert!(valid_ask_threshold(DEFAULT_ASK_THRESHOLD));
        assert!(valid_ask_threshold(10));
        assert!(!valid_ask_threshold(11));
    }

    #[test]
    fn asks_only_above_the_threshold() {
        assert!(!should_ask(4, 4));
        assert!(should_ask(5, 4));
        assert!(!should_ask(1, 4));
        assert!(should_ask(99, 4), "clamped to 10");
        assert!(!should_ask(-3, 1), "clamped to 1");
        assert!(!should_ask(10, 10), "10 never asks");
    }

    #[test]
    fn prompt_names_the_threshold_and_the_advisor_only_when_on() {
        let off = system_prompt_append(4, false, false).unwrap();
        assert!(off.contains("above 4"));
        assert!(!off.contains("advisor"));
        let on = system_prompt_append(7, true, true).unwrap();
        assert!(on.contains("above 7"));
        assert!(on.contains("consult the advisor before you commit to a plan"));
        assert!(on.contains("model: haiku"));
    }

    #[test]
    fn explorer_is_read_only_haiku() {
        let a = explorer_agents();
        let e = &a[EXPLORER_NAME];
        assert_eq!(e["model"], "haiku");
        let tools: Vec<&str> = e["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_str().unwrap())
            .collect();
        for w in ["Edit", "Write", "Bash", "NotebookEdit"] {
            assert!(!tools.contains(&w), "{w} must not be offered");
        }
    }

    #[test]
    fn flags_are_added_unless_the_user_set_them() {
        let a = with_agent_flags("--verbose", Some("opus"), true, 4);
        assert!(a.starts_with("--verbose --advisor opus --agents '"));
        assert!(a.contains("--append-system-prompt '"));
        let mine = with_agent_flags("--advisor=fable --agents x.json", Some("opus"), true, 4);
        assert!(mine.starts_with("--advisor=fable --agents x.json --append-system-prompt"));
        assert!(!mine.contains("--advisor opus"));
        let own_prompt = with_agent_flags("--append-system-prompt hi", None, false, 4);
        assert_eq!(own_prompt, "--append-system-prompt hi");
    }

    #[test]
    fn no_advisor_and_no_explorers_adds_only_the_rule() {
        let a = with_agent_flags("", None, false, 4);
        assert!(a.starts_with("--append-system-prompt '"));
        assert!(!a.contains("--advisor"));
        assert!(!a.contains("--agents"));
        let bad = with_agent_flags("", Some("haiku"), false, 4);
        assert!(!bad.contains("--advisor"), "an invalid advisor is dropped");
    }

    #[test]
    fn quoted_values_survive_a_shell() {
        // The rule text has no single quote today; make sure one would still be safe.
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
    }
}
