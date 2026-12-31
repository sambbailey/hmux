//! Recording `TicketHost` for engine tests.

use crate::tickets::host::EditSession;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use jiff::tz::TimeZone;

use crate::acp_runtime::subagents::StartPicks;
use crate::link::board::Fail;
use crate::tickets::config::BoardConfig;
use crate::tickets::confirm::ConfirmRequest;
use crate::tickets::host::TicketHost;
use crate::tickets::{Ticket, TicketState};

#[derive(Debug, Clone, PartialEq)]
pub enum HostCall {
    CreateTab {
        name: String,
        cwd: PathBuf,
    },
    RestorePicks {
        agent: String,
        mode: String,
        model: Option<String>,
        effort: Option<String>,
    },
    Resume(String),
    CreateMergerTab {
        agent: String,
        cwd: PathBuf,
        model: Option<String>,
    },
    Note {
        agent: String,
        text: String,
    },
    AllowAsks {
        asker: String,
        targets: Vec<String>,
    },
    CreateProofTab {
        name: String,
        cwd: PathBuf,
        model: Option<String>,
        effort: Option<String>,
        parent: String,
    },
    CreateReviewerTab {
        name: String,
        cwd: PathBuf,
        model: Option<String>,
        effort: Option<String>,
        parent: String,
    },
    CreatePlanCheckerTab {
        agent: String,
        name: String,
        cwd: PathBuf,
        model: String,
        parent: String,
    },
    CreatePlannerTab {
        name: String,
        cwd: PathBuf,
        label: String,
        model: Option<String>,
        effort: Option<String>,
    },
    Prompt {
        agent: String,
        text: String,
        files: Vec<String>,
    },
    Stop(String),
    SetModel {
        agent: String,
        model: String,
    },
    Archive(String),
    Notify {
        id: u32,
        agent: Option<String>,
        state: TicketState,
    },
    BoardChanged,
    Alert {
        agent: String,
        title: String,
        body: String,
        kind: String,
        ticket: Option<u32>,
    },
    /// How many confirms were pending.
    ConfirmsChanged(usize),
    AgentsChanged,
    NeedsYou {
        agent: String,
        on: bool,
    },
    NotifyPlanning {
        id: u32,
        agent: Option<String>,
        title: String,
        body: String,
    },
    Deny {
        agent: String,
        why: String,
    },
    AlertOwner {
        title: String,
        body: String,
    },
}

pub type PromptHook = Box<dyn Fn(&str) + Send>;
pub type NeedsYouHook = Box<dyn FnOnce(&str, bool) + Send>;

pub struct FakeHost {
    /// Planning chats' conversations, by agent (see `set_chat`).
    chats: Mutex<std::collections::HashMap<String, Vec<(bool, String)>>>,
    /// Each chat's newest item (see `set_mark`).
    marks: Mutex<std::collections::HashMap<String, String>>,
    pub project_dir: Mutex<Option<PathBuf>>,
    pub worktree_root: PathBuf,
    calls: Mutex<Vec<HostCall>>,
    next_agent: AtomicU64,
    clock: AtomicU64,
    pub zone: Mutex<TimeZone>,
    dead: Mutex<HashSet<String>>,
    gone: Mutex<HashSet<String>>,
    editors: Mutex<Vec<EditSession>>,
    texts: Mutex<std::collections::HashMap<String, String>>,
    /// The agents' tmux server died.
    pub tmux_died: std::sync::atomic::AtomicBool,
    /// When the usage limit lifts, while it is hit.
    pub limited_until: Mutex<Option<u64>>,
    /// Bytes free on every volume: plenty unless a test says otherwise.
    pub free: Mutex<Option<u64>>,
    /// When everything was stopped, while the project is held.
    pub held_since: Mutex<Option<u64>>,
    busy: Mutex<HashSet<String>>,
    /// What each agent's tab lost to a restart, not yet told.
    pub lost: Mutex<std::collections::HashMap<String, String>>,
    pub fail_prompts: AtomicBool,
    pub fail_set_model: AtomicBool,
    /// The model each ticket tab was asked to start on.
    pub ticket_models: Mutex<Vec<Option<String>>>,
    pub panic_on_create_tab: AtomicBool,
    pub fail_reviewer_tab: AtomicBool,
    /// Everything is stopped.
    pub quiet: Mutex<bool>,
    /// What `proof_preflight` answers.
    pub proof_missing: Mutex<Option<String>>,
    /// Runs Proof's scripts instead of a browser.
    pub proof_runner: Mutex<Option<std::sync::Arc<dyn crate::tickets::proof_replay::Runner>>>,
    /// Replaces the Proof agent's time limit.
    pub proof_limit: Mutex<Option<std::time::Duration>>,
    /// Runs on every prompt, before it is recorded (agent id).
    pub on_prompt: Mutex<Option<PromptHook>>,
    /// Runs on every stop (agent id), before it is recorded.
    pub on_stop: Mutex<Option<PromptHook>>,
    /// Runs once, on the next "needs you" change (agent id, on): it lands
    /// between a transition and the engine's return, where a racing owner
    /// action would.
    pub on_needs_you: Mutex<Option<NeedsYouHook>>,
    /// The linked machine's name.
    pub linked: Mutex<Option<String>>,
    /// New tickets run on the linked machine.
    pub new_on_linked: AtomicBool,
    /// What `linked_board` answers, in order.
    pub linked_says: Mutex<VecDeque<Result<String, Fail>>>,
    /// Each `linked_board` call: machine, tool, args.
    pub linked_calls: Mutex<Vec<(String, String, serde_json::Value)>>,
    /// Runs when a starting ticket asks for a linked Mac's work.
    pub on_fresh_base: Mutex<Option<PromptHook>>,
}

