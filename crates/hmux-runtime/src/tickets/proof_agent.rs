//! The Proof agent's runtime side: a turn for this machine, the read-only tab,
//! its three `proof_*` tools, its limit and restart reconcile. The agent only
//! writes scripts: hmux replays them (`proof_replay`), and only that run is fed
//! to the machine (`ProofPass`, `ProofHeld`, `ProofSendBack`, `ProofFailed`).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{anyhow, Result};
use hmux_core::full_run::{self, Slot};
use serde_json::{json, Value};

use super::checks;
use super::db::NewProof;
use super::effects::{template, vars};
use super::engine::{lock, snapshot, AgentEvent, TicketEngine};
use super::machine::{Input, SUB_MERGING, SUB_PROVING};
use super::proof::{CriterionResult, ProofOutcome, ProofReport};
use super::proof_diff;
use super::proof_env::{self, AppEnv};
use super::proof_replay::{self, Job, ProofScript, ReplayCtx, ScriptKind, Submission, MAX_BREAKS};
use super::review::STARTING;
use super::{git, plan, prompt, screenshots, Run, Ticket, TicketState};
use crate::acp_runtime::worktree;
use crate::eventlog;

/// The agent's own time, not counting builds, replays and waits for a turn.
pub const PROOF_LIMIT: Duration = Duration::from_secs(30 * 60);
/// Scripts that passed for the agent and fail in hmux's replay go back to it
/// this many times; after that the replay's answer counts.
const MAX_MISMATCHES: u32 = 2;
const PICTURES_KEPT: Duration = Duration::from_secs(30 * 24 * 3600);

/// What the Proof tab reads, on top of its run folder.
const READ_TOOLS: [&str; 12] = [
    "Read",
    "Grep",
    "Glob",
    "Bash(git diff:*)",
    "Bash(git log:*)",
    "Bash(git show:*)",
    "Bash(git status:*)",
    "Bash(git blame:*)",
    "Bash(git ls-files:*)",
    "Bash(ls:*)",
    "Bash(wc:*)",
    "Bash(tail:*)",
];

/// The lock one proof at a time holds, across every hmux on this machine.
pub fn default_lock() -> PathBuf {
    // SAFETY: getuid cannot fail.
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("/tmp/hmux-proof-{uid}.lock"))
}

/// Time that does not count against the agent.
#[derive(Default)]
struct Clock {
    excluded: Duration,
    since: Option<Instant>,
    depth: u32,
}

/// How the replay before a merge went.
pub(super) enum ReplayAfter {
    Passed,
    /// Notes for the ticket's agent.
    Failed(String),
    CouldNotRun(String),
    /// The owner took the ticket back meanwhile.
    Stopped,
}

/// One live Proof agent.
pub(super) struct Session {
    agent: String,
    project: String,
    id: u32,
    run: Run,
    cfg: super::config::BoardConfig,
    repo: PathBuf,
    subdir: PathBuf,
    sha: String,
    base_sha: String,
    /// `git status` when the agent started: it must not change anything.
    status: String,
    ui_files: Vec<String>,
    run_dir: PathBuf,
    started_ms: u64,
    cancelled: AtomicBool,
    clock: Mutex<Clock>,
    /// The tools run one at a time.
    work: Mutex<Work>,
    /// This machine's turn to prove, held until the session ends.
    turn: Mutex<Option<Slot>>,
    /// How many scripts passed so far, readable while a tool runs.
    shown: AtomicU32,
}

#[derive(Default)]
struct Work {
    env: Option<AppEnv>,
    /// Bodies of the scripts that passed in `proof_try`.
    passed: HashSet<String>,
    mismatches: u32,
    start_failures: u32,
    tries: u32,
    done: bool,
}

struct Excluding<'a>(&'a Mutex<Clock>);

impl Drop for Excluding<'_> {
    fn drop(&mut self) {
        let mut c = lock(self.0);
        c.depth -= 1;
        if c.depth == 0 {
            if let Some(since) = c.since.take() {
                c.excluded += since.elapsed();
            }
        }
    }
}

impl Session {
    fn exclude(&self) -> Excluding<'_> {
        let mut c = lock(&self.clock);
        c.depth += 1;
        c.since.get_or_insert_with(Instant::now);
        drop(c);
        Excluding(&self.clock)
    }

    /// A turn in the full-run queue, or `None` once the session is over.
    fn full_run(&self, what: &str) -> Option<Slot> {
        let _x = self.exclude();
        checks::slot(&format!("{what} T-{}", self.id), || {
            !self.cancelled.load(Ordering::SeqCst)
        })
    }
}

fn is_proving(t: &Ticket) -> bool {
    t.state == TicketState::Review && t.sub_status.as_deref() == Some(SUB_PROVING)
}

