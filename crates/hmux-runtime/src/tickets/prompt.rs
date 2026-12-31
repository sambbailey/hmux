//! Default prompt templates for ticket agents. Placeholders use `{{name}}`.

use std::path::Path;

use super::earlier_answers::cut;
use super::machine::ConflictWith;
use super::{CreatedBy, EventRow, PlanStep, StepStatus, Ticket, TicketState};

pub const DEFAULT_PROMPT: &str = "\
Your single goal is ticket {{label}}: \"{{title}}\".

Description:
{{description}}

Acceptance criteria:
{{acceptance}}
Screenshots from the owner (attached to this message as images):{{screenshots}}

Notes from previous attempts or reviewers:
{{notes}}
{{planning_block}}{{plan_block}}
Rules:
- Work only in this worktree, on branch {{branch}} (base: {{base_branch}}).
- Commit as you go, with clear messages.
- Write or update tests for what you change.
- Run the tests for what you changed before submitting, and fix what they report.
- Run `cargo fmt --all` before committing Rust changes; do not hand-reformat files you are not changing.
- If something is genuinely ambiguous, call `ticket_ask` instead of guessing. Its `question` is ONE short line (the owner reads it on the board card); put background in `detail`, a mock or doc path in `file`, and set `approval` for a yes/no sign-off.
- Never open, launch, quit or relaunch any app (no `open`, no build scripts with `--open`, no running the app to look at it): that interrupts the owner. Building is fine. For checks that need the running app, write them in the notes or QA doc as \"not run\" with the exact steps, and submit.
- Subagents allowed: {{allow_subagents}}. Teams allowed: {{allow_teams}}.
- For follow-up work outside this ticket's scope, call `ticket_create` rather than doing it here. If a follow-up needs this ticket's changes merged first, pass after_this=true so it waits.
- When finished, call `ticket_submit_for_review` with a non-empty summary (required; an empty one is rejected) of what changed and how you verified it.

{{epic_scope}}";

/// The first message to a Backlog ticket's planning chat. Adapted from the
/// superpowers brainstorming and writing-plans skills (MIT, see
/// `prompts/LICENSE-superpowers`).
pub const DEFAULT_PLAN_PROMPT: &str = include_str!("prompts/plan_chat.md");

/// Brief for a planner hmux runs by itself (see `autoplan`).
pub const AUTO_PLAN_PROMPT: &str = include_str!("prompts/plan_auto.md");

/// Fills `{{model_pick}}` in the planning briefs while the board lets the
/// planner pick a ticket's model.
pub const MODEL_PICK_RULES: &str = "\
- Before you save the steps, call plan_pick_model with a tier and a one-line reason the owner reads beside it. For a split ticket call it once per sub-task, with sub.
  - stronger: risky areas (the ticket engine, merging, restarts and recovery, timing and concurrency, saved data and migrations, security and permissions), or a large change or many parts at once.
  - base: small or well-contained work, UI text and layout, docs, simple fixes with a clear cause.
  - Risk counts for more than size. If unsure on a risky area pick stronger, otherwise base.";

/// [`AUTO_PLAN_PROMPT`] with the level scale filled in.
pub fn auto_plan_prompt(earlier: &str) -> String {
    AUTO_PLAN_PROMPT
        .replace("{{level_scale}}", &hmux_core::must_ask::scale_text())
        .replace("{{earlier_answers}}", earlier)
}

/// Rides in a planned ticket's first prompt, before its steps (adapted from
/// the superpowers executing-plans skill).
pub const EXECUTE_PLAN_PROMPT: &str = include_str!("prompts/execute_plan.md");

/// The merger agent's instructions.
pub const DEFAULT_PROOF: &str = include_str!("prompts/proof.md");

pub const DEFAULT_MERGER: &str = include_str!("prompts/merger.md");

/// [`EXECUTE_PLAN_PROMPT`] with what levels 10 and 11 mean filled in.
pub fn execute_plan_prompt() -> String {
    EXECUTE_PLAN_PROMPT.replace("{{must_ask}}", &hmux_core::must_ask::must_ask_text())
}

/// Opens the plan section of a planned ticket's reviewer prompt.
pub const REVIEW_PLAN_PROMPT: &str = include_str!("prompts/review_plan.md");

fn steps_text(steps: &[PlanStep], progress: bool) -> String {
    let mut out = String::new();
    for s in steps {
        out.push_str(&format!("\n{}. {}\n", s.n, s.title));
        if !s.files.is_empty() {
            let files = s.files.join(", ");
            if s.new_files.is_empty() {
                out.push_str(&format!("   Files: {files}\n"));
            } else {
                let new = s.new_files.join(", ");
                out.push_str(&format!("   Files: {files} (new: {new})\n"));
            }
        }
        out.push_str(&format!("   Change: {}\n   Check: {}\n", s.change, s.check));
        if progress {
            let status = match s.status {
                StepStatus::Todo => "Not marked done",
                StepStatus::Done => "Marked done",
                StepStatus::Changed => "Changed, not marked done since",
            };
            out.push_str(&format!("   Status: {status}\n"));
            if !s.note.is_empty() {
                out.push_str(&format!("   Agent's note: {}\n", s.note));
            }
        }
    }
    out
}

fn design_text(design: &str) -> String {
    let design = design.trim();
    if design.is_empty() {
        String::new()
    } else {
        format!("\nDesign the owner agreed:\n{design}\n")
    }
}

/// Ends the first prompt of a ticket a schedule created. Appended after
/// rendering, so a custom `prompt_template` gets it too.
pub const SCHEDULED_NOTE: &str = "This ticket was created by a schedule. Do the check it describes first. If nothing needs changing, call `ticket_nothing_to_do` with what you checked; don't make a change just to have one.";

/// Added to the first prompt of a ticket's agent and of an epic's lead,
/// whatever the template says.
pub const PROGRESS_NOTE: &str = "The owner follows your work by one line on the ticket's card. Call `ticket_progress` when you move to a new piece of work, when you start waiting for something, and as soon as that wait ends.";

