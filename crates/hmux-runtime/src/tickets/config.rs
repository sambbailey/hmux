//! Layered, validated board config: defaults ⊕ global ⊕ per-project.
//! Stored as raw JSON overrides (`Db::config_raw`); only overridden keys are
//! persisted so unset keys keep inheriting.

use std::path::PathBuf;

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::db::Db;
use super::prompt;
use super::{ModelPick, ModelTier, PickedBy, TicketKind, TicketState};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    Default,
    AcceptEdits,
    BypassPermissions,
}

impl PermissionMode {
    /// ACP session mode id.
    pub fn acp_id(&self) -> &'static str {
        match self {
            PermissionMode::Default => "default",
            PermissionMode::AcceptEdits => "acceptEdits",
            PermissionMode::BypassPermissions => "bypassPermissions",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentTicketMode {
    Auto,
    Hold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeStyle {
    NoFf,
    Squash,
    FfOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RerunChecks {
    Always,
    WhenBaseMoved,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnRestart {
    Block,
    AutoResume,
}

/// Who answers a sub-task's `ticket_ask`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpicQuestionsTo {
    Lead,
    Owner,
}

/// Which clashes between a merge and the checkout go to the merger agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergerFor {
    All,
    Committed,
    Off,
}

/// What happens to a ticket with nothing failed where some criteria need a Mac
/// or the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofUnproved {
    Merge,
    Wait,
}

/// Default model a ticket agent works on in advisor mode.
pub const DEFAULT_ADVISOR_BASE_MODEL: &str = "claude-sonnet-5-5";
/// Default model escalated to in advisor mode.
pub const DEFAULT_ADVISOR_MODEL: &str = "claude-opus-5-5";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardConfig {
    pub auto_start: bool,
    pub max_concurrent: u32,
    /// `None` = repo's current branch, resolved at use.
    pub base_branch: Option<String>,
    pub check_command: String,
    pub check_timeout_secs: u64,
    pub max_check_retries: u32,
    pub setup_command: String,
    /// `None` = hmux's Claude-tab default.
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Advisor mode: the agent works on `advisor_base_model` (unless `model`
    /// is set) and is switched to `advisor_model` when a trigger fires.
    pub advisor_enabled: bool,
    /// The cheaper model the agent works on in advisor mode.
    pub advisor_base_model: String,
    /// The stronger model the agent escalates to.
    pub advisor_model: String,
    /// Escalate when a ticket's checks have failed this many times in a run
    /// (0 = never on check failures).
    pub advisor_escalate_after_check_failures: u32,
    /// Escalate when the agent asks the owner a question (`ticket_ask`).
    pub advisor_escalate_on_ask: bool,
    /// The planner picks the base or escalation model for each ticket.
    pub advisor_planner_picks: bool,
    /// Escalate when the reviewer sends a ticket back.
    pub advisor_escalate_on_send_back: bool,
    pub permission_mode: PermissionMode,
    pub blocked_after_secs: u64,
    pub allow_subagents: bool,
    pub allow_teams: bool,
    pub agent_ticket_mode: AgentTicketMode,
    pub max_created_per_run: u32,
    pub max_nudges: u32,
    /// Questions and plan changes the agent rates at or below this level (0 to
    /// 10) are its own to decide. Level 11 (must ask) always goes to the owner.
    pub agents_decide_up_to: u32,
    pub ask_timeout_secs: u64,
    /// Seconds a chat tab's asking board tool waits for the owner's Allow.
    pub confirm_timeout_secs: u64,
    /// A chat may message a ticket's building agent without an @. Read live.
    pub chats_message_ticket_agents: bool,
    pub branch_template: String,
    /// `None` = existing agent-folder root, resolved at use.
    pub worktree_root: Option<PathBuf>,
    pub merge_style: MergeStyle,
    pub merge_message_template: String,
    pub rerun_checks_before_merge: RerunChecks,
    pub auto_rebase_on_behind: bool,
    /// Uncommitted edits in the checkout to a file the merge changes are
    /// combined with it; off, the merge waits for them.
    pub combine_local_edits: bool,
    /// Tickets run and merge with nobody stepping in: agents decide up to at
    /// least 9,
    /// the reviewer is on and merges, and a restart resumes. Read live; what
    /// is saved keeps its own values (see `resolved`). It can be saved
    /// anywhere, and is in force only with a check command (`unattended_on`).
    pub unattended: bool,
    /// The merger agent settles clashes hmux can't combine. Every `merger_`
    /// key is read live, not from the run's snapshot.
    pub merger_for: MergerFor,
    /// `None` = `advisor_model`.
    pub merger_model: Option<String>,
    /// `None` = the model's default effort.
    pub merger_effort: Option<String>,
    /// `None` = `agents_decide_up_to`.
    pub merger_decides_up_to: Option<u32>,
    /// Wait for the owner to apply the merger's result.
    pub merger_show_first: bool,
    /// Minutes the clashing files must be left alone before the merger starts.
    pub merger_quiet_mins: u32,
    pub merger_max_attempts: u32,
    /// Days a merger's local changes stay undoable.
    pub merger_undo_days: u32,
    pub merger_prompt: String,
    /// Seconds a base-moved rebase message may wait for the agent to go idle
    /// before it is steered into the running turn.
    pub rebase_steer_after_secs: u64,
    pub delete_branch_on_merge: bool,
    pub archive_tab_on_done: bool,
    pub on_restart: OnRestart,
    pub require_commits_to_submit: bool,
    pub notify_on: Vec<TicketState>,
    pub columns: Vec<String>,
    pub prompt_template: String,
    pub nudge_prompt: String,
    pub checks_failed_prompt: String,
    pub rebase_prompt: String,
    pub send_back_prompt: String,
    /// Planner (the Backlog planning chat): `None` = hmux's Claude-tab default.
    pub planner_model: Option<String>,
    pub planner_effort: Option<String>,
    /// Reviewer agent: reviews tickets that pass checks, before the owner.
    pub reviewer_enabled: bool,
    /// `None` = hmux's Claude-tab default.
    pub reviewer_model: Option<String>,
    pub reviewer_effort: Option<String>,
    /// Permission mode of the reviewer's tab. `Default` asks before any
    /// command outside its read-only list; edits are denied in every mode.
    pub reviewer_permission_mode: PermissionMode,
    /// Merge to base when the reviewer passes. Off: the owner still approves.
    pub reviewer_auto_merge: bool,
    /// Send-backs per run before the ticket is left for the owner.
    pub reviewer_max_rounds: u32,
    /// Follow-up tickets one run's reviews may raise.
    pub reviewer_max_raised: u32,
    /// Reviewer tabs running at once (separate from `max_concurrent`).
    pub reviewer_max_concurrent: u32,
    pub reviewer_prompt: String,
    /// Proof: before a ticket merges, hmux runs what was built and tries each
    /// acceptance criterion.
    pub proof_enabled: bool,
    pub proof_build_command: String,
    /// Empty: criteria are proved by commands only.
    pub proof_start_command: String,
    pub proof_stop_command: String,
    /// Widths the layout rules are measured at.
    pub proof_sizes: Vec<u32>,
    /// `None` = the first design guide found in the project.
    pub proof_design_guide: Option<String>,
    pub proof_model: Option<String>,
    pub proof_effort: Option<String>,
    /// Send-backs per run before an alert.
    pub proof_max_rounds: u32,
    pub proof_unproved: ProofUnproved,
    pub proof_prompt: String,
    /// Epics in In Progress, Blocked or Review at once (the lead does not
    /// count against `max_concurrent`; its sub-tasks do).
    pub epic_max_concurrent: u32,
    /// Merge-conflict hand-offs to the lead per sub-task run before the
    /// sub-task is left for the owner.
    pub epic_max_conflict_attempts: u32,
    pub epic_questions_to: EpicQuestionsTo,
    pub epic_prompt: String,
    pub epic_ready_prompt: String,
    pub epic_conflict_prompt: String,
    pub epic_question_prompt: String,
    /// Sent to the lead when its last sub-task is merged.
    pub epic_integrate_prompt: String,
}

impl Default for BoardConfig {
    fn default() -> Self {
        BoardConfig {
            auto_start: true,
            max_concurrent: 2,
            base_branch: None,
            check_command: String::new(),
            check_timeout_secs: 900,
            max_check_retries: 3,
            setup_command: String::new(),
            model: None,
            effort: None,
            advisor_enabled: false,
            advisor_base_model: DEFAULT_ADVISOR_BASE_MODEL.to_string(),
            advisor_model: DEFAULT_ADVISOR_MODEL.to_string(),
            advisor_escalate_after_check_failures: 2,
            advisor_escalate_on_ask: false,
            advisor_planner_picks: true,
            advisor_escalate_on_send_back: true,
            // Bypass lets an agent run any command as the owner, so the owner
            // has to choose it; it is never the default.
            permission_mode: PermissionMode::AcceptEdits,
            blocked_after_secs: 120,
            allow_subagents: true,
            allow_teams: false,
            agent_ticket_mode: AgentTicketMode::Auto,
            max_created_per_run: 5,
            max_nudges: 1,
            agents_decide_up_to: 6,
            ask_timeout_secs: 600,
            confirm_timeout_secs: 600,
            chats_message_ticket_agents: false,
            branch_template: "hmux/t-{{id}}-{{slug}}".to_string(),
            worktree_root: None,
            merge_style: MergeStyle::NoFf,
            merge_message_template: "{{label}}: {{title}}".to_string(),
            rerun_checks_before_merge: RerunChecks::WhenBaseMoved,
            auto_rebase_on_behind: true,
            combine_local_edits: true,
            unattended: false,
            merger_for: MergerFor::All,
            merger_model: None,
            merger_effort: None,
            merger_decides_up_to: None,
            merger_show_first: false,
            merger_quiet_mins: 2,
            merger_max_attempts: 2,
            merger_undo_days: 7,
            merger_prompt: prompt::DEFAULT_MERGER.to_string(),
            rebase_steer_after_secs: 300,
            delete_branch_on_merge: true,
            archive_tab_on_done: true,
            on_restart: OnRestart::Block,
            require_commits_to_submit: true,
            notify_on: vec![TicketState::Blocked, TicketState::Review],
            columns: ["Backlog", "In Progress", "Review", "Done"]
                .map(String::from)
                .to_vec(),
            prompt_template: prompt::DEFAULT_PROMPT.to_string(),
            nudge_prompt: prompt::DEFAULT_NUDGE.to_string(),
            checks_failed_prompt: prompt::DEFAULT_CHECKS_FAILED.to_string(),
            rebase_prompt: prompt::DEFAULT_REBASE.to_string(),
            send_back_prompt: prompt::DEFAULT_SEND_BACK.to_string(),
            planner_model: Some("claude-opus-5-5".to_string()),
            planner_effort: None,
            reviewer_enabled: false,
            reviewer_model: None,
            reviewer_effort: None,
            reviewer_permission_mode: PermissionMode::Default,
            reviewer_auto_merge: false,
            reviewer_max_rounds: 3,
            reviewer_max_raised: 3,
            reviewer_max_concurrent: 1,
            reviewer_prompt: prompt::DEFAULT_REVIEWER.to_string(),
            proof_enabled: false,
            proof_build_command: String::new(),
            proof_start_command: String::new(),
            proof_stop_command: String::new(),
            proof_sizes: vec![375, 768, 1280],
            proof_design_guide: None,
            proof_model: Some(DEFAULT_ADVISOR_BASE_MODEL.to_string()),
            proof_effort: Some("medium".to_string()),
            proof_max_rounds: 2,
            proof_unproved: ProofUnproved::Merge,
            proof_prompt: prompt::DEFAULT_PROOF.to_string(),
            epic_max_concurrent: 1,
            epic_max_conflict_attempts: 3,
            epic_questions_to: EpicQuestionsTo::Lead,
            epic_prompt: prompt::DEFAULT_EPIC.to_string(),
            epic_ready_prompt: prompt::DEFAULT_EPIC_READY.to_string(),
            epic_conflict_prompt: prompt::DEFAULT_EPIC_CONFLICT.to_string(),
            epic_question_prompt: prompt::DEFAULT_EPIC_QUESTION.to_string(),
            epic_integrate_prompt: prompt::DEFAULT_EPIC_INTEGRATE.to_string(),
        }
    }
}

/// The model a ticket's agent is started on, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartModel {
    /// `None` = hmux's Claude-tab default.
    pub model: Option<String>,
    /// `None` when the settings alone decided.
    pub tier: Option<ModelTier>,
    /// `planner`, `owner`, `default` (no pick) or `settings`.
    pub by: &'static str,
    pub reason: String,
}

impl BoardConfig {
    /// What a ticket starts on, on a config whose `model` a run has already
    /// cleared for the advisor. An epic's lead keeps the board's own setting.
    pub fn start_model(&self, kind: TicketKind, pick: Option<&ModelPick>) -> StartModel {
        let settings =
            !(self.advisor_enabled && self.advisor_planner_picks) || kind == TicketKind::Epic;
        let (tier, by, reason) = match pick {
            _ if settings => (None, "settings", String::new()),
            None => (Some(ModelTier::Base), "default", String::new()),
            Some(p) => {
                let by = match p.by {
                    PickedBy::Planner => "planner",
                    PickedBy::Owner => "owner",
                };
                (Some(p.tier), by, p.reason.clone())
            }
        };
        let model = match tier {
            Some(ModelTier::Stronger) => Some(self.advisor_model.clone()),
            _ => self.agent_model(),
        };
        StartModel {
            model,
            tier,
            by,
            reason,
        }
    }

    /// The model a ticket's agent starts on: `model`, or in advisor mode
    /// `advisor_base_model` when none is set. (A run clears `model` when the
    /// advisor is on, so there it is the model the run escalated to.)
    pub fn agent_model(&self) -> Option<String> {
        match &self.model {
            Some(m) => Some(m.clone()),
            None if self.advisor_enabled => Some(self.advisor_base_model.clone()),
            None => None,
        }
    }

    /// Unattended is set, and there is a check command to test merges with.
    pub fn unattended_on(&self) -> bool {
        self.unattended && !self.check_command.trim().is_empty()
    }

    /// The settings in force: with `unattended` on, it lays over what is saved.
    pub fn resolved(mut self) -> BoardConfig {
        self.unattended = self.unattended_on();
        if self.unattended {
            self.agents_decide_up_to = self.agents_decide_up_to.max(9);
            self.reviewer_enabled = true;
            self.reviewer_auto_merge = true;
            self.on_restart = OnRestart::AutoResume;
        }
        self
    }

    /// The highest level the merger settles itself. Its scale stops at 10, which
    /// always goes to the owner, so "Same as agents" is at most 9.
    pub fn merger_limit(&self) -> u32 {
        self.merger_decides_up_to
            .unwrap_or_else(|| self.agents_decide_up_to.min(9))
    }

    /// Every merger key (and `unattended`) is read live: a change reaches tickets already running.
    pub(super) fn take_live_merger(&mut self, live: &BoardConfig) {
        let l = live.clone();
        self.unattended = l.unattended_on();
        self.combine_local_edits = l.combine_local_edits;
        self.merger_for = l.merger_for;
        self.merger_model = l.merger_model;
        self.merger_effort = l.merger_effort;
        self.merger_decides_up_to = l.merger_decides_up_to;
        self.merger_show_first = l.merger_show_first;
        self.merger_quiet_mins = l.merger_quiet_mins;
        self.merger_max_attempts = l.merger_max_attempts;
        self.merger_undo_days = l.merger_undo_days;
        self.merger_prompt = l.merger_prompt;
    }

    /// The model to escalate to now, if advisor mode is on and the agent is
    /// not already on it. A run's snapshot records the escalation by setting
    /// `model` to the advisor model, so this is `None` afterwards.
    pub fn escalation_target(&self) -> Option<String> {
        (self.advisor_enabled && self.agent_model().as_deref() != Some(self.advisor_model.as_str()))
            .then(|| self.advisor_model.clone())
    }
}

/// defaults ⊕ global ⊕ project, merged key by key. Unknown keys are ignored.
pub fn effective(global: Option<&Value>, project: Option<&Value>) -> Result<BoardConfig> {
    let defaults = serde_json::to_value(BoardConfig::default())?;
    let mut merged = defaults.clone();
    let base = merged
        .as_object_mut()
        .ok_or_else(|| anyhow!("default config is not an object"))?;
    for layer in [global, project].into_iter().flatten() {
        match layer {
            Value::Object(m) => {
                for (k, v) in m {
                    base.insert(k.clone(), v.clone());
                }
            }
            _ => bail!("board config must be a JSON object"),
        }
    }
    // A saved template that is an earlier default verbatim was never
    // customised: use the current one. Earlier defaults: without the trailing
    // `{{epic_scope}}` block, and with `T-{{id}}` where it now says `{{label}}`.
    if let (Some(base), Some(defs)) = (merged.as_object_mut(), defaults.as_object()) {
        for (k, d) in defs {
            let Some(new) = d.as_str() else { continue };
            let bare = new.strip_suffix("\n{{epic_scope}}").unwrap_or(new);
            let mut olds = Vec::new();
            // Earlier wording (see `EARLIER_WORDING`), also in the older forms.
            let older = prompt::EARLIER_WORDING
                .iter()
                .fold(new.to_string(), |t, (now, was)| t.replace(now, was));
            let older_bare = older.strip_suffix("\n{{epic_scope}}").unwrap_or(&older);
            if older != new {
                olds.push(older.clone());
                olds.push(older_bare.to_string());
            }
            for s in [new, bare, older.as_str(), older_bare] {
                if s.contains("{{label}}") {
                    olds.push(s.replace("{{label}}", "T-{{id}}"));
                }
            }
            if bare != new {
                olds.push(bare.to_string());
            }
            if olds
                .iter()
                .any(|o| base.get(k).and_then(Value::as_str) == Some(o.as_str()))
            {
                base.insert(k.clone(), d.clone());
            }
        }
    }
    Ok(serde_json::from_value(merged)?)
}

/// Field-level problems as `(key, message)`.
pub fn validate(c: &BoardConfig) -> Result<(), Vec<(String, String)>> {
    let mut errs: Vec<(String, String)> = Vec::new();
    let mut bad = |k: &str, m: &str| errs.push((k.to_string(), m.to_string()));
    if c.max_concurrent < 1 {
        bad("max_concurrent", "must be at least 1");
    }
    if c.epic_max_concurrent < 1 {
        bad("epic_max_concurrent", "must be at least 1");
    }
    if c.epic_max_conflict_attempts < 1 {
        bad("epic_max_conflict_attempts", "must be at least 1");
    }
    if c.check_timeout_secs < 1 {
        bad("check_timeout_secs", "must be at least 1");
    }
    if c.agents_decide_up_to > 10 {
        bad(
            "agents_decide_up_to",
            "must be 0 to 10; must-ask questions (level 11) always come to you",
        );
    }
    if c.ask_timeout_secs < 1 {
        bad("ask_timeout_secs", "must be at least 1");
    }
    if c.confirm_timeout_secs < 10 {
        bad("confirm_timeout_secs", "must be at least 10");
    }
    if c.blocked_after_secs < 1 {
        bad("blocked_after_secs", "must be at least 1");
    }
    if c.reviewer_max_concurrent < 1 {
        bad("reviewer_max_concurrent", "must be at least 1");
    }
    for (k, v, lo, hi) in [
        ("merger_decides_up_to", c.merger_decides_up_to, 1, 9),
        ("merger_quiet_mins", Some(c.merger_quiet_mins), 0, 60),
        ("merger_max_attempts", Some(c.merger_max_attempts), 1, 5),
        ("merger_undo_days", Some(c.merger_undo_days), 1, 30),
    ] {
        if v.is_some_and(|v| v < lo || v > hi) {
            bad(k, &format!("must be {lo} to {hi}"));
        }
    }
    if !(1..=5).contains(&c.proof_sizes.len())
        || c.proof_sizes.iter().any(|w| !(320..=3840).contains(w))
    {
        bad("proof_sizes", "must be 1 to 5 widths from 320 to 3840");
    }
    if !(1..=5).contains(&c.proof_max_rounds) {
        bad("proof_max_rounds", "must be 1 to 5");
    }
    for (k, m) in [
        ("advisor_model", &c.advisor_model),
        ("advisor_base_model", &c.advisor_base_model),
    ] {
        if !hmux_core::models::valid_model(m) {
            bad(k, "must be opus, sonnet, haiku or a claude-… model id");
        }
    }
    if c.columns.len() != 4 {
        bad("columns", "must have exactly 4 names");
    } else if c.columns.iter().any(|n| n.trim().is_empty()) {
        bad("columns", "names must not be blank");
    }
    if c.branch_template.trim().is_empty() {
        bad("branch_template", "must not be empty");
    } else if !c.branch_template.contains("{{id}}") {
        bad("branch_template", "must contain {{id}}");
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs)
    }
}

/// Effective config for a project (defaults ⊕ global ⊕ project).
pub fn load(db: &Db, project: &str) -> Result<BoardConfig> {
    let g = db.config_raw(None)?;
    let p = db.config_raw(Some(project))?;
    effective(g.as_ref(), p.as_ref())
}

/// The project's settings in force (see `BoardConfig::resolved`).
pub fn in_force(db: &Db, project: &str) -> Result<BoardConfig> {
    Ok(load(db, project)?.resolved())
}

/// Why `save_override_checked` refused a change.
#[derive(Debug)]
pub enum SaveError {
    /// The resulting config has field-level problems `(key, message)`.
    Invalid(Vec<(String, String)>),
    /// Anything else (bad shape or type, storage failure).
    Other(anyhow::Error),
}

impl From<anyhow::Error> for SaveError {
    fn from(e: anyhow::Error) -> Self {
        SaveError::Other(e)
    }
}

/// Apply `partial` to the stored overrides for `project` (`None` = global).
/// A `null` value removes that override. The resulting effective config is
/// validated before anything is written.
pub fn save_override_checked(
    db: &mut Db,
    project: Option<&str>,
    partial: &Value,
) -> Result<(), SaveError> {
    let Value::Object(changes) = partial else {
        return Err(anyhow!("config changes must be a JSON object").into());
    };
    let mut layer: Map<String, Value> = match db.config_raw(project)? {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    for (k, v) in changes {
        if v.is_null() {
            layer.remove(k);
        } else {
            layer.insert(k.clone(), v.clone());
        }
    }
    let new_layer = Value::Object(layer);
    let cfg = match project {
        None => effective(Some(&new_layer), None)?,
        Some(_) => {
            let g = db.config_raw(None)?;
            effective(g.as_ref(), Some(&new_layer))?
        }
    };
    validate(&cfg).map_err(SaveError::Invalid)?;
    db.set_config_raw(project, &new_layer)?;
    Ok(())
}

/// `save_override_checked` with the problems folded into one error message.
pub fn save_override(db: &mut Db, project: Option<&str>, partial: &Value) -> Result<()> {
    save_override_checked(db, project, partial).map_err(|e| match e {
        SaveError::Invalid(errs) => {
            let list = errs
                .iter()
                .map(|(k, m)| format!("{k}: {m}"))
                .collect::<Vec<_>>()
                .join("; ");
            anyhow!("invalid board config ({list})")
        }
        SaveError::Other(e) => e,
    })
}

/// Keys explicitly set in a raw override layer (for "inherited" labels).
pub fn overridden_keys(raw: Option<&Value>) -> Vec<String> {
    match raw {
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn saved_old_default_template_upgrades_to_label() {
        let old = prompt::DEFAULT_PROMPT.replace("{{label}}", "T-{{id}}");
        assert_ne!(old, prompt::DEFAULT_PROMPT);
        let saved = json!({
            "prompt_template": old,
            "merge_message_template": "T-{{id}}: {{title}}",
            "nudge_prompt": "my own T-{{id}} nudge",
        });
        let c = effective(Some(&saved), None).unwrap();
        assert_eq!(c.prompt_template, prompt::DEFAULT_PROMPT);
        assert_eq!(c.merge_message_template, "{{label}}: {{title}}");
        // A customised template is left alone.
        assert_eq!(c.nudge_prompt, "my own T-{{id}} nudge");
    }

    #[test]
    fn saved_default_without_epic_scope_upgrades() {
        for (key, cur) in [
            ("prompt_template", prompt::DEFAULT_PROMPT),
            ("reviewer_prompt", prompt::DEFAULT_REVIEWER),
        ] {
            let bare = cur.strip_suffix("\n{{epic_scope}}").unwrap();
            for old in [bare.to_string(), bare.replace("{{label}}", "T-{{id}}")] {
                let c = effective(Some(&json!({ key: old })), None).unwrap();
                let got = serde_json::to_value(&c).unwrap();
                assert_eq!(got[key], json!(cur), "{key}");
            }
            let own = format!("{bare}extra");
            let c = effective(Some(&json!({ key: own })), None).unwrap();
            assert_eq!(serde_json::to_value(&c).unwrap()[key], json!(own));
        }
    }

    #[test]
    fn saved_old_epic_prompt_upgrades_to_integration_ending() {
        let old = prompt::DEFAULT_EPIC.replace(
            prompt::EPIC_INTEGRATE_BULLET,
            prompt::EPIC_OLD_CHECKS_BULLET,
        );
        assert_ne!(old, prompt::DEFAULT_EPIC);
        for saved in [old.clone(), old.replace("{{label}}", "T-{{id}}")] {
            let c = effective(Some(&json!({ "epic_prompt": saved })), None).unwrap();
            assert_eq!(c.epic_prompt, prompt::DEFAULT_EPIC);
        }
        let own = format!("{old}mine");
        let c = effective(Some(&json!({ "epic_prompt": own })), None).unwrap();
        assert_eq!(c.epic_prompt, own);
    }

    #[test]
    fn saved_defaults_from_before_the_submit_ran_the_checks_upgrade() {
        for (key, cur, now, was) in [
            (
                "prompt_template",
                prompt::DEFAULT_PROMPT,
                "- Run the tests for what you changed before submitting, and fix what they report.",
                "- Run `{{check_command}}` yourself before submitting, and fix what it reports.",
            ),
            (
                "checks_failed_prompt",
                prompt::DEFAULT_CHECKS_FAILED,
                "Fix the problems, rerun what failed, commit, and call `ticket_submit_for_review` again. Submitting runs the full checks, so don't run them yourself first.",
                "Fix the problems, commit, and call `ticket_submit_for_review` again.",
            ),
            (
                "rebase_prompt",
                prompt::DEFAULT_REBASE,
                "run the project's tests again ({{check_hint}})",
                "re-run the checks",
            ),
            (
                "reviewer_prompt",
                prompt::DEFAULT_REVIEWER,
                "and run the targeted tests you need",
                "and run `{{check_command}}` if useful",
            ),
        ] {
            let old = cur.replace(now, was);
            assert_ne!(old, cur, "{key}");
            let c = effective(Some(&json!({ key: old })), None).unwrap();
            assert_eq!(serde_json::to_value(&c).unwrap()[key], json!(cur), "{key}");
            let own = format!("{old}mine");
            let c = effective(Some(&json!({ key: own })), None).unwrap();
            assert_eq!(serde_json::to_value(&c).unwrap()[key], json!(own), "{key}");
        }
    }

    #[test]
    fn unattended_lays_over_the_settings() {
        let saved = BoardConfig {
            unattended: true,
            check_command: "make test".into(),
            ..BoardConfig::default()
        };
        let r = saved.clone().resolved();
        assert_eq!(r.agents_decide_up_to, 9);
        assert!(r.reviewer_enabled && r.reviewer_auto_merge);
        assert_eq!(r.on_restart, OnRestart::AutoResume);
        // What is saved keeps its own values.
        assert_eq!(saved.agents_decide_up_to, 6);
        assert!(!saved.reviewer_enabled);
        // Off changes nothing.
        let off = BoardConfig::default();
        assert_eq!(off.clone().resolved(), off);
        let ten = BoardConfig {
            agents_decide_up_to: 10,
            ..saved
        };
        assert_eq!(ten.resolved().agents_decide_up_to, 10);
    }

    #[test]
    fn a_hand_set_merger_level_wins() {
        let on = |m: Option<u32>| {
            BoardConfig {
                unattended: true,
                check_command: "t".into(),
                merger_decides_up_to: m,
                ..BoardConfig::default()
            }
            .resolved()
        };
        assert_eq!(on(None).merger_limit(), 9);
        assert_eq!(on(Some(4)).merger_limit(), 4);
    }

    #[test]
    fn unattended_is_in_force_only_with_a_check_command() {
        let mut db = Db::open_in_memory().unwrap();
        let save = |db: &mut Db, p: Option<&str>, v: Value| save_override(db, p, &v).unwrap();
        save(&mut db, None, json!({"unattended": true}));
        save(&mut db, Some("p"), json!({"check_command": "t"}));
        save(
            &mut db,
            Some("r"),
            json!({"check_command": "t", "unattended": false}),
        );
        let p = in_force(&db, "p").unwrap();
        assert!(p.unattended && p.agents_decide_up_to >= 9);
        let q = in_force(&db, "q").unwrap();
        assert!(!q.unattended && !q.reviewer_auto_merge);
        assert_eq!(q.agents_decide_up_to, 6);
        assert!(!in_force(&db, "r").unwrap().unattended);
        // Clearing the command is accepted and turns it off.
        save(&mut db, Some("p"), json!({"check_command": null}));
        assert!(!in_force(&db, "p").unwrap().unattended);
        // One in the defaults is inherited.
        save(&mut db, None, json!({"check_command": "t"}));
        assert!(in_force(&db, "q").unwrap().unattended);
    }

    #[test]
    fn a_run_without_its_own_check_command_stays_attended() {
        let with = |command: &str| BoardConfig {
            unattended: true,
            check_command: command.into(),
            ..BoardConfig::default()
        };
        let took = |mut snapshot: BoardConfig, live: &BoardConfig| {
            snapshot.take_live_merger(live);
            snapshot.resolved().unattended
        };
        assert!(took(with("t"), &with("t")));
        assert!(!took(with(""), &with("t")));
        assert!(!took(with("t"), &with("")));
    }

    #[test]
    fn merger_settings_validate() {
        let ok = |k: &str, v: Value| {
            let c = effective(Some(&json!({ k: v })), None).unwrap();
            validate(&c).map_err(|e| e.into_iter().map(|(k, _)| k).collect::<Vec<_>>())
        };
        for (key, lo, hi) in [
            ("merger_decides_up_to", 1u32, 9u32),
            ("merger_quiet_mins", 0, 60),
            ("merger_max_attempts", 1, 5),
            ("merger_undo_days", 1, 30),
        ] {
            assert_eq!(ok(key, json!(lo)), Ok(()), "{key}");
            assert_eq!(ok(key, json!(hi)), Ok(()), "{key}");
            assert_eq!(ok(key, json!(hi + 1)), Err(vec![key.to_string()]));
            if lo > 0 {
                assert_eq!(ok(key, json!(lo - 1)), Err(vec![key.to_string()]));
            }
        }
        for v in ["all", "committed", "off"] {
            assert_eq!(ok("merger_for", json!(v)), Ok(()), "{v}");
        }
        assert!(effective(Some(&json!({"merger_for": "some"})), None).is_err());
    }

    #[test]
    fn an_old_saved_config_loads_with_the_defaults() {
        let c = effective(Some(&json!({"max_concurrent": 3})), None).unwrap();
        assert!(c.combine_local_edits);
        assert_eq!(c.merger_for, MergerFor::All);
        assert_eq!(c.merger_model, None);
        assert_eq!(c.merger_effort, None);
        assert_eq!(c.merger_decides_up_to, None);
        assert!(!c.merger_show_first);
        assert_eq!(c.merger_quiet_mins, 2);
        assert_eq!(c.merger_max_attempts, 2);
        assert_eq!(c.merger_undo_days, 7);
        assert_eq!(c.merger_prompt, prompt::DEFAULT_MERGER);
    }

    #[test]
    fn defaults_match_spec() {
        let c = BoardConfig::default();
        assert!(c.auto_start);
        assert_eq!(c.max_concurrent, 2);
        assert_eq!(c.permission_mode, PermissionMode::AcceptEdits);
        assert_eq!(c.max_created_per_run, 5);
        assert_eq!(c.max_nudges, 1);
        assert_eq!(c.branch_template, "hmux/t-{{id}}-{{slug}}");
        assert_eq!(c.merge_message_template, "{{label}}: {{title}}");
        assert_eq!(c.blocked_after_secs, 120);
        assert_eq!(c.check_timeout_secs, 900);
        assert_eq!(c.confirm_timeout_secs, 600);
        assert!(!c.allow_teams && c.allow_subagents);
        assert_eq!(c.notify_on, vec![TicketState::Blocked, TicketState::Review]);
        assert_eq!(c.columns, ["Backlog", "In Progress", "Review", "Done"]);
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn epic_defaults() {
        let c = BoardConfig::default();
        assert_eq!(c.epic_max_concurrent, 1);
        assert_eq!(c.epic_max_conflict_attempts, 3);
        assert_eq!(c.epic_questions_to, EpicQuestionsTo::Lead);
        for t in [
            &c.epic_prompt,
            &c.epic_ready_prompt,
            &c.epic_conflict_prompt,
            &c.epic_question_prompt,
            &c.epic_integrate_prompt,
        ] {
            assert!(!t.is_empty());
        }
        let c: BoardConfig = serde_json::from_value(json!({"epic_questions_to": "owner"})).unwrap();
        assert_eq!(c.epic_questions_to, EpicQuestionsTo::Owner);
    }

    #[test]
    fn reviewer_defaults_are_off_and_bounded() {
        let c = BoardConfig::default();
        assert!(!c.reviewer_enabled);
        assert!(!c.reviewer_auto_merge);
        assert_eq!(c.reviewer_max_rounds, 3);
        assert_eq!(c.reviewer_max_raised, 3);
        assert_eq!(c.reviewer_max_concurrent, 1);
        assert_eq!(c.reviewer_model, None);
        assert_eq!(c.reviewer_effort, None);
        assert_eq!(c.reviewer_permission_mode, PermissionMode::Default);
        assert_eq!(c.reviewer_prompt, prompt::DEFAULT_REVIEWER);
        assert!(validate(&c).is_ok());
        let bad = BoardConfig {
            reviewer_max_concurrent: 0,
            ..Default::default()
        };
        assert_eq!(validate(&bad).unwrap_err()[0].0, "reviewer_max_concurrent");
    }

    #[test]
    fn proof_defaults_are_off_and_bounded() {
        let c = BoardConfig::default();
        assert!(!c.proof_enabled);
        assert_eq!(c.proof_sizes, [375, 768, 1280]);
        assert_eq!(c.proof_model.as_deref(), Some(DEFAULT_ADVISOR_BASE_MODEL));
        assert_eq!(c.proof_effort.as_deref(), Some("medium"));
        assert_eq!(c.proof_max_rounds, 2);
        assert_eq!(c.proof_unproved, ProofUnproved::Merge);
        assert_eq!(c.proof_design_guide, None);
        assert!(validate(&c).is_ok());
        for (sizes, rounds, key) in [
            (vec![], 2, "proof_sizes"),
            (vec![319], 2, "proof_sizes"),
            (vec![400; 6], 2, "proof_sizes"),
            (vec![400], 0, "proof_max_rounds"),
            (vec![400], 6, "proof_max_rounds"),
        ] {
            let bad = BoardConfig {
                proof_sizes: sizes,
                proof_max_rounds: rounds,
                ..Default::default()
            };
            assert_eq!(validate(&bad).unwrap_err()[0].0, key);
        }
    }

    #[test]
    fn unattended_leaves_proof_alone() {
        let c = BoardConfig {
            unattended: true,
            ..Default::default()
        }
        .resolved();
        assert!(!c.proof_enabled);
        assert_eq!(c.proof_unproved, ProofUnproved::Merge);
        assert_eq!(c.proof_max_rounds, 2);
    }

    #[test]
    fn a_config_saved_before_proof_loads_with_the_defaults() {
        let c = effective(Some(&json!({ "reviewer_enabled": true })), None).unwrap();
        assert!(!c.proof_enabled);
        assert_eq!(c.proof_prompt, prompt::DEFAULT_PROOF);
        assert_eq!(c.proof_sizes, [375, 768, 1280]);
    }

    #[test]
    fn planner_model_defaults_to_opus() {
        let c = BoardConfig::default();
        assert_eq!(c.planner_model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(c.planner_effort, None);
        // An old config without the keys inherits the default.
        let c: BoardConfig = serde_json::from_value(json!({"max_concurrent": 4})).unwrap();
        assert_eq!(c.planner_model.as_deref(), Some("claude-opus-5-5"));
        // Saved overrides load, and null clears the model.
        let c = effective(
            Some(&json!({"planner_model": "claude-sonnet-5-5", "planner_effort": "high"})),
            None,
        )
        .unwrap();
        assert_eq!(c.planner_model.as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(c.planner_effort.as_deref(), Some("high"));
    }

    #[test]
    fn old_config_json_without_reviewer_keys_loads_defaults() {
        let c: BoardConfig = serde_json::from_value(json!({"max_concurrent": 4})).unwrap();
        assert_eq!(c.max_concurrent, 4);
        assert!(!c.reviewer_enabled);
        assert_eq!(c.reviewer_max_rounds, 3);
        let c = effective(
            Some(&json!({"reviewer_enabled": true, "reviewer_model": "opus"})),
            None,
        )
        .unwrap();
        assert!(c.reviewer_enabled && c.reviewer_model.as_deref() == Some("opus"));
    }

    #[test]
    fn advisor_defaults_and_agent_model() {
        let mut c = BoardConfig::default();
        assert!(!c.advisor_enabled);
        assert_eq!(c.advisor_model, "claude-opus-5-5");
        assert_eq!(c.agent_model(), None, "off: model untouched");
        c.advisor_enabled = true;
        assert_eq!(c.agent_model().as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(c.escalation_target().as_deref(), Some("claude-opus-5-5"));
        c.model = Some("claude-opus-5-5".into());
        assert_eq!(c.escalation_target(), None, "already on the advisor model");
        c.model = Some("haiku".into());
        assert_eq!(
            c.agent_model().as_deref(),
            Some("haiku"),
            "explicit model wins"
        );
        c.model = None;
        c.advisor_base_model = "haiku".into();
        assert_eq!(
            c.agent_model().as_deref(),
            Some("haiku"),
            "base model is configurable"
        );
        c.advisor_base_model = "claude-sonnet-5-5".into();
        c.advisor_model = "gpt".into();
        assert!(validate(&c).is_err());
        c.advisor_model = "opus".into();
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn advisor_trigger_defaults() {
        let c = BoardConfig::default();
        assert!(c.advisor_planner_picks);
        assert!(c.advisor_escalate_on_send_back);
        assert!(!c.advisor_escalate_on_ask);
    }

    #[test]
    fn a_board_that_set_escalate_on_ask_keeps_it() {
        let mut db = Db::open_in_memory().unwrap();
        save_override(
            &mut db,
            Some("A"),
            &json!({"advisor_escalate_on_ask": true}),
        )
        .unwrap();
        assert!(load(&db, "A").unwrap().advisor_escalate_on_ask);
        assert!(!load(&db, "B").unwrap().advisor_escalate_on_ask);
    }

    #[test]
    fn advisor_switch_persists_and_resets() {
        let mut db = Db::open_in_memory().unwrap();
        assert!(!load(&db, "A").unwrap().advisor_enabled);
        save_override(
            &mut db,
            None,
            &json!({"advisor_enabled": true, "advisor_model": "opus"}),
        )
        .unwrap();
        let c = load(&db, "A").unwrap();
        assert!(c.advisor_enabled && c.advisor_model == "opus");
        save_override(&mut db, Some("A"), &json!({"advisor_enabled": false})).unwrap();
        assert!(
            !load(&db, "A").unwrap().advisor_enabled,
            "project overrides global"
        );
        assert!(save_override(&mut db, None, &json!({"advisor_base_model": "gpt"})).is_err());
    }

    #[test]
    fn project_overrides_global_overrides_default() {
        let g = json!({"max_concurrent": 4, "model": "opus"});
        let p = json!({"max_concurrent": 1});
        let c = effective(Some(&g), Some(&p)).unwrap();
        assert_eq!(c.max_concurrent, 1);
        assert_eq!(c.model.as_deref(), Some("opus"));
        assert_eq!(c.max_nudges, 1);
    }

    #[test]
    fn null_resets_override() {
        let mut db = Db::open_in_memory().unwrap();
        save_override(&mut db, Some("A"), &json!({"max_concurrent": 3})).unwrap();
        assert_eq!(load(&db, "A").unwrap().max_concurrent, 3);
        assert_eq!(
            overridden_keys(db.config_raw(Some("A")).unwrap().as_ref()),
            vec!["max_concurrent"]
        );
        save_override(&mut db, Some("A"), &json!({"max_concurrent": null})).unwrap();
        assert_eq!(load(&db, "A").unwrap().max_concurrent, 2);
        assert!(overridden_keys(db.config_raw(Some("A")).unwrap().as_ref()).is_empty());
    }

    #[test]
    fn invalid_config_rejected_and_not_saved() {
        let mut db = Db::open_in_memory().unwrap();
        let err = save_override(&mut db, Some("A"), &json!({"max_concurrent": 0})).unwrap_err();
        assert!(err.to_string().contains("max_concurrent"), "{err}");
        assert!(db.config_raw(Some("A")).unwrap().is_none());
        assert_eq!(load(&db, "A").unwrap().max_concurrent, 2);
        // Wrong type is rejected too, and a bad global is caught at the global layer.
        assert!(save_override(&mut db, None, &json!({"max_concurrent": "x"})).is_err());
        let err = save_override(&mut db, None, &json!({"branch_template": "no-id"})).unwrap_err();
        assert!(err.to_string().contains("branch_template"), "{err}");
        assert!(db.config_raw(None).unwrap().is_none());
    }

    #[test]
    fn agents_decide_up_to_takes_0_to_10() {
        assert_eq!(BoardConfig::default().agents_decide_up_to, 6);
        let at = |n| BoardConfig {
            agents_decide_up_to: n,
            ..Default::default()
        };
        for n in [0, 9, 10] {
            assert!(validate(&at(n)).is_ok(), "{n}");
        }
        let errs = validate(&at(11)).unwrap_err();
        assert_eq!(errs[0].0, "agents_decide_up_to");
    }

    #[test]
    fn chats_message_ticket_agents_is_off_and_a_project_overrides_it() {
        let on = |g: Option<bool>, p: Option<bool>| {
            let v = |b| json!({"chats_message_ticket_agents": b});
            effective(g.map(v).as_ref(), p.map(v).as_ref())
                .unwrap()
                .chats_message_ticket_agents
        };
        assert!(!on(None, None));
        assert!(on(Some(true), None));
        assert!(!on(Some(true), Some(false)));
        assert!(on(Some(false), Some(true)));
    }

    #[test]
    fn confirm_timeout_has_a_minimum() {
        let mut db = Db::open_in_memory().unwrap();
        let err =
            save_override(&mut db, Some("A"), &json!({"confirm_timeout_secs": 5})).unwrap_err();
        assert!(err.to_string().contains("confirm_timeout_secs"), "{err}");
        save_override(&mut db, Some("A"), &json!({"confirm_timeout_secs": 10})).unwrap();
        assert_eq!(load(&db, "A").unwrap().confirm_timeout_secs, 10);
    }

    #[test]
    fn invalid_project_override_rejected_even_with_valid_global() {
        let mut db = Db::open_in_memory().unwrap();
        save_override(&mut db, None, &json!({"max_concurrent": 4})).unwrap();
        assert!(save_override(&mut db, Some("A"), &json!({"columns": ["a", "b"]})).is_err());
        assert!(db.config_raw(Some("A")).unwrap().is_none());
        assert_eq!(load(&db, "A").unwrap().max_concurrent, 4);
    }

    #[test]
    fn unknown_keys_ignored() {
        let mut db = Db::open_in_memory().unwrap();
        db.set_config_raw(None, &json!({"bogus": 1})).unwrap();
        assert_eq!(load(&db, "A").unwrap(), BoardConfig::default());
    }

    #[test]
    fn enums_use_snake_case_and_acp_ids() {
        let c = effective(
            Some(&json!({
                "permission_mode": "accept_edits",
                "merge_style": "ff_only",
                "rerun_checks_before_merge": "when_base_moved",
                "on_restart": "auto_resume",
                "agent_ticket_mode": "hold",
            })),
            None,
        )
        .unwrap();
        assert_eq!(c.permission_mode, PermissionMode::AcceptEdits);
        assert_eq!(c.merge_style, MergeStyle::FfOnly);
        assert_eq!(c.on_restart, OnRestart::AutoResume);
        assert_eq!(c.agent_ticket_mode, AgentTicketMode::Hold);
        assert_eq!(PermissionMode::Default.acp_id(), "default");
        assert_eq!(PermissionMode::AcceptEdits.acp_id(), "acceptEdits");
        assert_eq!(
            PermissionMode::BypassPermissions.acp_id(),
            "bypassPermissions"
        );
    }

    #[test]
    fn validate_lists_each_bad_key() {
        let c = BoardConfig {
            max_concurrent: 0,
            check_timeout_secs: 0,
            columns: vec![],
            branch_template: String::new(),
            ..Default::default()
        };
        let keys: Vec<String> = validate(&c).unwrap_err().into_iter().map(|e| e.0).collect();
        assert_eq!(
            keys,
            [
                "max_concurrent",
                "check_timeout_secs",
                "columns",
                "branch_template"
            ]
        );
    }

    #[test]
    fn zero_epic_caps_rejected() {
        let c = BoardConfig {
            epic_max_concurrent: 0,
            epic_max_conflict_attempts: 0,
            ..Default::default()
        };
        let keys: Vec<String> = validate(&c).unwrap_err().into_iter().map(|e| e.0).collect();
        assert_eq!(keys, ["epic_max_concurrent", "epic_max_conflict_attempts"]);
    }

    #[test]
    fn blocked_after_zero_rejected() {
        let c = BoardConfig {
            blocked_after_secs: 0,
            ..Default::default()
        };
        let keys: Vec<String> = validate(&c).unwrap_err().into_iter().map(|e| e.0).collect();
        assert_eq!(keys, ["blocked_after_secs"]);
    }

    #[test]
    fn blank_column_rejected() {
        let mut c = BoardConfig::default();
        c.columns[1] = "  ".into();
        let keys: Vec<String> = validate(&c).unwrap_err().into_iter().map(|e| e.0).collect();
        assert_eq!(keys, ["columns"]);
    }
}