fn status_of(dir: &Path) -> String {
    let out = std::process::Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=no"])
        .current_dir(dir)
        .output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// The folders in `dir`.
fn folders(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect()
}

/// End what a killed run left: its app, its copies of the repository and its
/// builds. The app goes first, as its stop command may read the build.
fn clear_run(run: &Path) {
    let envs = folders(run).into_iter().map(|d| d.join("env"));
    for dir in envs.chain([run.join("env")]) {
        if dir.join("env.json").is_file() {
            proof_env::stop_left_over(&dir);
        }
    }
    if run.join("broken").exists() {
        git::drop_found(&run.join("broken"));
    }
    for name in ["build", "agent"] {
        let _ = fs::remove_dir_all(run.join(name));
    }
}

/// Delete pictures older than 30 days under `root`; reports stay.
pub fn sweep_pictures(root: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => sweep_pictures(&path, now),
            Ok(t) if t.is_file() && path.extension().is_some_and(|x| x == "png") => {
                let age = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|m| now.duration_since(m).ok());
                if age.is_some_and(|a| a > PICTURES_KEPT) {
                    let _ = fs::remove_file(&path);
                }
            }
            _ => {}
        }
    }
}

/// What the ticket's agent is told when its ticket comes back.
fn send_back_notes(report: &ProofReport, sub: &Submission) -> String {
    let mut out = String::from("Proof ran your work and it is not done.\n");
    for c in report
        .criteria
        .iter()
        .filter(|c| c.result == CriterionResult::Failed)
    {
        out.push_str(&format!("\nCriterion: {}\n", c.text));
        if let Some(x) = &c.expected {
            out.push_str(&format!("Expected: {x}\n"));
        }
        out.push_str(&format!("Saw: {}\n", c.saw));
        let script = c
            .script
            .as_ref()
            .and_then(|id| sub.scripts.iter().find(|s| &s.id == id));
        if let Some(s) = script {
            out.push_str(&format!("Script:\n{}\n", s.body.trim()));
        }
    }
    let new: Vec<_> = report.findings.iter().filter(|f| !f.old).collect();
    if !new.is_empty() {
        out.push_str("\nRules every ticket must pass:\n");
        for f in new {
            out.push_str(&format!("- {:?}: {}\n", f.rule, f.what));
        }
    }
    for n in &report.notes {
        out.push_str(&format!("\n{n}\n"));
    }
    out
}

/// Why `proof_submit` can't be accepted yet.
fn missing(sub: &Submission, ui_files: &[String]) -> Vec<String> {
    let said = |s: &Option<String>| s.as_deref().is_some_and(|s| !s.trim().is_empty());
    let mut out = Vec::new();
    for f in ui_files {
        let shown = sub
            .screens
            .iter()
            .any(|s| &s.file == f && (said(&s.screen) || said(&s.reason)));
        if !shown {
            out.push(format!("`screens` says nothing about {f}: give the screen it shows on, or a reason it shows nowhere"));
        }
    }
    for c in &sub.criteria {
        match &c.script {
            Some(id) if !sub.scripts.iter().any(|s| &s.id == id) => out.push(format!(
                "criterion “{}” names script `{id}`, which is not in `scripts`",
                c.text
            )),
            None if c.result == CriterionResult::Proved => out.push(format!(
                "criterion “{}” has no script: only `needs_mac`, `needs_you` and `failed` can go without one",
                c.text
            )),
            _ => {}
        }
    }
    if sub.criteria.is_empty() && sub.nothing_to_run.is_none() {
        out.push("`criteria` is empty".into());
    }
    if sub.breaks.len() > MAX_BREAKS {
        out.push(format!("at most {MAX_BREAKS} `breaks`"));
    }
    out
}

impl TicketEngine {
    /// Claim each ticket waiting in `proving` and let it wait for this
    /// machine's turn.
    pub(super) fn schedule_proofs(&self, project: &str) {
        if self.host().quiet() || self.held_by_limit() || self.disk_low(project) {
            return;
        }
        let claimed = {
            let _g = lock(&self.inner.rsched);
            let held = self.host().holds_project(project).is_some();
            self.with_db(|db| {
                let mut claimed = Vec::new();
                for r in db.proving_runs(project)? {
                    if r.proof_agent_id.is_some() || (held && self.host().holds_agent(&r.agent_id))
                    {
                        continue;
                    }
                    db.set_proof_agent(project, r.ticket_id, Some(STARTING))?;
                    claimed.push(r.ticket_id);
                }
                Ok::<_, anyhow::Error>(claimed)
            })
        };
        match claimed {
            Ok(ids) => {
                for id in ids {
                    self.wait_for_proof_turn(project.to_string(), id);
                }
            }
            Err(e) => eventlog::log(format!("schedule proofs {project} failed: {e:#}")),
        }
    }