impl FakeHost {
    pub fn new(project_dir: Option<PathBuf>, worktree_root: PathBuf) -> FakeHost {
        FakeHost {
            chats: Mutex::new(std::collections::HashMap::new()),
            marks: Default::default(),
            project_dir: Mutex::new(project_dir),
            worktree_root,
            calls: Mutex::new(Vec::new()),
            next_agent: AtomicU64::new(1),
            clock: AtomicU64::new(1_000),
            zone: Mutex::new(TimeZone::UTC),
            dead: Mutex::new(HashSet::new()),
            gone: Default::default(),
            quiet: Default::default(),
            editors: Default::default(),
            texts: Default::default(),
            tmux_died: Default::default(),
            limited_until: Mutex::new(None),
            free: Mutex::new(Some(1_000 * hmux_core::disk::GB)),
            held_since: Mutex::new(None),
            busy: Mutex::new(HashSet::new()),
            lost: Default::default(),
            fail_prompts: AtomicBool::new(false),
            fail_set_model: AtomicBool::new(false),
            ticket_models: Mutex::default(),
            panic_on_create_tab: AtomicBool::new(false),
            fail_reviewer_tab: AtomicBool::new(false),
            proof_missing: Mutex::default(),
            proof_runner: Mutex::default(),
            proof_limit: Mutex::default(),
            on_prompt: Mutex::new(None),
            on_stop: Mutex::new(None),
            on_needs_you: Mutex::new(None),
            linked: Default::default(),
            new_on_linked: Default::default(),
            linked_says: Default::default(),
            linked_calls: Default::default(),
            on_fresh_base: Mutex::new(None),
        }
    }

    pub fn set_chat(&self, agent: &str, lines: Vec<(bool, String)>) {
        self.chats.lock().unwrap().insert(agent.to_string(), lines);
    }

    pub fn set_editors(&self, editors: Vec<EditSession>) {
        *self.editors.lock().unwrap() = editors;
    }

    pub fn set_text(&self, agent: &str, text: &str) {
        self.texts
            .lock()
            .unwrap()
            .insert(agent.to_string(), text.to_string());
    }

    pub fn kill(&self, agent: &str) {
        self.dead.lock().unwrap().insert(agent.to_string());
    }

    pub fn set_mark(&self, agent: &str, mark: &str) {
        self.marks
            .lock()
            .unwrap()
            .insert(agent.to_string(), mark.to_string());
    }

    /// The tab is closed: it cannot even be resumed.
    pub fn gone(&self, agent: &str) {
        self.gone.lock().unwrap().insert(agent.to_string());
    }

    pub fn set_now(&self, ms: u64) {
        self.clock.store(ms, Ordering::SeqCst);
    }

    /// Set the bytes free on every volume.
    pub fn set_free_gb(&self, gb: u64) {
        *self.free.lock().unwrap() = Some(gb * hmux_core::disk::GB);
    }

    pub fn calls(&self) -> Vec<HostCall> {
        self.calls.lock().unwrap().clone()
    }

    pub fn mark_dead(&self, agent: &str) {
        self.dead.lock().unwrap().insert(agent.to_string());
    }