/// Who a [`full_run_note`] is for.
#[derive(Debug, Clone, Copy)]
pub enum TestRunner {
    /// A ticket's agent, or an epic's lead.
    Agent,
    Reviewer,
    Merger(ConflictWith),
}

/// What ticket agents are told after [`hmux_core::full_run::QUEUE_RULE`];
/// together they end every [`full_run_note`].
const QUEUE_NOTE_REST: &str = "Never stop processes by name (`pkill`, `killall`): other tickets' runs would be hit. Stop only processes you started, by process id. To reproduce a flaky test, repeat that test. Never start busy loops or other artificial load: other tickets share this machine.";

/// Ends the prompts of agents that run tests: what `who` should run, given the
/// board's check command (blank for none). Appended after rendering, like
/// [`SCHEDULED_NOTE`].
pub fn full_run_note(who: TestRunner, check_command: &str) -> String {
    let cmd = check_command.trim();
    let role = match (who, cmd.is_empty()) {
        (TestRunner::Agent, false) => format!(
            "Tests: run only the tests for what you changed, then submit. Submitting runs the full checks (`{cmd}`), so don't run them, or a whole suite, yourself first. After failed checks: rerun what failed, then submit. Do a full run yourself only if the acceptance criteria or the approved plan ask for one."
        ),
        (TestRunner::Agent, true) => "Tests: run the tests for what you changed as you go, and the full suite once before you submit. This board has no check command, so nothing else runs it.".into(),
        (TestRunner::Reviewer, false) => format!(
            "Tests: the full checks (`{cmd}`) are running on this commit now, or did so already. Don't assume they pass, and don't run them, or a whole suite, yourself; run only the targeted tests you need. If they fail, this review is stopped."
        ),
        (TestRunner::Reviewer, true) => "Tests: this board has no check command, so the full suite ran only if the agent's summary says so. Run the targeted tests you need.".into(),
        (TestRunner::Merger(ConflictWith::Base), false) => format!(
            "Tests: run only the tests nearest the change. When you finish, the board runs the full checks (`{cmd}`) on the merged branch, so don't run them, or a whole suite, yourself."
        ),
        (TestRunner::Merger(ConflictWith::Base), true) => "Tests: run the tests nearest the change. This board has no check command, so nothing tests your result afterwards.".into(),
        (TestRunner::Merger(ConflictWith::LocalEdits), _) => "Tests: run the tests nearest the change. The board's checks don't cover the combined files, so nothing tests your result afterwards. Don't run a whole suite.".into(),
    };
    let build = match who {
        TestRunner::Agent | TestRunner::Reviewer => " Build in this worktree's own build folder: don't set `CARGO_TARGET_DIR` or point another tool at the board checks' build folder, or your build waits for theirs.",
        TestRunner::Merger(_) => "",
    };
    format!(
        "{role}{build} {} {QUEUE_NOTE_REST}",
        hmux_core::full_run::QUEUE_RULE
    )
}

/// `{{plan_block}}` of an approved ticket's first prompt: how to follow the
/// plan, the design it came from, and the numbered steps.
pub fn execute_plan_block(design: &str, mock: Option<&Path>, steps: &[PlanStep]) -> String {
    let mock = mock.map_or(String::new(), |p| {
        format!("\nApproved mock (build it as drawn): {}\n", p.display())
    });
    format!(
        "\n{}{}{}\nThe plan:\n{}",
        execute_plan_prompt().trim_end(),
        design_text(design),
        mock,
        steps_text(steps, false)
    )
}

/// What the owner agreed with the planner when no steps were saved: the design
/// and its mock. Empty when there is neither.
pub fn agreed_design_block(design: &str, mock: Option<&Path>) -> String {
    let mock = mock.map_or(String::new(), |p| {
        format!("\nAgreed mock (build it as drawn): {}\n", p.display())
    });
    format!("{}{mock}", design_text(design))
}

/// `{{plan_block}}` of an approved epic's lead: the design and every step
/// grouped by the sub-task that carries it, as context; steps with no
/// sub-task are the lead's own and come with the execution rules.
pub fn epic_plan_block(
    design: &str,
    steps: &[PlanStep],
    label_of: &dyn Fn(u32) -> String,
) -> String {
    let mut out = format!(
        "\nThe owner approved a plan for this epic.{}\nYour sub-tasks carry these steps; coordinate, don't execute them yourself.\n",
        design_text(design)
    );
    let mut subs: Vec<u32> = Vec::new();
    for s in steps {
        if let Some(id) = s.sub {
            if !subs.contains(&id) {
                subs.push(id);
            }
        }
    }
    for id in subs {
        let own: Vec<PlanStep> = steps
            .iter()
            .filter(|s| s.sub == Some(id))
            .cloned()
            .collect();
        out.push_str(&format!("\n{}:\n{}", label_of(id), steps_text(&own, false)));
    }
    let mine: Vec<PlanStep> = steps.iter().filter(|s| s.sub.is_none()).cloned().collect();
    if !mine.is_empty() {
        out.push_str(&format!(
            "\nYour own steps:\n{}\n{}",
            execute_plan_prompt().trim_end(),
            steps_text(&mine, false)
        ));
    }
    out
}

/// `{{plan_block}}` of an approved ticket's reviewer prompt: the steps with
/// the agent's notes on each.
pub fn review_plan_block(steps: &[PlanStep]) -> String {
    format!(
        "\n{}\n\nThe approved plan:\n{}",
        REVIEW_PLAN_PROMPT.trim_end(),
        steps_text(steps, true)
    )
}

/// `{{plan_block}}` of an approved epic's reviewer prompt: the epic's own
/// steps, then each sub-task's as they stand now. The epic's copy of those
/// is the plan as first approved, before its agents changed or finished any.
pub fn epic_review_plan_block(steps: &[PlanStep], subs: &[(String, Vec<PlanStep>)]) -> String {
    let own: Vec<PlanStep> = steps.iter().filter(|s| s.sub.is_none()).cloned().collect();
    let mut out = review_plan_block(&own);
    for (label, steps) in subs {
        out.push_str(&format!("\n{label}:\n{}", steps_text(steps, true)));
    }
    out
}