    /// Whether `id` still waits for its Proof tab.
    fn proof_wanted(&self, project: &str, id: u32) -> bool {
        self.with_db(|db| {
            let claimed = db
                .active_run(project, id)?
                .is_some_and(|r| r.proof_agent_id.as_deref() == Some(STARTING));
            Ok::<_, anyhow::Error>(
                claimed && db.ticket(project, id)?.is_some_and(|t| is_proving(&t)),
            )
        })
        .unwrap_or(false)
    }

    /// Wait off the worker count: another proof may hold the turn for long.
    fn wait_for_proof_turn(&self, project: String, id: u32) {
        let eng = self.clone();
        let wait = move || {
            let path = eng.host().proof_lock();
            // One proof at a time, however many full runs the machine allows.
            let turn = full_run::wait(
                &path,
                || 1,
                &format!("proof T-{id}"),
                None,
                || eng.proof_wanted(&project, id),
            );
            let turn = match turn {
                Ok(Some(t)) => t,
                Ok(None) => return,
                Err(e) => return eng.proof_failed(&project, id, &format!("no turn to prove: {e}")),
            };
            let p = project.clone();
            let spawned = eng.spawn_worker(&project, id, move |eng| {
                if let Err(e) = eng.start_proof(&p, id, turn) {
                    eng.proof_failed(&p, id, &format!("{e:#}"));
                }
                Ok(())
            });
            if let Err(e) = spawned {
                eventlog::log(format!("proof start failed: {e:#}"));
            }
        };
        if let Err(e) = thread::Builder::new().name("proof-turn".into()).spawn(wait) {
            eventlog::log(format!("proof wait failed: {e}"));
        }
    }

    /// Worker: preflight, the Proof tab and its prompt. No app runs yet.
    fn start_proof(&self, project: &str, id: u32, turn: Slot) -> Result<()> {
        if !self.proof_wanted(project, id) {
            return Ok(());
        }
        let (ticket, run, events) = self.with_db(|db| {
            let t = db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            let r = db
                .active_run(project, id)?
                .ok_or_else(|| anyhow!("T-{id} has no run"))?;
            Ok::<_, anyhow::Error>((t, r, db.events(project, id)?))
        })?;
        let cfg = snapshot(&run).ok_or_else(|| anyhow!("run config snapshot unreadable"))?;
        if let Err(why) = self.host().proof_preflight(&cfg) {
            self.proof_failed(project, id, &why);
            return Ok(());
        }
        let dir = self
            .host()
            .project_dir(project)
            .ok_or_else(|| anyhow!("needs a git repo"))?;
        let repo = worktree::repo_root(&dir).ok_or_else(|| anyhow!("needs a git repo"))?;
        let subdir = worktree::subdir_of(&repo, &dir);
        let wt = run.worktree_path.clone();
        let cwd = wt.join(&subdir);
        let sha = git::rev(&wt, "HEAD")?;
        let base_branch = cfg
            .base_branch
            .clone()
            .or_else(|| git::current_branch(&repo))
            .ok_or_else(|| anyhow!("no base branch"))?;
        let base_sha = git::merge_base(&repo, &base_branch, &sha)
            .ok_or_else(|| anyhow!("{sha} shares no history with {base_branch}"))?;
        let changes = git::changes(&repo, &base_sha, &sha)?;
        let paths: Vec<String> = changes.iter().map(|c| c.path.clone()).collect();
        let ui_files = proof_diff::ui_files(&repo, &sha, &paths);
        let weakened = proof_diff::weakened(&changes);

        let started_ms = self.host().now_ms();
        let run_dir = self
            .host()
            .proofs_root()
            .join(screenshots::safe_component(project))
            .join(format!("T-{id}"))
            .join(started_ms.to_string());
        fs::create_dir_all(&run_dir)?;

        let name = format!("{} proof", ticket.label());
        let agent = self
            .host()
            .create_proof_tab(project, &name, &cwd, &cfg, &run.agent_id)?;

        let summary = events
            .iter()
            .rev()
            .find(|e| e.kind == "submit")
            .and_then(|e| e.payload["summary"].as_str().map(String::from))
            .unwrap_or_default();
        let mock = plan::mock_path(&self.host().mocks_root(), project, id);
        let mut v = vars(&ticket, Some(&run), &cfg, &summary, "");
        v.base_branch = base_branch;
        let list = |items: &[String]| match items {
            [] => "none".to_string(),
            _ => items
                .iter()
                .map(|i| format!("- {i}"))
                .collect::<Vec<_>>()
                .join("\n"),
        };
        let sizes: Vec<String> = cfg.proof_sizes.iter().map(u32::to_string).collect();
        v.extra = vec![
            (
                "design_guide".into(),
                proof_replay::design_guide(&cfg, &cwd).unwrap_or_else(|| "there is none".into()),
            ),
            (
                "mock".into(),
                match mock.is_file() {
                    true => mock.display().to_string(),
                    false => "there is none".into(),
                },
            ),
            ("ui_files".into(), list(&ui_files)),
            ("weakened".into(), list(&weakened)),
            ("sizes".into(), sizes.join(", ")),
        ];
        let text = prompt::render_scoped(template(&cfg, "proof_prompt")?, &v);

        let session = Arc::new(Session {
            agent: agent.clone(),
            project: project.to_string(),
            id,
            status: status_of(&wt),
            run,
            cfg,
            repo,
            subdir,
            sha,
            base_sha,
            ui_files,
            run_dir,
            started_ms,
            cancelled: AtomicBool::new(false),
            clock: Mutex::default(),
            work: Mutex::default(),
            turn: Mutex::new(Some(turn)),
            shown: AtomicU32::new(0),
        });
        // Before the first prompt: `session/new` asks which tools the tab has.
        lock(&self.inner.proofs).insert((project.to_string(), id), session.clone());
        let kept = self.with_db(|db| {
            let still = db.ticket(project, id)?.is_some_and(|t| is_proving(&t));
            if still {
                db.set_proof_agent(project, id, Some(&agent))?;
            }
            Ok::<_, anyhow::Error>(still)
        })?;
        if !kept {
            lock(&self.inner.proofs).remove(&(project.to_string(), id));
            self.host().archive_tab(&agent);
            return Ok(());
        }
        self.watch_proof_limit(session);
        self.host()
            .prompt(&agent, &text, &[])
            .map_err(|e| anyhow!("cannot prompt the Proof agent: {e:#}"))
    }