    /// Mark the agent mid-turn (or idle again).
    pub fn set_busy(&self, agent: &str, busy: bool) {
        let mut b = self.busy.lock().unwrap();
        if busy {
            b.insert(agent.to_string());
        } else {
            b.remove(agent);
        }
    }

    fn rec(&self, c: HostCall) {
        self.calls.lock().unwrap().push(c);
    }
}

impl TicketHost for FakeHost {
    fn linked_machine(&self, _project: &str) -> Option<String> {
        self.linked.lock().unwrap().clone()
    }

    fn new_tickets_on(&self, project: &str) -> Option<String> {
        self.new_on_linked
            .load(Ordering::SeqCst)
            .then(|| self.linked_machine(project))
            .flatten()
    }

    fn is_this_machine(&self, name: &str) -> bool {
        name.eq_ignore_ascii_case("studio")
    }

    fn linked_board(
        &self,
        _project: &str,
        machine: &str,
        tool: &str,
        args: &serde_json::Value,
    ) -> Result<String, Fail> {
        self.linked_calls
            .lock()
            .unwrap()
            .push((machine.into(), tool.into(), args.clone()));
        self.linked_says
            .lock()
            .unwrap()
            .pop_front()
            .expect("no answer set for the linked machine")
    }

    fn chat_mark(&self, agent_id: &str) -> Option<String> {
        self.marks.lock().unwrap().get(agent_id).cloned()
    }

    fn fresh_base(&self, project: &str) {
        if let Some(f) = self.on_fresh_base.lock().unwrap().as_ref() {
            f(project);
        }
    }

    fn project_dir(&self, _project: &str) -> Option<PathBuf> {
        self.project_dir.lock().unwrap().clone()
    }

    fn worktree_root(&self, _project: &str) -> PathBuf {
        self.worktree_root.clone()
    }

    fn screenshots_root(&self) -> PathBuf {
        self.worktree_root.join(".screenshots")
    }

    fn mocks_root(&self) -> PathBuf {
        self.worktree_root.join(".mocks")
    }

    fn proofs_root(&self) -> PathBuf {
        self.worktree_root.join(".proofs")
    }

    fn restore_picks(&self, agent_id: &str, cfg: &BoardConfig) {
        self.rec(HostCall::RestorePicks {
            agent: agent_id.to_string(),
            mode: cfg.permission_mode.acp_id().to_string(),
            model: cfg.agent_model(),
            effort: cfg.effort.clone(),
        });
    }

    fn create_ticket_tab(
        &self,
        _project: &str,
        name: &str,
        _label: &str,
        cwd: &Path,
        cfg: &BoardConfig,
    ) -> anyhow::Result<String> {
        if self.panic_on_create_tab.load(Ordering::SeqCst) {
            panic!("fake host: create_ticket_tab panicked");
        }
        self.ticket_models.lock().unwrap().push(cfg.agent_model());
        self.rec(HostCall::CreateTab {
            name: name.to_string(),
            cwd: cwd.to_path_buf(),
        });
        Ok(format!(
            "agent-{}",
            self.next_agent.fetch_add(1, Ordering::SeqCst)
        ))
    }

    fn proof_lock(&self) -> PathBuf {
        self.worktree_root.join(".proof.lock")
    }

    fn proof_limit(&self) -> std::time::Duration {
        let set = *self.proof_limit.lock().unwrap();
        set.unwrap_or(std::time::Duration::from_secs(1800))
    }

    fn proof_preflight(&self, _cfg: &BoardConfig) -> Result<(), String> {
        let missing = self.proof_missing.lock().unwrap().clone();
        missing.map_or(Ok(()), Err)
    }

    fn proof_runner(&self) -> Result<Box<dyn crate::tickets::proof_replay::Runner>, String> {
        struct Shared(std::sync::Arc<dyn crate::tickets::proof_replay::Runner>);
        impl crate::tickets::proof_replay::Runner for Shared {
            fn run(
                &self,
                job: &crate::tickets::proof_replay::Job,
            ) -> Result<crate::tickets::proof_replay::JobResult, String> {
                self.0.run(job)
            }
        }
        match self.proof_runner.lock().unwrap().clone() {
            Some(r) => Ok(Box::new(Shared(r))),
            None => Err("no runner".into()),
        }
    }

