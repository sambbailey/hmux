//! Default prompt templates for ticket agents. Placeholders use `{{name}}`.

pub const DEFAULT_PROMPT: &str = "\
Your single goal is ticket T-{{id}}: \"{{title}}\".

Description:
{{description}}

Acceptance criteria:
{{acceptance}}

Notes from previous attempts or reviewers:
{{notes}}

Rules:
- Work only in this worktree, on branch {{branch}} (base: {{base_branch}}).
- Commit as you go, with clear messages.
- Write or update tests for what you change.
- Run `{{check_command}}` yourself before submitting, and fix what it reports.
- If something is genuinely ambiguous, call `ticket_ask` instead of guessing.
- Subagents allowed: {{allow_subagents}}. Teams allowed: {{allow_teams}}.
- For follow-up work outside this ticket's scope, call `ticket_create` rather than doing it here.
- When finished, call `ticket_submit_for_review` with a summary of what changed and how you verified it.
";

pub const DEFAULT_NUDGE: &str = "\
You stopped without finishing T-{{id}}. Continue the work, or call \
`ticket_submit_for_review` if it is done, or `ticket_ask` if you are stuck.

Notes so far:
{{notes}}
";

pub const DEFAULT_CHECKS_FAILED: &str = "\
The checks for T-{{id}} failed. Output:

{{output}}

Fix the problems, commit, and call `ticket_submit_for_review` again.
";

pub const DEFAULT_REBASE: &str = "\
The base branch {{base_branch}} has moved since you started T-{{id}}. Rebase your \
branch onto it, resolve any conflicts, re-run the checks, and call \
`ticket_submit_for_review` again.
";

pub const DEFAULT_SEND_BACK: &str = "\
The reviewer sent T-{{id}} back with these notes:

{{notes}}

Address them, commit, and call `ticket_submit_for_review` again.
";