    fn watch_proof_limit(&self, s: Arc<Session>) {
        let eng = self.clone();
        let limit = self.host().proof_limit();
        let step = (limit / 10).min(Duration::from_millis(500));
        let began = Instant::now();
        let watch = move || loop {
            thread::sleep(step);
            if s.cancelled.load(Ordering::SeqCst) {
                return;
            }
            let c = lock(&s.clock);
            if c.depth == 0 && began.elapsed().saturating_sub(c.excluded) > limit {
                drop(c);
                let mins = limit.as_secs() / 60;
                return eng.proof_failed(
                    &s.project,
                    s.id,
                    &format!("the Proof agent took more than {mins} minutes"),
                );
            }
        };
        if let Err(e) = thread::Builder::new()
            .name("proof-limit".into())
            .spawn(watch)
        {
            eventlog::log(format!("proof limit watch failed: {e}"));
        }
    }

    pub(super) fn is_proof_tab(&self, agent_id: &str) -> bool {
        matches!(
            self.with_db(|db| db.run_by_proof_agent(agent_id)),
            Ok(Some(_))
        )
    }

    fn proof_session(&self, agent_id: &str) -> Option<Arc<Session>> {
        lock(&self.inner.proofs)
            .values()
            .find(|s| s.agent == agent_id)
            .cloned()
    }

    /// The tool patterns the Proof tab may use without a card.
    pub(super) fn proof_tools_allowed(&self, agent_id: &str) -> Vec<String> {
        let mut tools: Vec<String> = READ_TOOLS.iter().map(|s| s.to_string()).collect();
        if let Some(s) = self.proof_session(agent_id) {
            tools.push(format!("Read(/{}/**)", s.run_dir.display()));
        }
        tools
    }

    /// Run one `proof_*` tool for Proof tab `agent_id`.
    pub(super) fn proof_tool(
        &self,
        agent_id: &str,
        tool: &str,
        args: &Value,
    ) -> Result<String, String> {
        let gone = || "This tab is not proving a ticket any more; nothing was used.".to_string();
        let s = self.proof_session(agent_id).ok_or_else(gone)?;
        let mut work = lock(&s.work);
        let live = self
            .with_db(|db| db.ticket(&s.project, s.id))
            .ok()
            .flatten()
            .is_some_and(|t| is_proving(&t));
        if !live || work.done || s.cancelled.load(Ordering::SeqCst) {
            return Err(gone());
        }
        match tool {
            "proof_start" => self.proof_start(&s, &mut work),
            "proof_try" => self.proof_try(&s, &mut work, args),
            "proof_submit" => self.proof_submit(&s, &mut work, args),
            _ => Err(format!("unknown tool {tool}")),
        }
    }

    fn stop_env(&self, s: &Session, work: &mut Work) -> Result<(), String> {
        match work.env.take() {
            Some(env) => proof_env::stop(env, &s.cfg.proof_stop_command),
            None => Ok(()),
        }
    }