    fn create_proof_tab(
        &self,
        _project: &str,
        name: &str,
        cwd: &Path,
        cfg: &BoardConfig,
        parent: &str,
    ) -> anyhow::Result<String> {
        self.rec(HostCall::CreateProofTab {
            name: name.to_string(),
            cwd: cwd.to_path_buf(),
            model: cfg.proof_model.clone(),
            effort: cfg.proof_effort.clone(),
            parent: parent.to_string(),
        });
        Ok(format!(
            "proof-{}",
            self.next_agent.fetch_add(1, Ordering::SeqCst)
        ))
    }

    fn create_reviewer_tab(
        &self,
        _project: &str,
        name: &str,
        cwd: &Path,
        cfg: &BoardConfig,
        parent: &str,
    ) -> anyhow::Result<String> {
        if self.fail_reviewer_tab.load(Ordering::SeqCst) {
            anyhow::bail!("no reviewer tab");
        }
        self.rec(HostCall::CreateReviewerTab {
            name: name.to_string(),
            cwd: cwd.to_path_buf(),
            model: cfg.reviewer_model.clone(),
            effort: cfg.reviewer_effort.clone(),
            parent: parent.to_string(),
        });
        Ok(format!(
            "reviewer-{}",
            self.next_agent.fetch_add(1, Ordering::SeqCst)
        ))
    }

    fn create_plan_checker_tab(
        &self,
        _project: &str,
        name: &str,
        cwd: &Path,
        model: &str,
        parent: &str,
    ) -> anyhow::Result<String> {
        if self.fail_reviewer_tab.load(Ordering::SeqCst) {
            anyhow::bail!("no checker tab");
        }
        let agent = format!("checker-{}", self.next_agent.fetch_add(1, Ordering::SeqCst));
        self.rec(HostCall::CreatePlanCheckerTab {
            agent: agent.clone(),
            name: name.to_string(),
            cwd: cwd.to_path_buf(),
            model: model.to_string(),
            parent: parent.to_string(),
        });
        Ok(agent)
    }

    fn create_planner_tab(
        &self,
        _project: &str,
        name: &str,
        cwd: &Path,
        ticket_label: &str,
        picks: StartPicks,
    ) -> anyhow::Result<String> {
        self.rec(HostCall::CreatePlannerTab {
            name: name.to_string(),
            cwd: cwd.to_path_buf(),
            label: ticket_label.to_string(),
            model: picks.model,
            effort: picks.effort,
        });
        Ok(format!(
            "planner-{}",
            self.next_agent.fetch_add(1, Ordering::SeqCst)
        ))
    }

    fn create_merger_tab(
        &self,
        _project: &str,
        _name: &str,
        cwd: &Path,
        cfg: &BoardConfig,
        _parent: &str,
    ) -> anyhow::Result<String> {
        let agent = format!("merger-{}", self.next_agent.fetch_add(1, Ordering::SeqCst));
        self.rec(HostCall::CreateMergerTab {
            agent: agent.clone(),
            cwd: cwd.to_path_buf(),
            model: cfg.merger_model.clone(),
        });
        Ok(agent)
    }

    fn sessions_that_edited(&self, _project: &str, _paths: &[String]) -> Vec<EditSession> {
        self.editors.lock().unwrap().clone()
    }

    fn chat_copy(&self, agent_id: &str) -> Option<String> {
        self.texts.lock().unwrap().get(agent_id).cloned()
    }

    fn note_agent(&self, agent_id: &str, text: &str) {
        self.rec(HostCall::Note {
            agent: agent_id.to_string(),
            text: text.to_string(),
        });
    }

    fn allow_asks(&self, asker: &str, targets: &[String]) {
        self.rec(HostCall::AllowAsks {
            asker: asker.to_string(),
            targets: targets.to_vec(),
        });
    }

    fn chat_lines(&self, agent_id: &str) -> Vec<(bool, String)> {
        self.chats
            .lock()
            .unwrap()
            .get(agent_id)
            .cloned()
            .unwrap_or_default()
    }

    fn prompt(&self, agent_id: &str, text: &str, files: &[String]) -> anyhow::Result<()> {
        if let Some(f) = self.on_prompt.lock().unwrap().as_ref() {
            f(agent_id);
        }
        if self.fail_prompts.load(Ordering::SeqCst) {
            anyhow::bail!("prompt refused");
        }
        self.rec(HostCall::Prompt {
            agent: agent_id.to_string(),
            text: text.to_string(),
            files: files.to_vec(),
        });
        Ok(())
    }

    fn may_tell(&self, _agent_id: &str) -> anyhow::Result<()> {
        Ok(())
    }