const RAISED_CHARS: usize = 300;

/// For a reviewer of ticket `id`: the tickets earlier reviews of it raised that
/// are not Done, in the order given. `None` when there are none.
pub fn raised_earlier_block(id: u32, tickets: &[Ticket]) -> Option<String> {
    let lines: String = tickets
        .iter()
        .filter(|t| t.created_by == CreatedBy::Reviewer(id) && t.state != TicketState::Done)
        .map(|t| {
            let mut line = format!("- {} \"{}\"", t.label(), t.title);
            let about = cut(&t.description, RAISED_CHARS);
            if !about.is_empty() {
                line = format!("{line}: {about}");
            }
            line + "\n"
        })
        .collect();
    (!lines.is_empty()).then(|| {
        format!(
            "\nEarlier reviews of this ticket already raised these, and they are still open. \
             Do not raise the same problem again, even in other words:\n{lines}"
        )
    })
}

/// Rides in a reviewer prompt: what the agent settled without the owner in
/// this run, the plan steps it changed since the plan was approved (with
/// their original text), and what it asked and was told. `is_sub`: an unrated
/// question may have been answered by the epic's lead. `None` when empty.
pub fn review_decisions_block(
    events: &[EventRow],
    run_id: i64,
    approved_ms: Option<u64>,
    is_sub: bool,
) -> Option<String> {
    let mut alone = String::new();
    let mut answered = String::new();
    let mut asked: Option<&serde_json::Value> = None;
    let mut must_asks = false;
    for e in events {
        let p = &e.payload;
        let text = |k: &str| p[k].as_str().unwrap_or_default();
        let level = p["level"].as_u64().unwrap_or_default();
        let this_run = e.run_id == Some(run_id);
        match e.kind.as_str() {
            "decided" if this_run => {
                alone.push_str(&format!("\n- Level {level}: {}\n", text("question")));
                if !text("detail").is_empty() {
                    alone.push_str(&format!("  Details: {}\n", text("detail")));
                }
                alone.push_str(&format!("  Decided: {}\n", text("decision")));
            }
            "plan_change_applied" if approved_ms.is_some_and(|a| e.ms >= a) => {
                alone.push_str(&format!(
                    "\n- Level {level}: changed step {}: {}\n",
                    p["n"],
                    text("reason")
                ));
                if let Ok(was) = serde_json::from_value::<PlanStep>(p["before"].clone()) {
                    alone.push_str(&format!(
                        "  Was: {}\n  Files: {} (new: {})\n  Change: {}\n  Check: {}\n",
                        was.title,
                        was.files.join(", "),
                        was.new_files.join(", "),
                        was.change,
                        was.check
                    ));
                }
            }
            "ask" if this_run => asked = Some(p),
            "answer" if this_run => {
                let Some(q) = asked.take() else { continue };
                let who = if is_sub && !q["level"].is_u64() {
                    "The owner or the epic lead"
                } else {
                    "The owner"
                };
                let head = match q["must_ask_label"].as_str() {
                    Some(label) => {
                        must_asks = true;
                        format!("Must ask ({label})")
                    }
                    None => "Asked".to_string(),
                };
                answered.push_str(&format!(
                    "\n- {head}: {}\n",
                    q["question"].as_str().unwrap_or_default()
                ));
                if let Some(d) = q["detail"].as_str().filter(|d| !d.is_empty()) {
                    answered.push_str(&format!("  Details: {d}\n"));
                }
                answered.push_str(&format!("  {who} answered: {}\n", text("answer")));
            }
            _ => {}
        }
    }
    let mut out = String::new();
    if !alone.is_empty() {
        out.push_str(&format!("\nThe agent settled these without asking the owner, rating each from 1 (routine) to 11 (must ask). Accept sound ones. Send back any that changes what the owner approved, or could lose data, spend money or publish something, and was rated too low. Send the ticket back if any of these should have been an 11.\n{alone}"));
    }
    if !answered.is_empty() {
        out.push_str(&format!("\nThe agent asked these and was answered. The owner's answers override the ticket and the plan where they differ.\n{answered}"));
        if must_asks {
            out.push_str("\nIf a must-ask reason does not fit its question, say so in your review; that alone is not a reason to send the ticket back.\n");
        }
    }
    (!out.is_empty()).then_some(out)
}

pub const DEFAULT_NUDGE: &str = "\
You stopped without finishing {{label}}. Continue the work, or call \
`ticket_submit_for_review` if it is done, or `ticket_ask` if you are stuck.

Notes so far:
{{notes}}
";

pub const DEFAULT_CHECKS_FAILED: &str = "\
The checks for {{label}} failed. Output:

{{output}}

Fix the problems, rerun what failed, commit, and call `ticket_submit_for_review` again. Submitting runs the full checks, so don't run them yourself first.
";

pub const DEFAULT_REBASE: &str = "\
The base branch {{base_branch}} has moved since you started {{label}}. Rebase your \
branch onto it, resolve any conflicts, run the project's tests again ({{check_hint}}), and call \
`ticket_submit_for_review` again.
{{notes}}
";

pub const DEFAULT_SEND_BACK: &str = "\
The reviewer sent {{label}} back with these notes:

{{notes}}

Address them, commit, and call `ticket_submit_for_review` again.
";

pub const DEFAULT_REVIEWER: &str = "\
You are the read-only reviewer for ticket {{label}}: \"{{title}}\". You never edit \
files, commit, or call `ticket_*` tools.

Description:
{{description}}

Acceptance criteria:
{{acceptance}}

The agent's summary when it submitted:
{{notes}}

Review the work in this worktree (branch {{branch}}, base: {{base_branch}}): read the \
diff against the base (`git diff {{base_branch}}...HEAD`), read the changed files and \
their callers, and run the targeted tests you need. Check the acceptance criteria \
are met, tests cover the change, and nothing unrelated was touched.
{{plan_block}}
Finish by calling exactly one of:
- `review_pass` with a short summary, if the work is good to merge.
- `review_send_back` with specific, actionable notes, if it needs changes.