    /// Build the ticket's version and start it.
    fn start_app(&self, s: &Session) -> Result<AppEnv, String> {
        let cwd = s.run.worktree_path.join(&s.subdir);
        let home = s.run_dir.join("agent");
        let turn = s
            .full_run("proof start")
            .ok_or_else(|| "the run was stopped".to_string())?;
        let _x = s.exclude();
        let build = s.cfg.proof_build_command.trim();
        let out = if build.is_empty() {
            cwd.clone()
        } else {
            let out = home.join("build");
            let _ = fs::remove_dir_all(&out);
            let timeout = Duration::from_secs(s.cfg.check_timeout_secs);
            let done = proof_env::build(&turn, build, &cwd, &out, timeout);
            if done.exit_code != Some(0) || done.timed_out {
                return Err(format!("The build failed:\n{}", done.output_tail));
            }
            out
        };
        let dir = home.join("env");
        let once = || {
            let _ = fs::remove_dir_all(&dir);
            proof_env::start(
                s.cfg.proof_start_command.trim(),
                &out,
                &dir,
                &s.cfg.proof_stop_command,
            )
        };
        once()
            .or_else(|_| once())
            .map_err(|e| format!("The app doesn't start:\n{e}"))
    }

    fn proof_start(&self, s: &Session, work: &mut Work) -> Result<String, String> {
        if s.cfg.proof_start_command.trim().is_empty() {
            return Ok("There is no start command, so no app to open: write command scripts, and mark what needs the app `needs_you`.".into());
        }
        self.stop_env(s, work)?;
        match self.start_app(s) {
            Ok(env) => {
                let url = env.url.clone();
                work.env = Some(env);
                Ok(format!("The app is running at {url}"))
            }
            Err(log) => {
                work.start_failures += 1;
                if work.start_failures < 2 {
                    return Err(format!(
                        "{log}\nIf this is a fault in how you called it, call proof_start again. A second failure sends the ticket back."
                    ));
                }
                work.done = true;
                let notes = format!("Proof could not run your work.\n\n{log}");
                self.proof_input(s, Input::ProofSendBack { notes });
                Ok("The ticket went back to its agent with the log. Stop now.".into())
            }
        }
    }

    fn proof_try(&self, s: &Session, work: &mut Work, args: &Value) -> Result<String, String> {
        let kind: ScriptKind = serde_json::from_value(args["kind"].clone())
            .map_err(|_| "proof_try needs `kind`: browser or command".to_string())?;
        let body = args["body"].as_str().unwrap_or("").to_string();
        if body.trim().is_empty() {
            return Err("proof_try needs a `body`".into());
        }
        if kind == ScriptKind::Browser && work.env.is_none() {
            return Err("No app is running: call proof_start first.".into());
        }
        work.tries += 1;
        let name = format!("try-{}", work.tries);
        let env = work.env.as_ref();
        let job = Job {
            url: env.map(|e| e.url.clone()),
            init_script: env.and_then(|e| e.init_script.clone()),
            out: s.run_dir.join(&name),
            cwd: s.run.worktree_path.join(&s.subdir),
            sizes: s.cfg.proof_sizes.clone(),
            measure: true,
            scripts: vec![ProofScript {
                id: name,
                kind,
                body: body.clone(),
            }],
        };
        let runner = self.host().proof_runner()?;
        let turn = s
            .full_run("proof try")
            .ok_or_else(|| "the run was stopped".to_string())?;
        let result = runner.run(&job)?;
        drop(turn);
        let r = result
            .scripts
            .first()
            .ok_or_else(|| "the script did not run".to_string())?;
        if r.ok && work.passed.insert(body) {
            s.shown.store(work.passed.len() as u32, Ordering::SeqCst);
            self.host().board_changed(&s.project);
        }
        let pictures: Vec<String> = r
            .shots
            .iter()
            .map(|f| job.out.join(f).display().to_string())
            .collect();
        Ok(json!({
            "ok": r.ok,
            "error": r.error,
            "output": r.output,
            "consoleErrors": r.console_errors,
            "failedRequests": r.failed_requests,
            "pictures": pictures,
        })
        .to_string())
    }