    fn tell(&self, agent_id: &str, text: &str) -> anyhow::Result<()> {
        self.prompt(agent_id, text, &[])
    }

    fn message_waits(&self, _agent_id: &str) -> bool {
        false
    }

    fn agent_busy(&self, agent_id: &str) -> bool {
        self.busy.lock().unwrap().contains(agent_id)
    }

    fn stop_agent(&self, agent_id: &str) {
        if let Some(f) = self.on_stop.lock().unwrap().as_ref() {
            f(agent_id);
        }
        self.rec(HostCall::Stop(agent_id.to_string()));
    }

    fn archive_tab(&self, agent_id: &str) {
        self.rec(HostCall::Archive(agent_id.to_string()));
    }

    fn tab_alive(&self, agent_id: &str) -> bool {
        !self.dead.lock().unwrap().contains(agent_id)
    }

    fn resume(&self, agent_id: &str) -> bool {
        self.rec(HostCall::Resume(agent_id.to_string()));
        !self.gone.lock().unwrap().contains(agent_id) && self.dead.lock().unwrap().remove(agent_id)
    }

    fn quiet(&self) -> bool {
        *self.quiet.lock().unwrap()
    }

    fn deny_permission(&self, agent_id: &str, why: &str) -> bool {
        self.rec(HostCall::Deny {
            agent: agent_id.to_string(),
            why: why.to_string(),
        });
        true
    }

    fn notify_planning(
        &self,
        _project: &str,
        ticket: &Ticket,
        agent_id: Option<&str>,
        title: String,
        body: String,
    ) {
        self.rec(HostCall::NotifyPlanning {
            id: ticket.id,
            agent: agent_id.map(String::from),
            title,
            body,
        });
    }

    fn has_lost(&self, agent_id: &str) -> bool {
        self.lost.lock().unwrap().contains_key(agent_id)
    }

    fn take_lost(&self, agent_id: &str) -> Option<String> {
        self.lost.lock().unwrap().remove(agent_id)
    }

    fn holds_project(&self, _project: &str) -> Option<u64> {
        *self.held_since.lock().unwrap()
    }

    fn release_project(&self, _project: &str) {
        *self.held_since.lock().unwrap() = None;
    }

    fn limited_until(&self) -> Option<u64> {
        *self.limited_until.lock().unwrap()
    }

    fn free_bytes(&self, _path: &Path) -> Option<u64> {
        *self.free.lock().unwrap()
    }

    fn disk_limits(&self) -> hmux_core::disk::Limits {
        hmux_core::disk::Limits::default()
    }

    fn alert_owner(&self, title: String, body: String) {
        self.rec(HostCall::AlertOwner { title, body });
    }

    fn recovering(&self) -> bool {
        self.tmux_died.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn notify(&self, _project: &str, ticket: &Ticket, agent_id: Option<&str>, state: TicketState) {
        self.rec(HostCall::Notify {
            id: ticket.id,
            agent: agent_id.map(String::from),
            state,
        });
    }

    fn alert(
        &self,
        agent_id: &str,
        title: String,
        body: String,
        kind: &str,
        ticket: Option<crate::notify::TicketRef>,
    ) {
        self.rec(HostCall::Alert {
            agent: agent_id.to_string(),
            title,
            body,
            kind: kind.to_string(),
            ticket: ticket.map(|t| t.ticket_id),
        });
    }

    fn confirms_changed(&self, pending: &[ConfirmRequest]) {
        self.rec(HostCall::ConfirmsChanged(pending.len()));
    }

    fn board_changed(&self, _project: &str) {
        self.rec(HostCall::BoardChanged);
    }

    fn agents_changed(&self) {
        self.rec(HostCall::AgentsChanged);
    }

    fn set_model(&self, agent_id: &str, model: &str) -> anyhow::Result<()> {
        if self.fail_set_model.load(Ordering::SeqCst) {
            anyhow::bail!("model not available");
        }
        self.rec(HostCall::SetModel {
            agent: agent_id.to_string(),
            model: model.to_string(),
        });
        Ok(())
    }

    fn set_needs_you(&self, agent_id: &str, on: bool) {
        let hook = self.on_needs_you.lock().unwrap().take();
        if let Some(f) = hook {
            f(agent_id, on);
        }
        self.rec(HostCall::NeedsYou {
            agent: agent_id.to_string(),
            on,
        });
    }

    fn now_ms(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::SeqCst)
    }

    fn time_zone(&self) -> TimeZone {
        self.zone.lock().unwrap().clone()
    }
}