Problems you find that are outside this ticket's scope: call `review_raise_ticket` \
(title, description, acceptance) instead of sending the ticket back for them.

{{epic_scope}}";

pub const DEFAULT_EPIC: &str = "\
You are the lead of epic {{label}}: \"{{title}}\". You coordinate; other agents do the \
work.

Description:
{{description}}

Acceptance criteria:
{{acceptance}}

Sub-tasks:
{{subtasks}}
{{planning_block}}{{plan_block}}
How this works:
- The sub-tasks are worked by other agents, each in its own worktree. Never edit a \
sub-task's worktree.
- This worktree is the epic branch {{branch}} (base: {{base_branch}}). Sub-tasks merge \
into it; only the finished epic merges into {{base_branch}}.
- You are woken when a sub-task is ready to merge, hits a merge conflict, or asks a \
question.
- When a sub-task is ready, merge it with `epic_merge`, in whatever order you judge \
safest.
- When a merge conflicts, the merge is left in progress in this worktree: resolve the \
conflicts here, commit, then call `epic_merge_resolved`.
- Answer a sub-task's question with `epic_answer`, or ask the owner with `ticket_ask` \
first if you cannot decide.
- Call `epic_overview` any time for the live picture: each sub-task's state and what it must deliver.
- Once every sub-task is merged you are asked to integrate: run the tests on this \
branch, fix what breaks, then submit the epic for review.
";

/// The last two lines of `DEFAULT_EPIC` before the lead owned integration, and
/// their current form: a saved prompt with the old ending was never customised.
pub const EPIC_INTEGRATE_BULLET: &str = "\
- Once every sub-task is merged you are asked to integrate: run the tests on this \
branch, fix what breaks, then submit the epic for review.
";
pub const EPIC_OLD_CHECKS_BULLET: &str = "\
- Once every sub-task is merged, the board runs the checks on this branch. If they \
fail, the fixes go here, on {{branch}}.
";

/// `(current, earlier)` wording of default templates: a saved template that
/// is the current default with the earlier wording was never customised.
pub const EARLIER_WORDING: &[(&str, &str)] = &[
    (EPIC_INTEGRATE_BULLET, EPIC_OLD_CHECKS_BULLET),
    // The agent, not only the submit, ran the check command.
    (
        "- Run the tests for what you changed before submitting, and fix what they report.",
        "- Run `{{check_command}}` yourself before submitting, and fix what it reports.",
    ),
    (
        "Fix the problems, rerun what failed, commit, and call `ticket_submit_for_review` again. Submitting runs the full checks, so don't run them yourself first.\n",
        "Fix the problems, commit, and call `ticket_submit_for_review` again.\n",
    ),
    (
        "resolve any conflicts, run the project's tests again ({{check_hint}}), and call",
        "resolve any conflicts, re-run the checks, and call",
    ),
    (
        "and run the targeted tests you need",
        "and run `{{check_command}}` if useful",
    ),
];

pub const DEFAULT_EPIC_READY: &str = "\
{{subtask}} passed review and is ready to merge into {{branch}}. Call epic_merge when you want it in.";

pub const DEFAULT_EPIC_CONFLICT: &str = "\
Merging {{subtask}} into {{branch}} conflicts in:\n{{paths}}\nThe merge is in progress in your worktree. Resolve, commit, then call epic_merge_resolved.";

pub const DEFAULT_EPIC_QUESTION: &str = "\
{{subtask}} asks: {{question}}\nDetails: {{detail}}\nFile: {{file}}\nAnswer with epic_answer, or ask the owner with ticket_ask first.";

pub const DEFAULT_EPIC_INTEGRATE: &str = "\
All sub-tasks of {{label}} are merged into {{branch}}. You own integration now: run the project's tests on this branch ({{check_hint}}), fix anything that breaks when the pieces combine, commit, then call `ticket_submit_for_review` with a summary of what you ran and what you fixed. Call `epic_overview` if you need the plan.";

/// Fixed text (not a config key): the owner took a conflicted sub-task back.
pub const DEFAULT_EPIC_TAKEN_BACK: &str = "\
{{subtask}} was taken back by the owner, so its merge is off. Run `git merge --abort` in your worktree, then carry on.";

/// Fixed text (not a config key): a sub-task could not be merged for a reason
/// the lead must fix before calling `epic_merge` again.
pub const DEFAULT_EPIC_MERGE_BLOCKED: &str = "\
{{subtask}} could not be merged into {{branch}}: {{error}}\nFix that, then call epic_merge again.";

pub struct PromptVars {
    pub id: u32,
    /// `T-18.1` for a sub-task, else `T-<id>` (`{{label}}`).
    pub label: String,
    pub title: String,
    pub description: String,
    pub acceptance: String,
    pub notes: String,
    pub base_branch: String,
    pub check_command: String,
    pub branch: String,
    pub output: String,
    pub allow_subagents: bool,
    pub allow_teams: bool,
    /// Stored screenshot paths; `{{screenshots}}` lists them one per line.
    pub screenshots: Vec<String>,
    /// An epic's sub-tasks, one `T-n title` per line (`{{subtasks}}`).
    pub subtasks: String,
    /// A sub-task's epic: `T-n title: description` (`{{parent}}`).
    pub parent: String,
    /// For a sub-task: who its siblings are and what not to redo, with the
    /// live epic overview (`{{epic_scope}}`). Empty otherwise.
    pub epic_scope: String,
    /// Extra `{{name}}` values for one-off prompts (hand-offs to the lead).
    pub extra: Vec<(String, String)>,
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

fn lookup(v: &PromptVars, name: &str) -> Option<String> {
    Some(match name {
        "id" => v.id.to_string(),
        "label" => v.label.clone(),
        "title" => v.title.clone(),
        "description" => v.description.clone(),
        "acceptance" => v.acceptance.clone(),
        "notes" => v.notes.clone(),
        "base_branch" => v.base_branch.clone(),
        "check_command" => v.check_command.clone(),
        "check_hint" => {
            if v.check_command.trim().is_empty() {
                "no check command is set; use the project's usual test command".into()
            } else {
                format!(
                    "only those for what you touched: submitting runs `{}` in full",
                    v.check_command
                )
            }
        }
        "branch" => v.branch.clone(),
        "output" => v.output.clone(),
        "allow_subagents" => yes_no(v.allow_subagents).to_string(),
        "allow_teams" => yes_no(v.allow_teams).to_string(),
        "subtasks" => v.subtasks.clone(),
        "parent" => v.parent.clone(),
        "epic_scope" => v.epic_scope.clone(),
        // Only a ticket's first prompt fills these (from its planning chat);
        // everywhere else they render empty rather than as a raw placeholder.
        "planning" | "planning_block" | "plan_block" => v
            .extra
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, x)| x.clone())
            .unwrap_or_default(),
        "screenshots" => v.screenshots.iter().map(|p| format!("\n- {p}")).collect(),
        other => {
            return v
                .extra
                .iter()
                .find(|(k, _)| k == other)
                .map(|(_, x)| x.clone())
        }
    })
}