    fn proof_submit(&self, s: &Session, work: &mut Work, args: &Value) -> Result<String, String> {
        let sub: Submission = serde_json::from_value(args.clone())
            .map_err(|e| format!("proof_submit is not in the right shape: {e}"))?;
        let lacks = missing(&sub, &s.ui_files);
        if !lacks.is_empty() {
            return Err(format!("Not accepted yet:\n- {}", lacks.join("\n- ")));
        }
        let wt = &s.run.worktree_path;
        if git::rev(wt, "HEAD").ok().as_deref() != Some(&s.sha) || status_of(wt) != s.status {
            return Err("The ticket's worktree changed since you started. You never edit or commit: put it back, then submit.".into());
        }
        if let Err(left) = self.stop_env(s, work) {
            work.done = true;
            self.proof_failed(
                &s.project,
                s.id,
                &format!("the app could not be stopped: {left}"),
            );
            return Err("Proof couldn't stop the app. Stop now.".into());
        }

        let runner = self.host().proof_runner()?;
        let turn = |what: &str| s.full_run(what);
        let project_dir = s
            .run_dir
            .ancestors()
            .nth(2)
            .ok_or_else(|| "no proofs folder".to_string())?;
        let ctx = ReplayCtx {
            repo: &s.repo,
            worktree: wt,
            subdir: &s.subdir,
            sha: &s.sha,
            base_sha: &s.base_sha,
            cfg: &s.cfg,
            project_dir,
            run_dir: &s.run_dir,
            check_tests: true,
            turn: &turn,
            runner: runner.as_ref(),
        };
        let replayed = {
            let _x = s.exclude();
            proof_replay::replay(&ctx, &sub)
        };
        let _ = fs::remove_dir_all(s.run_dir.join("agent"));
        if s.cancelled.load(Ordering::SeqCst) {
            return Err("This ticket is no longer being proved; nothing was used.".into());
        }
        let report = match replayed {
            Ok(r) => r,
            Err(e) => {
                work.done = true;
                self.proof_failed(&s.project, s.id, &e.0);
                return Ok("hmux couldn't run the replay. Stop now.".into());
            }
        };

        let tried = |id: &Option<String>| {
            sub.scripts
                .iter()
                .find(|x| Some(&x.id) == id.as_ref())
                .is_some_and(|x| work.passed.contains(&x.body))
        };
        let mut differs: Vec<String> = report
            .criteria
            .iter()
            .filter(|c| c.result == CriterionResult::Failed && tried(&c.script))
            .filter(|c| {
                sub.criteria
                    .iter()
                    .any(|m| m.text == c.text && m.result != CriterionResult::Failed)
            })
            .map(|c| format!("“{}”: {}", c.text, c.saw))
            .collect();
        // Scripts no criterion names fail as findings, not as criteria.
        for x in sub.scripts.iter().filter(|x| work.passed.contains(&x.body)) {
            let start = proof_replay::script_failed(&x.id);
            differs.extend(
                report
                    .findings
                    .iter()
                    .filter(|f| f.what.starts_with(&start))
                    .map(|f| f.what.clone()),
            );
        }
        if !differs.is_empty() && work.mismatches < MAX_MISMATCHES {
            work.mismatches += 1;
            return Ok(format!(
                "Not stored. These scripts passed for you and did not pass in hmux's own run:\n- {}\nFix the script, or mark the criterion `failed`, and call proof_submit again (call proof_start first to try it).",
                differs.join("\n- ")
            ));
        }

        work.done = true;
        let run_id = s.run.id;
        let stored = self.with_db(|db| {
            let title = db
                .ticket(&s.project, s.id)?
                .map(|t| t.title)
                .unwrap_or_default();
            db.add_proof(&NewProof {
                project_id: s.project.clone(),
                ticket_id: s.id,
                run_id,
                title,
                sha: s.sha.clone(),
                base_sha: s.base_sha.clone(),
                dir: s.run_dir.clone(),
                report: report.clone(),
                submission: sub.clone(),
                started_ms: s.started_ms,
                ended_ms: self.host().now_ms(),
            })?;
            let passed = !matches!(report.outcome, ProofOutcome::Failed | ProofOutcome::Held);
            if passed {
                db.set_proved_sha(run_id, Some(&s.sha))?;
            }
            Ok::<_, anyhow::Error>(())
        });
        if let Err(e) = stored {
            self.proof_failed(&s.project, s.id, &format!("cannot store the proof: {e:#}"));
            return Err("Proof couldn't store its result. Stop now.".into());
        }
        let input = match report.outcome {
            ProofOutcome::Failed => Input::ProofSendBack {
                notes: send_back_notes(&report, &sub),
            },
            ProofOutcome::Held => Input::ProofHeld {
                why: report
                    .reason
                    .clone()
                    .unwrap_or_else(|| "Nothing could be proved.".into()),
            },
            outcome => Input::ProofPass {
                outcome,
                reason: report.reason.clone(),
                sha: s.sha.clone(),
            },
        };
        self.proof_input(s, input);
        Ok(format!("Recorded: {}. Stop now.", report.outcome.as_str()))
    }

    fn proof_input(&self, s: &Session, input: Input) {
        if let Err(e) = self.input(&s.project, s.id, input) {
            eventlog::log(format!(
                "proof result on {}/T-{} failed: {e:#}",
                s.project, s.id
            ));
        }
    }

    /// As a restart would: every live session is gone, its tab and run left.
    #[cfg(test)]
    pub(super) fn forget_proofs(&self) {
        for (_, s) in lock(&self.inner.proofs).drain() {
            s.cancelled.store(true, Ordering::SeqCst);
            lock(&s.turn).take();
        }
    }

    /// Scripts the live Proof agent has seen pass.
    pub(super) fn proof_shown(&self, project: &str, id: u32) -> Option<u32> {
        lock(&self.inner.proofs)
            .get(&(project.to_string(), id))
            .map(|s| s.shown.load(Ordering::SeqCst))
    }

    /// Add `note` to the ticket's last report.
    pub(super) fn note_on_proof(&self, project: &str, id: u32, note: &str) {
        let done = self.with_db(|db| {
            let Some(mut last) = db.last_proof(project, id)? else {
                return Ok(());
            };
            last.report.notes.push(note.to_string());
            db.set_report(last.id, &last.report)
        });
        if let Err(e) = done {
            eventlog::log(format!("proof note on {project}/T-{id} failed: {e:#}"));
        }
    }

    /// Run the last proof's scripts again on `tip`, the proved commit caught
    /// up with its base. No agent and no breaks.
    pub(super) fn replay_saved(
        &self,
        ticket: &Ticket,
        run: &Run,
        cfg: &super::config::BoardConfig,
        tip: &str,
    ) -> Result<ReplayAfter> {
        let (project, id) = (ticket.project_id.as_str(), ticket.id);
        let last = self
            .with_db(|db| db.last_proof(project, id))?
            .ok_or_else(|| anyhow!("T-{id} has no proof to replay"))?;
        if last.report.outcome == ProofOutcome::NothingToRun {
            return Ok(ReplayAfter::Passed);
        }
        let merging = || {
            self.with_db(|db| db.ticket(project, id))
                .ok()
                .flatten()
                .is_some_and(|t| t.sub_status.as_deref() == Some(SUB_MERGING))
        };
        let path = self.host().proof_lock();
        let what = format!("proof replay T-{id}");
        // A replay is a proof: one at a time (see `wait_for_proof_turn`).
        let Some(_turn) = full_run::wait(&path, || 1, &what, None, merging)? else {
            return Ok(ReplayAfter::Stopped);
        };
        if let Err(why) = self.host().proof_preflight(cfg) {
            return Ok(ReplayAfter::CouldNotRun(why));
        }
        let repo = self
            .repo_of(project)
            .ok_or_else(|| anyhow!("needs a git repo"))?;
        let dir = self
            .host()
            .project_dir(project)
            .ok_or_else(|| anyhow!("needs a git repo"))?;
        let subdir = worktree::subdir_of(&repo, &dir);
        let base = cfg
            .base_branch
            .clone()
            .ok_or_else(|| anyhow!("no base branch"))?;
        let base_sha = git::merge_base(&repo, &base, tip)
            .ok_or_else(|| anyhow!("{tip} shares no history with {base}"))?;
        let started_ms = self.host().now_ms();
        let project_dir = self
            .host()
            .proofs_root()
            .join(screenshots::safe_component(project));
        let run_dir = project_dir
            .join(format!("T-{id}"))
            .join(started_ms.to_string());
        let mut sub = last.submission.clone();
        sub.breaks.clear();
        let runner = match self.host().proof_runner() {
            Ok(r) => r,
            Err(e) => return Ok(ReplayAfter::CouldNotRun(e)),
        };
        let turn = |what: &str| checks::slot(&format!("{what} T-{id}"), merging);
        let ctx = ReplayCtx {
            repo: &repo,
            worktree: &run.worktree_path,
            subdir: &subdir,
            sha: tip,
            base_sha: &base_sha,
            cfg,
            project_dir: &project_dir,
            run_dir: &run_dir,
            check_tests: false,
            turn: &turn,
            runner: runner.as_ref(),
        };
        let mut report = match proof_replay::replay(&ctx, &sub) {
            Ok(r) => r,
            Err(_) if !merging() => return Ok(ReplayAfter::Stopped),
            Err(e) => return Ok(ReplayAfter::CouldNotRun(e.0)),
        };
        // The owner's "Looks right" holds: it is the same work.
        for c in &mut report.criteria {
            c.looked_ms = last
                .report
                .criteria
                .iter()
                .find(|old| old.text == c.text)
                .and_then(|old| old.looked_ms);
        }
        self.with_db(|db| {
            db.add_proof(&NewProof {
                project_id: project.to_string(),
                ticket_id: id,
                run_id: run.id,
                title: ticket.title.clone(),
                sha: tip.to_string(),
                base_sha: base_sha.clone(),
                dir: run_dir.clone(),
                report: report.clone(),
                submission: last.submission.clone(),
                started_ms,
                ended_ms: self.host().now_ms(),
            })
        })?;
        Ok(match report.outcome {
            ProofOutcome::Failed => ReplayAfter::Failed(send_back_notes(&report, &sub)),
            ProofOutcome::Held => ReplayAfter::CouldNotRun(
                report
                    .reason
                    .unwrap_or_else(|| "nothing could be proved".into()),
            ),
            _ => ReplayAfter::Passed,
        })
    }