/// Placeholders whose whole template line is dropped when they are empty.
const OPTIONAL_LINES: &[&str] = &["detail", "file", "model_pick"];

/// Replace `{{name}}` placeholders in one pass (substituted values are never
/// re-scanned). Unknown placeholders are left as-is. Template lines that use
/// `{{check_command}}` are dropped when no check command is configured, and
/// lines that use `{{screenshots}}` when the ticket has none, and lines that
/// use `{{detail}}` / `{{file}}` when those are empty.
pub fn render(template: &str, v: &PromptVars) -> String {
    let mut out = String::with_capacity(template.len());
    for line in template.split_inclusive('\n') {
        if v.check_command.trim().is_empty() && line.contains("{{check_command}}") {
            continue;
        }
        if v.screenshots.is_empty() && line.contains("{{screenshots}}") {
            continue;
        }
        // An ask's optional extras: their line goes when they are empty.
        if OPTIONAL_LINES.iter().any(|k| {
            line.contains(&format!("{{{{{k}}}}}"))
                && lookup(v, k).is_none_or(|s| s.trim().is_empty())
        }) {
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find("{{") {
            out.push_str(&rest[..start]);
            let after = &rest[start + 2..];
            match after.find("}}") {
                Some(end) => match lookup(v, &after[..end]) {
                    Some(val) => {
                        out.push_str(&val);
                        rest = &after[end + 2..];
                    }
                    None => {
                        out.push_str("{{");
                        rest = after;
                    }
                },
                None => {
                    out.push_str("{{");
                    rest = after;
                }
            }
        }
        out.push_str(rest);
    }
    out
}

/// Like [`render`], for the prompts a sub-task's agent and reviewer start
/// with: a template without `{{epic_scope}}` gets the block appended anyway,
/// and trailing blank lines are trimmed (a flat ticket's scope is empty).
pub fn render_scoped(template: &str, v: &PromptVars) -> String {
    let mut out = render(template, v);
    if !v.epic_scope.is_empty() && !template.contains("{{epic_scope}}") {
        out = format!("{}\n\n{}", out.trim_end(), v.epic_scope);
    }
    format!("{}\n", out.trim_end())
}

/// Branch-safe slug of a ticket title, at most 40 chars.
pub fn slug(title: &str) -> String {
    let s = crate::acp_runtime::worktree::slug(title);
    let t: String = s.chars().take(40).collect();
    t.trim_end_matches('-').to_string()
}

/// Expand `{{id}}` and `{{slug}}` in a branch template.
pub fn branch_name(template: &str, id: u32, title: &str) -> String {
    template
        .replace("{{id}}", &id.to_string())
        .replace("{{slug}}", &slug(title))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_note_is_unchanged() {
        let note = full_run_note(TestRunner::Agent, "make t");
        let want = "Full test runs queue on this machine: start a whole suite as `hmux full-run -- <command>` (several commands: `hmux full-run -- sh -c '<commands>'`). It may wait for another run, so run it in the background if your command tool has a time limit. Targeted tests don't need it. If `hmux full-run` isn't available, run the command directly. Never stop processes by name (`pkill`, `killall`): other tickets' runs would be hit. Stop only processes you started, by process id. To reproduce a flaky test, repeat that test. Never start busy loops or other artificial load: other tickets share this machine.";
        assert!(note.ends_with(&format!(" {want}")), "{note}");
    }

    #[test]
    fn full_run_note_fits_the_reader() {
        use TestRunner::*;
        let cases = [
            (
                Agent,
                "make t",
                "Submitting runs the full checks (`make t`)",
            ),
            (Agent, "  ", "the full suite once before you submit"),
            (
                Reviewer,
                "make t",
                "(`make t`) are running on this commit now",
            ),
            (Reviewer, "", "only if the agent's summary says so"),
            (
                Merger(ConflictWith::Base),
                "make t",
                "the board runs the full checks (`make t`) on the merged branch",
            ),
            (
                Merger(ConflictWith::Base),
                "",
                "nothing tests your result afterwards",
            ),
            (
                Merger(ConflictWith::LocalEdits),
                "make t",
                "don't cover the combined files",
            ),
            (
                Merger(ConflictWith::LocalEdits),
                "",
                "don't cover the combined files",
            ),
        ];
        for (who, cmd, says) in cases {
            let note = full_run_note(who, cmd);
            assert!(note.contains(says), "{cmd:?}: {note}");
            let builds = !matches!(who, Merger(_));
            assert_eq!(note.contains("`CARGO_TARGET_DIR`"), builds, "{note}");
            assert!(!note.contains("``"), "{note}");
            assert!(note.contains("hmux full-run -- <command>"), "{note}");
            assert!(note.contains("Never stop processes by name"), "{note}");
            assert!(note.contains("Never start busy loops"), "{note}");
        }
    }

    fn vars() -> PromptVars {
        PromptVars {
            id: 7,
            label: "T-7".into(),
            title: "Fix it".into(),
            description: String::new(),
            acceptance: String::new(),
            notes: String::new(),
            base_branch: "main".into(),
            check_command: "cargo test".into(),
            branch: "hmux/t-7-fix-it".into(),
            output: String::new(),
            allow_subagents: true,
            allow_teams: false,
            screenshots: Vec::new(),
            subtasks: String::new(),
            parent: String::new(),
            epic_scope: String::new(),
            extra: Vec::new(),
        }
    }

    #[test]
    fn epic_prompt_mentions_overview() {
        assert!(DEFAULT_EPIC.contains("`epic_overview`"));
    }

    #[test]
    fn scope_is_placed_by_the_template_or_appended() {
        let mut v = vars();
        v.epic_scope = "SCOPE".into();
        let out = render_scoped(DEFAULT_PROMPT, &v);
        assert!(out.ends_with("verified it.\n\nSCOPE\n"), "{out}");
        let out = render_scoped("Do {{label}}", &v);
        assert_eq!(out, "Do T-7\n\nSCOPE\n");
        let out = render_scoped("A {{epic_scope}} B", &v);
        assert_eq!(out, "A SCOPE B\n");
        v.epic_scope = String::new();
        assert_eq!(render_scoped("Do {{label}}", &v), "Do T-7\n");
        assert!(render_scoped(DEFAULT_REVIEWER, &v).ends_with("for them.\n"));
    }

    #[test]
    fn default_prompt_forbids_launching_apps() {
        let out = render(DEFAULT_PROMPT, &vars());
        assert!(
            out.contains("Never open, launch, quit or relaunch any app"),
            "{out}"
        );
        assert!(out.contains("--open"), "{out}");
        assert!(out.contains("not run"), "{out}");
    }

    #[test]
    fn render_replaces_known_and_keeps_unknown() {
        assert_eq!(
            render("T-{{id}} {{title}} {{zzz}}", &vars()),
            "T-7 Fix it {{zzz}}"
        );
    }

    #[test]
    fn render_bools_and_no_rescan() {
        let mut v = vars();
        v.description = "see {{notes}}".into();
        v.notes = "N".into();
        assert_eq!(
            render("{{description}} {{allow_subagents}} {{allow_teams}} {{", &v),
            "see {{notes}} yes no {{"
        );
    }

    #[test]
    fn epic_question_shows_detail_and_file_only_when_set() {
        let mut v = vars();
        v.extra = vec![
            ("subtask".into(), "T-7.1 Parser".into()),
            ("question".into(), "Approve?".into()),
            ("detail".into(), String::new()),
            ("file".into(), String::new()),
        ];
        let bare = render(DEFAULT_EPIC_QUESTION, &v);
        assert!(
            bare.contains("T-7.1 Parser asks: Approve?\nAnswer with"),
            "{bare}"
        );
        v.extra[2].1 = "Long background".into();
        v.extra[3].1 = "docs/m.html".into();
        let full = render(DEFAULT_EPIC_QUESTION, &v);
        assert!(
            full.contains("Details: Long background\nFile: docs/m.html\n"),
            "{full}"
        );
    }

    #[test]
    fn empty_check_command_drops_line() {
        let mut v = vars();
        v.check_command = String::new();
        let template = "Commit as you go.\n- Run `{{check_command}}` yourself.";
        let out = render(template, &v);
        assert!(!out.contains("yourself"));
        assert!(out.contains("Commit as you go"));
        v.check_command = "make test".into();
        assert!(render(template, &v).contains("Run `make test` yourself"));
    }

    #[test]
    fn default_prompts_leave_the_check_command_to_the_submit() {
        assert!(!DEFAULT_PROMPT.contains("{{check_command}}"));
        assert!(!DEFAULT_REVIEWER.contains("{{check_command}}"));
        let mut v = vars();
        for (cmd, hint) in [
            ("make t", "submitting runs `make t` in full"),
            ("", "no check command is set"),
        ] {
            v.check_command = cmd.into();
            let out = render(DEFAULT_REBASE, &v);
            assert!(out.contains(hint), "{out}");
            assert!(!out.contains("{{"), "{out}");
        }
    }

    #[test]
    fn screenshots_line_lists_paths_or_is_dropped() {
        let mut v = vars();
        let out = render(DEFAULT_PROMPT, &v);
        assert!(!out.contains("Screenshots") && !out.contains("{{"));
        assert!(out.contains("Acceptance criteria:\n\n\nNotes"), "{out}");
        v.screenshots = vec!["/s/screenshot-1.png".into(), "/s/screenshot-2.jpg".into()];
        let out = render(DEFAULT_PROMPT, &v);
        assert!(
            out.contains("as images):\n- /s/screenshot-1.png\n- /s/screenshot-2.jpg\n"),
            "{out}"
        );
    }

    #[test]
    fn branch_name_uses_slug() {
        assert_eq!(
            branch_name("hmux/t-{{id}}-{{slug}}", 3, "Add Dark Mode!"),
            "hmux/t-3-add-dark-mode"
        );
    }

    #[test]
    fn slug_capped_at_40() {
        let s = slug(&"word ".repeat(30));
        assert!(s.len() <= 40 && !s.ends_with('-'));
    }

    #[test]
    fn default_prompt_mentions_tools() {
        for t in ["ticket_submit_for_review", "ticket_ask", "ticket_create"] {
            assert!(DEFAULT_PROMPT.contains(t));
        }
    }

    #[test]
    fn default_prompt_requires_cargo_fmt() {
        assert!(DEFAULT_PROMPT.contains("cargo fmt --all"));
    }

    #[test]
    fn default_prompt_mentions_after_this() {
        assert!(DEFAULT_PROMPT.contains("after_this=true"));
    }

    #[test]
    fn default_rebase_carries_conflict_notes() {
        let mut v = vars();
        v.notes = "conflicts in a.txt".into();
        assert!(render(DEFAULT_REBASE, &v).contains("conflicts in a.txt"));
        v.notes = String::new();
        let out = render(DEFAULT_REBASE, &v);
        assert!(!out.contains("{{") && out.trim_end().ends_with("again."));
    }

    fn step(n: u32, title: &str) -> super::super::PlanStep {
        super::super::PlanStep {
            n,
            title: title.into(),
            files: vec!["src/a.rs".into(), "src/b.rs".into()],
            new_files: vec!["src/b.rs".into()],
            change: "add the thing".into(),
            check: "cargo test a".into(),
            sub: None,
            status: super::super::StepStatus::Todo,
            note: String::new(),
        }
    }

    #[test]
    fn plan_prompt_is_built_in() {
        assert!(!DEFAULT_PLAN_PROMPT.trim().is_empty());
        assert!(DEFAULT_PLAN_PROMPT.contains("plan_save_steps"));
        assert!(DEFAULT_PLAN_PROMPT.contains("plan_update_step"));
        assert!(DEFAULT_PLAN_PROMPT.contains("plan_save_design"));
        assert!(DEFAULT_PLAN_PROMPT.contains("plan_ticket_get"));
        assert!(DEFAULT_PLAN_PROMPT.contains("press Approve"));
        for banned in [
            "docs/superpowers",
            "superpowers",
            "subagent",
            "human partner",
        ] {
            assert!(!DEFAULT_PLAN_PROMPT.contains(banned), "{banned}");
        }
    }

    #[test]
    fn plan_prompt_asks_choices_with_the_question_tool() {
        assert!(DEFAULT_PLAN_PROMPT.contains("AskUserQuestion"));
        assert!(DEFAULT_PLAN_PROMPT.contains("`## Decided`"));
    }

    #[test]
    fn plan_prompt_leaves_the_owners_words_alone() {
        assert!(DEFAULT_PLAN_PROMPT
            .contains("Otherwise keep the owner's title unless they ask you to change it."));
        assert!(DEFAULT_PLAN_PROMPT
            .contains("The owner can edit the ticket while you talk, and their words win."));
    }

    #[test]
    fn execute_plan_block_with_mock() {
        let m = std::path::Path::new("/m/T-1.html");
        let out = execute_plan_block("d", Some(m), &[step(1, "Add a")]);
        assert!(out.contains("Approved mock (build it as drawn): /m/T-1.html"));
    }

    #[test]
    fn execute_plan_block_without_mock() {
        let out = execute_plan_block("d", None, &[step(1, "Add a")]);
        assert!(!out.contains("Approved mock"));
    }

    #[test]
    fn plan_prompt_forbids_owner_gates_and_app_checks() {
        assert!(DEFAULT_PLAN_PROMPT.contains("plan_save_mock"));
        assert!(DEFAULT_PLAN_PROMPT.contains("No step may wait on the owner"));
        assert!(DEFAULT_PLAN_PROMPT.contains("without opening or launching any app"));
    }

    #[test]
    fn execute_prompt_says_approval_covers_the_plan() {
        assert!(EXECUTE_PLAN_PROMPT.contains("Approving the plan approved everything in it"));
        assert!(EXECUTE_PLAN_PROMPT.contains("not run"));
        assert!(REVIEW_PLAN_PROMPT.contains("not grounds to send back"));
    }

    #[test]
    fn execute_prompt_fixes_without_asking() {
        for want in ["Fix it and carry on", "ticket_plan_change", "`level`"] {
            assert!(EXECUTE_PLAN_PROMPT.contains(want), "{want}");
        }
        for old in [
            "Follow it exactly",
            "no neighbouring fixes",
            "The owner answers",
        ] {
            assert!(!EXECUTE_PLAN_PROMPT.contains(old), "{old}");
        }
    }

    fn event(kind: &str, run: i64, ms: u64, payload: serde_json::Value) -> EventRow {
        EventRow {
            id: 1,
            ticket_id: 1,
            run_id: Some(run),
            ms,
            kind: kind.into(),
            payload,
        }
    }

    fn changed_event(ms: u64) -> EventRow {
        let after = step(2, "Second v2");
        event(
            "plan_change_applied",
            1,
            ms,
            serde_json::json!({"n": 2, "reason": "no such API", "level": 4, "before": step(2, "Second"), "after": after}),
        )
    }

    fn decided_event(run: i64) -> EventRow {
        event(
            "decided",
            run,
            10,
            serde_json::json!({"question": "which db?", "detail": null, "decision": "sqlite", "level": 5}),
        )
    }

    #[test]
    fn review_lists_what_the_agent_settled_alone() {
        let out =
            review_decisions_block(&[decided_event(2), changed_event(20)], 2, Some(15), false)
                .expect("a block");
        for want in [
            "Level 5: which db?",
            "Decided: sqlite",
            "Level 4: changed step 2: no such API",
            "Was: Second",
            "Check: cargo test a",
        ] {
            assert!(out.contains(want), "{want}: {out}");
        }
    }

    #[test]
    fn review_skips_other_runs_and_earlier_plans() {
        let events = [decided_event(1), changed_event(10)];
        assert_eq!(review_decisions_block(&events, 2, Some(15), false), None);
        assert_eq!(review_decisions_block(&[], 2, None, false), None);
    }

    #[test]
    fn executor_and_reviewer_prompts_name_their_tools() {
        for banned in ["superpowers", "subagent", "human partner", "worktree"] {
            assert!(!EXECUTE_PLAN_PROMPT.contains(banned), "{banned}");
            assert!(!REVIEW_PLAN_PROMPT.contains(banned), "{banned}");
        }
        assert!(EXECUTE_PLAN_PROMPT.contains("ticket_step_done"));
        assert!(EXECUTE_PLAN_PROMPT.contains("ticket_plan_change"));
        assert!(REVIEW_PLAN_PROMPT.contains("review_raise_ticket"));
    }

    #[test]
    fn ticket_prompt_has_plan_block_when_approved() {
        let mut v = vars();
        let block =
            execute_plan_block("Do it small.", None, &[step(1, "Add a"), step(2, "Wire b")]);
        v.extra.push(("plan_block".into(), block));
        let out = render(DEFAULT_PROMPT, &v);
        assert!(
            out.contains("1. Add a") && out.contains("2. Wire b"),
            "{out}"
        );
        assert!(
            out.contains("Files: src/a.rs, src/b.rs (new: src/b.rs)"),
            "{out}"
        );
        assert!(out.contains("Check: cargo test a"), "{out}");
        assert!(out.contains("Do it small."), "{out}");
        assert!(out.contains("ticket_step_done"), "{out}");
        assert!(!out.contains("Planning chat with the owner"), "{out}");
        assert!(!out.contains("{{"), "{out}");
    }

    #[test]
    fn ticket_prompt_without_plan_is_unchanged() {
        let out = render(DEFAULT_PROMPT, &vars());
        assert!(
            !out.contains("ticket_step_done") && !out.contains("{{"),
            "{out}"
        );
        assert!(out.contains("Notes from previous attempts or reviewers:"));
        assert!(!out.contains("{{plan_block}}"));
    }

    #[test]
    fn proof_prompt_names_its_tools() {
        for tool in ["proof_start", "proof_try", "proof_submit"] {
            assert!(DEFAULT_PROOF.contains(tool), "{tool}");
        }
    }

    #[test]
    fn reviewer_prompt_has_plan_steps() {
        let mut done = step(1, "Add a");
        done.status = super::super::StepStatus::Done;
        done.note = "used a helper".into();
        let mut v = vars();
        v.extra.push((
            "plan_block".into(),
            review_plan_block(&[done, step(2, "Wire b")]),
        ));
        let out = render(DEFAULT_REVIEWER, &v);
        assert!(out.contains("step by step"), "{out}");
        assert!(
            out.contains("1. Add a") && out.contains("2. Wire b"),
            "{out}"
        );
        assert!(out.contains("Agent's note: used a helper"), "{out}");
        assert!(out.contains("Not marked done"), "{out}");
        assert!(!render(DEFAULT_REVIEWER, &vars()).contains("step by step"));
    }

    #[test]
    fn the_reviewer_is_told_to_check_levels() {
        let ev = EventRow {
            id: 1,
            ticket_id: 1,
            run_id: Some(1),
            ms: 0,
            kind: "decided".into(),
            payload: serde_json::json!({"question": "q", "decision": "d", "level": 3}),
        };
        let out = review_decisions_block(&[ev], 1, None, false).unwrap();
        assert!(
            out.contains("Send the ticket back if any of these should have been an 11."),
            "{out}"
        );
    }

    #[test]
    fn the_reviewer_sees_why_it_was_a_must_ask() {
        let label = hmux_core::must_ask::MustAsk::Interrupt.label();
        let block = |must_ask: Option<&str>| {
            let ev = |id, kind: &str, payload| EventRow {
                id,
                ticket_id: 1,
                run_id: Some(1),
                ms: 0,
                kind: kind.into(),
                payload,
            };
            let events = [
                ev(
                    1,
                    "ask",
                    serde_json::json!({"question": "quit it?", "level": 11, "must_ask_label": must_ask}),
                ),
                ev(2, "answer", serde_json::json!({"answer": "yes"})),
            ];
            review_decisions_block(&events, 1, None, false).unwrap()
        };
        let with = block(Some(label));
        assert!(
            with.contains(&format!("- Must ask ({label}): quit it?")),
            "{with}"
        );
        assert!(with.contains("If a must-ask reason does not fit"), "{with}");
        let without = block(None);
        assert!(without.contains("- Asked: quit it?"), "{without}");
        assert!(!without.contains("must-ask reason"), "{without}");
        assert!(!without.contains("Must ask"), "{without}");
    }

    #[test]
    fn the_plan_prompt_fills_the_must_ask_text() {
        let text = hmux_core::must_ask::must_ask_text();
        let filled = execute_plan_prompt();
        assert!(filled.contains(&text), "{filled}");
        assert!(!filled.contains("{{must_ask}}"));
        let mut v = vars();
        let block = execute_plan_block("Do it small.", None, &[step(1, "Add a")]);
        v.extra.push(("plan_block".into(), block));
        let whole = render(DEFAULT_PROMPT, &v);
        assert!(whole.contains(&text), "{whole}");
        assert!(!whole.contains("{{"), "{whole}");
    }

    #[test]
    fn license_file_present() {
        let l = include_str!("prompts/LICENSE-superpowers");
        assert!(l.contains("Jesse Vincent") && l.contains("MIT License"));
    }
    #[test]
    fn epic_plan_block_groups_steps_by_sub_task() {
        let steps = [step(1, "Part"), {
            let mut s = step(2, "Own");
            s.sub = None;
            s
        }];
        let mut steps = steps;
        steps[0].sub = Some(5);
        let out = epic_plan_block("Design!", &steps, &|id| format!("T-1.{id}"));
        assert!(
            out.contains("Design!") && out.contains("coordinate, don't execute"),
            "{out}"
        );
        assert!(out.contains("T-1.5") && out.contains("1. Part"), "{out}");
        assert!(
            out.contains("Your own steps") && out.contains("2. Own"),
            "{out}"
        );
        assert!(out.contains("ticket_step_done"), "{out}");
        let none = epic_plan_block("", &[steps[0].clone()], &|id| format!("T-1.{id}"));
        assert!(
            !none.contains("Your own steps") && !none.contains("ticket_step_done"),
            "{none}"
        );
    }

    #[test]
    fn execute_prompt_routes_rework_through_plan_change() {
        assert!(!EXECUTE_PLAN_PROMPT.contains("Revisit"));
    }

    #[test]
    fn plan_prompt_keeps_the_how_and_shortcut_rules() {
        assert!(DEFAULT_PLAN_PROMPT.contains("one sensible way"));
        assert!(DEFAULT_PLAN_PROMPT.contains("How it gets made"));
    }
}