    /// Clear every run folder of what a kill left, whatever became of its
    /// ticket. Only for start-up: the data folder's lock keeps other hmuxes
    /// out of it, and a live session's run is left alone.
    pub(super) fn sweep_left_over_runs(&self) {
        let live: Vec<PathBuf> = lock(&self.inner.proofs)
            .values()
            .map(|s| s.run_dir.clone())
            .collect();
        for project in folders(&self.host().proofs_root()) {
            for dir in folders(&project) {
                let name = dir.file_name().unwrap_or_default().to_string_lossy();
                if name.starts_with("base-") {
                    if dir.join("src").exists() {
                        git::drop_found(&dir.join("src"));
                    }
                    continue;
                }
                for run in folders(&dir) {
                    if !live.contains(&run) {
                        clear_run(&run);
                    }
                }
            }
        }
    }

    /// Release the ticket's Proof agent: its app, its tab and the turn.
    pub(super) fn stop_proof(&self, project: &str, id: u32) {
        let session = lock(&self.inner.proofs).remove(&(project.to_string(), id));
        if let Some(s) = &session {
            s.cancelled.store(true, Ordering::SeqCst);
        }
        let agent = self.with_db(|db| {
            let a = db.active_run(project, id)?.and_then(|r| r.proof_agent_id);
            if a.is_some() {
                db.set_proof_agent(project, id, None)?;
            }
            Ok::<_, anyhow::Error>(a)
        });
        let agent = match agent {
            Ok(a) => a
                .filter(|a| a != STARTING)
                .or_else(|| session.as_ref().map(|s| s.agent.clone())),
            Err(e) => {
                eventlog::log(format!("stop proof {project}/T-{id} failed: {e:#}"));
                session.as_ref().map(|s| s.agent.clone())
            }
        };
        if session.is_none() && agent.is_none() {
            return;
        }
        if let Some(a) = &agent {
            lock(&self.inner.perms).1.remove(a);
        }
        // On a worker: the caller may be the agent's own tool call, which holds
        // the session.
        let spawned = self.spawn_worker(project, id, move |eng| {
            if let Some(s) = session {
                let mut work = lock(&s.work);
                if let Err(left) = eng.stop_env(&s, &mut work) {
                    eventlog::log(format!("proof app not stopped: {left}"));
                }
                lock(&s.turn).take();
                let _ = fs::remove_dir_all(s.run_dir.join("agent"));
            }
            if let Some(a) = agent {
                eng.host().archive_tab(&a);
            }
            Ok(())
        });
        if let Err(e) = spawned {
            eventlog::log(format!("stop proof {project}/T-{id} failed: {e:#}"));
        }
    }

    /// Feed `ProofFailed`; a ticket not `proving` ignores it.
    pub(super) fn proof_failed(&self, project: &str, id: u32, error: &str) {
        let input = Input::ProofFailed {
            error: error.to_string(),
        };
        if let Err(e) = self.input(project, id, input) {
            eventlog::log(format!("proof failed on {project}/T-{id}: {e:#}"));
        }
    }

    /// An event from a Proof tab.
    pub(super) fn on_proof_event(&self, run: &Run, agent_id: &str, ev: AgentEvent) {
        let (project, id) = (run.project_id.clone(), run.ticket_id);
        let error = match ev {
            AgentEvent::WorkLost => return self.tell_lost(agent_id, "Finish with proof_submit."),
            AgentEvent::PermissionOpened => {
                let cfg = snapshot(run).unwrap_or_default();
                let stale = Input::ProofFailed {
                    error: "the Proof agent is waiting on a permission prompt".into(),
                };
                self.arm_timer(agent_id, run, &cfg, Some(stale));
                return;
            }
            AgentEvent::PermissionClosed => {
                lock(&self.inner.perms).1.remove(agent_id);
                return;
            }
            // The result's tool call lands before the turn ends.
            AgentEvent::TurnEnded => "the Proof agent finished without a result".to_string(),
            AgentEvent::OwnerStopped => "the Proof agent was stopped".to_string(),
            AgentEvent::Exited { error } => {
                lock(&self.inner.perms).1.remove(agent_id);
                error.unwrap_or_else(|| "the Proof tab exited".to_string())
            }
        };
        self.proof_failed(&project, id, &error);
    }

    /// Restart: whatever ran the proof is gone. Stop what it left and start over.
    pub(super) fn reconcile_proving(&self, project: &str, id: u32, run: &Run) {
        if lock(&self.inner.proofs).contains_key(&(project.to_string(), id)) {
            return;
        }
        if let Some(a) = run.proof_agent_id.as_deref().filter(|a| *a != STARTING) {
            self.host().archive_tab(a);
        }
        if let Err(e) = self.with_db(|db| db.set_proof_agent(project, id, None)) {
            eventlog::log(format!("reconcile proof {project}/T-{id} failed: {e:#}"));
            return;
        }
        self.schedule_proofs(project);
    }
}
