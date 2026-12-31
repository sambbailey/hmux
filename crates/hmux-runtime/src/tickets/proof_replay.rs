//! hmux's own run of the Proof agent's scripts, on the ticket's version and on
//! the base, and the rules that judge what they saw. Only this run counts.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use hmux_core::full_run::Slot;
use serde::{Deserialize, Serialize};

use super::checks;
use super::config::BoardConfig;
use super::git;
use super::proof::{self, Criterion, CriterionResult, Finding, ProofReport, RuleGroup};
use super::proof_browser;
use super::proof_diff;
use super::proof_env::{self, AppEnv};

pub const MAX_BREAKS: usize = 5;
const SCRIPT_LIMIT: Duration = Duration::from_secs(120);
/// Test output kept when looking for a test's name and failure line.
const TEST_TAIL: usize = 1_000_000;
const PROVES_NOTHING: &str = "passes without the change too, so it proves nothing";
const DESIGN_GUIDES: [&str; 3] = ["DESIGN.md", "docs/design/DESIGN.md", "docs/DESIGN.md"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptKind {
    Browser,
    Command,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofScript {
    pub id: String,
    pub kind: ScriptKind,
    pub body: String,
}

/// Where a changed UI file shows, or why it shows nowhere.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenFor {
    pub file: String,
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// A patch that breaks a behaviour, and the test that must notice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Break {
    pub behaviour: String,
    pub patch: String,
    pub test_command: String,
    pub test_name: String,
    pub fail_line: String,
}

/// Why a weakened test is right.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    pub item: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleIssue {
    pub screen: String,
    pub issue: String,
    pub rule: String,
}

/// What the Proof agent hands in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Submission {
    pub criteria: Vec<Criterion>,
    pub scripts: Vec<ProofScript>,
    pub screens: Vec<ScreenFor>,
    pub breaks: Vec<Break>,
    pub breaks_left_out: Vec<String>,
    pub weakened: Vec<Reason>,
    pub style_issues: Vec<StyleIssue>,
    pub nothing_to_run: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub url: Option<String>,
    pub init_script: Option<PathBuf>,
    pub out: PathBuf,
    pub cwd: PathBuf,
    pub sizes: Vec<u32>,
    pub measure: bool,
    pub scripts: Vec<ProofScript>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScriptResult {
    pub id: String,
    pub ok: bool,
    pub error: Option<String>,
    pub output: String,
    pub shots: Vec<String>,
    pub console_errors: Vec<String>,
    pub failed_requests: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LayoutHit {
    pub size: u32,
    pub theme: String,
    pub rule: String,
    pub selector: String,
    pub text: String,
    pub shot: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Used {
    pub prop: String,
    pub value: String,
    pub selector: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Styles {
    pub used: Vec<Used>,
    pub tokens: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Screen {
    pub name: String,
    pub script: String,
    pub layout: Vec<LayoutHit>,
    pub styles: Option<Styles>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct JobResult {
    pub sandbox: bool,
    pub scripts: Vec<ScriptResult>,
    pub screens: Vec<Screen>,
}

/// Runs a job's scripts. An error means it could not run at all.
pub trait Runner: Send + Sync {
    fn run(&self, job: &Job) -> Result<JobResult, String>;
}

/// `runner.mjs` under Node.
pub struct NodeRunner {
    /// The folder holding `runner.mjs` and its rules.
    pub js: PathBuf,
    /// The folder whose `node_modules` holds Playwright.
    pub playwright: PathBuf,
    /// `None`: Playwright's own cache.
    pub browsers: Option<PathBuf>,
}

impl NodeRunner {
    /// hmux's own, under `proofs_root`.
    pub fn at(root: &Path) -> Result<NodeRunner, String> {
        Ok(NodeRunner {
            js: proof_browser::write_js(root)
                .map_err(|e| format!("cannot write Proof's scripts: {e}"))?,
            playwright: proof_browser::tools_dir(root),
            browsers: Some(proof_browser::browsers_dir(root)),
        })
    }
}

impl Runner for NodeRunner {
    fn run(&self, job: &Job) -> Result<JobResult, String> {
        let io = |e: std::io::Error| format!("cannot run the scripts: {e}");
        fs::create_dir_all(&job.out).map_err(io)?;
        let file = job.out.join("job.json");
        let text = serde_json::to_string(job).map_err(|e| e.to_string())?;
        fs::write(&file, text).map_err(io)?;
        let _ = fs::remove_file(job.out.join("result.json"));
        let log = fs::File::create(job.out.join("runner.log")).map_err(io)?;
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "exec nice -n 10 node \"$0\" \"$1\""])
            .arg(self.js.join("runner.mjs"))
            .arg(&file)
            .env("PATH", hmux_core::paths::login_path())
            .env("HMUX_PLAYWRIGHT", &self.playwright)
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(io)?)
            .stderr(log)
            .process_group(0);
        if let Some(browsers) = &self.browsers {
            command.env("PLAYWRIGHT_BROWSERS_PATH", browsers);
        }
        let mut child = command.spawn().map_err(io)?;
        // Every script has its own limit inside; this catches a hung runner.
        let limit = SCRIPT_LIMIT * (job.scripts.len() as u32 + 1);
        let began = Instant::now();
        let status = loop {
            match child.try_wait().map_err(io)? {
                Some(status) => break Some(status),
                None if began.elapsed() < limit => thread::sleep(Duration::from_millis(100)),
                None => {
                    // SAFETY: plain syscall on the group this function created.
                    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                    let _ = child.wait();
                    break None;
                }
            }
        };
        let said = || fs::read_to_string(job.out.join("runner.log")).unwrap_or_default();
        if !status.is_some_and(|s| s.success()) {
            return Err(format!("the script runner failed: {}", said().trim()));
        }
        let text = fs::read_to_string(job.out.join("result.json")).map_err(io)?;
        serde_json::from_str(&text).map_err(|e| format!("unreadable result: {e}"))
    }
}

/// Proof couldn't run: never a pass, and not the ticket's fault either.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CouldNotRun(pub String);

pub struct ReplayCtx<'a> {
    pub repo: &'a Path,
    /// The top of the ticket's worktree, and the project's folder inside it.
    pub worktree: &'a Path,
    pub subdir: &'a Path,
    pub sha: &'a str,
    /// The merge base.
    pub base_sha: &'a str,
    pub cfg: &'a BoardConfig,
    /// `<proofs>/<project>`, where the base build is kept.
    pub project_dir: &'a Path,
    /// This run's folder: pictures land here.
    pub run_dir: &'a Path,
    /// Off for the replay before a merge: no breaks, no test rules.
    pub check_tests: bool,
    /// A turn in the machine's full-run queue; `None` once the run is unwanted.
    pub turn: &'a dyn Fn(&str) -> Option<Slot>,
    pub runner: &'a dyn Runner,
}

/// The design guide in force, relative to the project's folder.
pub fn design_guide(cfg: &BoardConfig, cwd: &Path) -> Option<String> {
    let set = cfg
        .proof_design_guide
        .as_deref()
        .filter(|p| !p.trim().is_empty());
    match set {
        Some(path) => Some(path.to_string()),
        None => DESIGN_GUIDES
            .iter()
            .find(|p| cwd.join(p).is_file())
            .map(|p| p.to_string()),
    }
}

/// A checkout that goes when the replay does, however it ends.
struct Copy {
    repo: PathBuf,
    dir: PathBuf,
}

impl Drop for Copy {
    fn drop(&mut self) {
        git::drop_detached(&self.repo, &self.dir);
    }
}

/// A build of the ticket's version, gone when this is.
struct BuildDir(PathBuf);

impl Drop for BuildDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn take_turn(ctx: &ReplayCtx, what: &str) -> Result<Slot, CouldNotRun> {
    (ctx.turn)(what).ok_or_else(|| CouldNotRun("the run was stopped".into()))
}

fn copy_of(ctx: &ReplayCtx, sha: &str, dir: PathBuf) -> Result<Copy, CouldNotRun> {
    git::drop_detached(ctx.repo, &dir);
    git::add_detached(ctx.repo, &dir, sha)
        .map_err(|e| CouldNotRun(format!("cannot copy {sha}: {e:#}")))?;
    let copy = Copy {
        repo: ctx.repo.to_path_buf(),
        dir,
    };
    let setup = ctx.cfg.setup_command.trim();
    if !setup.is_empty() {
        let turn = take_turn(ctx, "proof setup")?;
        let out = checks::run_in(
            Some(&turn),
            None,
            setup,
            &copy.dir.join(ctx.subdir),
            Duration::from_secs(ctx.cfg.check_timeout_secs),
            16_384,
            &[],
            &|| false,
        );
        if out.exit_code != Some(0) || out.timed_out {
            return Err(CouldNotRun(format!(
                "the setup command failed in a copy:\n{}",
                out.output_tail
            )));
        }
    }
    Ok(copy)
}

/// One version of the app: where its sources are and where it was built.
struct Version {
    cwd: PathBuf,
    out: PathBuf,
}

enum Trouble {
    Build(String),
    Start(String),
    Other(CouldNotRun),
}

impl From<CouldNotRun> for Trouble {
    fn from(e: CouldNotRun) -> Self {
        Trouble::Other(e)
    }
}

fn build(ctx: &ReplayCtx, cwd: &Path, out: &Path) -> Result<(), Trouble> {
    let cmd = ctx.cfg.proof_build_command.trim();
    if cmd.is_empty() {
        return Ok(());
    }
    let _ = fs::remove_dir_all(out);
    let turn = take_turn(ctx, "proof build")?;
    let timeout = Duration::from_secs(ctx.cfg.check_timeout_secs);
    let done = proof_env::build(&turn, cmd, cwd, out, timeout);
    if done.exit_code != Some(0) || done.timed_out {
        return Err(Trouble::Build(done.output_tail));
    }
    Ok(())
}

fn start(ctx: &ReplayCtx, out: &Path, dir: &Path) -> Result<Option<AppEnv>, Trouble> {
    let cmd = ctx.cfg.proof_start_command.trim();
    if cmd.is_empty() {
        return Ok(None);
    }
    let stop_cmd = &ctx.cfg.proof_stop_command;
    let once = || {
        let _ = fs::remove_dir_all(dir);
        proof_env::start(cmd, out, dir, stop_cmd)
    };
    once()
        .or_else(|_| once())
        .map(Some)
        .map_err(|e| Trouble::Start(e.to_string()))
}

/// Run `scripts` against a fresh environment of `version`.
fn run_in_env(
    ctx: &ReplayCtx,
    version: &Version,
    scripts: Vec<ProofScript>,
    out: &Path,
) -> Result<JobResult, Trouble> {
    let turn = take_turn(ctx, "proof run")?;
    let dir = ctx.run_dir.join("env");
    let env = start(ctx, &version.out, &dir)?;
    // Without an app there is nothing for a browser to open.
    let (run, unrun): (Vec<_>, Vec<_>) = scripts
        .into_iter()
        .partition(|s| env.is_some() || s.kind == ScriptKind::Command);
    let job = Job {
        url: env.as_ref().map(|e| e.url.clone()),
        init_script: env.as_ref().and_then(|e| e.init_script.clone()),
        out: out.to_path_buf(),
        cwd: version.cwd.clone(),
        sizes: ctx.cfg.proof_sizes.clone(),
        measure: true,
        scripts: run,
    };
    let result = ctx.runner.run(&job);
    if let Some(env) = env {
        proof_env::stop(env, &ctx.cfg.proof_stop_command)
            .map_err(|left| CouldNotRun(format!("the app could not be stopped: {left}")))?;
        let _ = fs::remove_dir_all(&dir);
    }
    drop(turn);
    let mut result = result.map_err(CouldNotRun)?;
    result
        .scripts
        .extend(unrun.into_iter().map(|s| ScriptResult {
            id: s.id,
            error: Some("there is no start command, so no app to open".into()),
            ..Default::default()
        }));
    Ok(result)
}

/// The ticket's version: a failed script runs once more in another fresh
/// environment, and that answer counts.
fn run_ticket(ctx: &ReplayCtx, sub: &Submission) -> Result<JobResult, Trouble> {
    let cwd = ctx.worktree.join(ctx.subdir);
    let out = if ctx.cfg.proof_build_command.trim().is_empty() {
        cwd.clone()
    } else {
        ctx.run_dir.join("build")
    };
    // Dropped however the run ends.
    let _built = BuildDir(ctx.run_dir.join("build"));
    build(ctx, &cwd, &out)?;
    let version = Version { cwd, out };
    let mut result = run_in_env(ctx, &version, sub.scripts.clone(), ctx.run_dir)?;
    let failed: HashSet<String> = result
        .scripts
        .iter()
        .filter(|s| !s.ok)
        .map(|s| s.id.clone())
        .collect();
    if !failed.is_empty() {
        let again: Vec<_> = sub
            .scripts
            .iter()
            .filter(|s| failed.contains(&s.id))
            .cloned()
            .collect();
        let second = run_in_env(ctx, &version, again, ctx.run_dir)?;
        result.scripts.retain(|s| !failed.contains(&s.id));
        result.screens.retain(|s| !failed.contains(&s.script));
        result.scripts.extend(second.scripts);
        result.screens.extend(second.screens);
    }
    Ok(result)
}

/// Keep only the build of the base in force.
fn sweep_bases(project_dir: &Path, keep: &str) {
    let Ok(entries) = fs::read_dir(project_dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("base-") && name != keep {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

/// The base version, built once per base commit.
fn run_base(ctx: &ReplayCtx, sub: &Submission) -> Result<JobResult, Trouble> {
    let name = format!("base-{}", ctx.base_sha);
    let home = ctx.project_dir.join(&name);
    sweep_bases(ctx.project_dir, &name);
    let copy = copy_of(ctx, ctx.base_sha, home.join("src"))?;
    let cwd = copy.dir.join(ctx.subdir);
    let out = if ctx.cfg.proof_build_command.trim().is_empty() {
        cwd.clone()
    } else {
        let out = home.join("out");
        let built = home.join("built");
        if !built.is_file() {
            build(ctx, &cwd, &out)?;
            fs::write(&built, ctx.base_sha)
                .map_err(|e| CouldNotRun(format!("cannot record the base build: {e}")))?;
        }
        out
    };
    let version = Version { cwd, out };
    run_in_env(
        ctx,
        &version,
        sub.scripts.clone(),
        &ctx.run_dir.join("base"),
    )
}

/// What a port-independent comparison of errors reads.
fn without_ports(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find("127.0.0.1:") {
        let end = i + "127.0.0.1:".len();
        out.push_str(&rest[..end]);
        rest = rest[end..].trim_start_matches(|c: char| c.is_ascii_digit());
    }
    out + rest
}

fn finding(rule: RuleGroup, what: String) -> Finding {
    Finding {
        rule,
        what,
        screen: None,
        shot: None,
        old: false,
    }
}

fn layout_findings(ticket: &JobResult, base: &JobResult) -> Vec<Finding> {
    let in_base: HashSet<(u32, &str, &str)> = base
        .screens
        .iter()
        .flat_map(|s| &s.layout)
        .map(|h| (h.size, h.rule.as_str(), h.selector.as_str()))
        .collect();
    let mut order = Vec::new();
    let mut groups: HashMap<(&str, &str, &str), Vec<&LayoutHit>> = HashMap::new();
    for screen in &ticket.screens {
        for hit in &screen.layout {
            let key = (
                screen.name.as_str(),
                hit.rule.as_str(),
                hit.selector.as_str(),
            );
            let group = groups.entry(key).or_default();
            if group.is_empty() {
                order.push(key);
            }
            group.push(hit);
        }
    }
    order
        .into_iter()
        .map(|key| {
            let hits = &groups[&key];
            let is_old = |h: &&&LayoutHit| in_base.contains(&(h.size, key.1, key.2));
            let new: Vec<&&LayoutHit> = hits.iter().filter(|h| !is_old(h)).collect();
            let old = new.is_empty();
            let shown: Vec<&&LayoutHit> = if old { hits.iter().collect() } else { new };
            let mut sizes: Vec<u32> = shown.iter().map(|h| h.size).collect();
            sizes.sort_unstable();
            sizes.dedup();
            let sizes = sizes
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            let text = shown.first().map_or("", |h| h.text.as_str());
            Finding {
                rule: RuleGroup::Layout,
                what: format!("{} at {sizes} px: {} “{text}”", key.1, key.2),
                screen: Some(key.0.to_string()),
                shot: shown.iter().find_map(|h| h.shot.clone()),
                old,
            }
        })
        .collect()
}

/// The red, green and blue of an `rgb()` or `rgba()` value.
fn rgb(value: &str) -> Option<String> {
    let inner = value.strip_prefix("rgb")?.split_once('(')?.1;
    let parts: Vec<&str> = inner.split(',').take(3).map(str::trim).collect();
    (parts.len() == 3).then(|| parts.join(",").trim_end_matches(')').to_string())
}

/// The values in a style a theme must offer: a colour by its rgb, a radius
/// corner by corner.
fn values(prop: &str, value: &str) -> Vec<String> {
    if let Some(c) = rgb(value) {
        vec![c]
    } else if prop == "border-radius" {
        value.split_whitespace().map(String::from).collect()
    } else {
        vec![value.to_string()]
    }
}

fn style_findings(ticket: &JobResult, base: &JobResult) -> Vec<Finding> {
    let mut allowed: HashSet<String> = HashSet::from(["0px".to_string()]);
    let styles = |r: &JobResult| -> Vec<Styles> {
        r.screens.iter().filter_map(|s| s.styles.clone()).collect()
    };
    for s in styles(ticket).iter().chain(&styles(base)) {
        for t in &s.tokens {
            allowed.extend(values("", t));
        }
    }
    for s in styles(base) {
        for u in &s.used {
            allowed.extend(values(&u.prop, &u.value));
        }
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for screen in &ticket.screens {
        for u in screen.styles.iter().flat_map(|s| &s.used) {
            let off = values(&u.prop, &u.value)
                .iter()
                .any(|v| !allowed.contains(v));
            if off && seen.insert((u.prop.clone(), u.value.clone())) {
                out.push(Finding {
                    rule: RuleGroup::Styles,
                    what: format!(
                        "{} {} is neither a theme token nor on the base version: {}",
                        u.prop, u.value, u.selector
                    ),
                    screen: Some(screen.name.clone()),
                    shot: None,
                    old: false,
                });
            }
        }
    }
    out
}

fn function_findings(ticket: &JobResult, base: &JobResult) -> Vec<Finding> {
    type Pick = fn(&ScriptResult) -> &Vec<String>;
    let kinds: [(&str, Pick); 2] = [
        ("console error", |s| &s.console_errors),
        ("failed request", |s| &s.failed_requests),
    ];
    let mut out = Vec::new();
    for (what, pick) in kinds {
        let before: HashSet<String> = base
            .scripts
            .iter()
            .flat_map(pick)
            .map(|l| without_ports(l))
            .collect();
        let mut seen = HashSet::new();
        for line in ticket.scripts.iter().flat_map(pick) {
            let plain = without_ports(line);
            if !before.contains(&plain) && seen.insert(plain) {
                out.push(finding(RuleGroup::Functions, format!("new {what}: {line}")));
            }
        }
    }
    out
}

/// How the finding for a failed script that no criterion names begins.
pub(super) fn script_failed(id: &str) -> String {
    format!("script `{id}` failed")
}

/// A failed script stops a pass even when no criterion names it.
fn unnamed_failures(sub: &Submission, ticket: &JobResult) -> Vec<Finding> {
    let named = |id: &str| sub.criteria.iter().any(|c| c.script.as_deref() == Some(id));
    ticket
        .scripts
        .iter()
        .filter(|s| !s.ok && !named(&s.id))
        .map(|s| {
            let error = s.error.as_deref().unwrap_or_default();
            let what = format!("{}: {error}", script_failed(&s.id));
            finding(RuleGroup::Functions, what)
        })
        .collect()
}

/// Each criterion as the replay leaves it.
fn judge(sub: &Submission, ticket: &JobResult, base: &JobResult) -> Vec<Criterion> {
    let find = |r: &'_ JobResult, id: &str| r.scripts.iter().find(|s| s.id == id).cloned();
    sub.criteria
        .iter()
        .map(|claimed| {
            let mut c = claimed.clone();
            c.looked_ms = None;
            let Some(ran) = c.script.as_deref().and_then(|id| find(ticket, id)) else {
                if c.result == CriterionResult::Proved {
                    c.result = CriterionResult::Failed;
                    c.saw = "no script ran for it".into();
                }
                return c;
            };
            c.shots = ran.shots.clone();
            c.output = ran.output.clone();
            if !ran.ok {
                c.result = CriterionResult::Failed;
                c.saw = ran.error.clone().unwrap_or_default();
                c.expected.get_or_insert_with(|| c.text.clone());
            } else if c.result == CriterionResult::Proved {
                let before = find(base, &ran.id).is_some_and(|b| b.ok);
                if before && !c.keeps {
                    c.result = CriterionResult::Failed;
                    c.saw = PROVES_NOTHING.into();
                    c.expected = Some("its script to fail on the base version".into());
                }
            }
            c
        })
        .collect()
}

/// Whether the patch edits a test instead of the code it tests.
fn touches_a_test(patch: &str) -> bool {
    patch.lines().any(|l| {
        if let Some(path) = l
            .strip_prefix("+++ b/")
            .or_else(|| l.strip_prefix("--- a/"))
        {
            return path.contains(".spec.")
                || path.contains(".test.")
                || path.contains("_test.")
                || path.split('/').any(|p| p == "tests");
        }
        (l.starts_with('+') || l.starts_with('-'))
            && ["assert", "#[test]", "#[cfg(test)]"]
                .iter()
                .any(|m| l.contains(m))
    })
}

fn run_test(ctx: &ReplayCtx, cwd: &Path, command: &str) -> Result<(bool, String), CouldNotRun> {
    let turn = take_turn(ctx, "proof broken copy")?;
    let out = checks::run_in(
        Some(&turn),
        None,
        &format!("renice -n 10 -p $$ >/dev/null 2>&1\n{command}"),
        cwd,
        Duration::from_secs(ctx.cfg.check_timeout_secs),
        TEST_TAIL,
        &[],
        &|| false,
    );
    Ok((out.exit_code == Some(0) && !out.timed_out, out.output_tail))
}

/// Why `b` does not show that its test can fail; `None` when it does.
fn try_break(ctx: &ReplayCtx, copy: &Path, b: &Break) -> Result<Option<String>, CouldNotRun> {
    if touches_a_test(&b.patch) {
        return Ok(Some("the patch changes a test".into()));
    }
    if b.test_name.trim().is_empty() || b.fail_line.trim().is_empty() {
        return Ok(Some("the test's name or failure line is missing".into()));
    }
    let cwd = copy.join(ctx.subdir);
    let (passed, output) = run_test(ctx, &cwd, &b.test_command)?;
    if !passed || !output.contains(&b.test_name) || output.contains(&b.fail_line) {
        return Ok(Some(format!(
            "`{}` does not pass with `{}` in its output on the ticket's code",
            b.test_command, b.test_name
        )));
    }
    let patch = ctx.run_dir.join("break.patch");
    let mut text = b.patch.clone();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    fs::write(&patch, text).map_err(|e| CouldNotRun(format!("cannot write the patch: {e}")))?;
    if let Err(e) = git::apply_patch(copy, &patch, false) {
        return Ok(Some(format!("the patch does not apply: {e}")));
    }
    let broken = run_test(ctx, &cwd, &b.test_command);
    let reversed = git::apply_patch(copy, &patch, true);
    let _ = fs::remove_file(&patch);
    let (passed, output) = broken?;
    reversed.map_err(|e| CouldNotRun(format!("cannot undo the patch: {e}")))?;
    let noticed = !passed && output.contains(&b.test_name) && output.contains(&b.fail_line);
    Ok((!noticed).then(|| {
        "the test did not fail on the broken copy (a build error doesn't count)".to_string()
    }))
}

/// The rules about tests: breaks, weakened tests, and a change with none.
fn test_findings(
    ctx: &ReplayCtx,
    sub: &Submission,
    changes: &[git::FileChange],
    paths: &[String],
    notes: &mut Vec<String>,
) -> Result<Vec<Finding>, CouldNotRun> {
    let mut out = Vec::new();
    if !sub.breaks.is_empty() {
        let copy = copy_of(ctx, ctx.sha, ctx.run_dir.join("broken"))?;
        for b in sub.breaks.iter().take(MAX_BREAKS) {
            if let Some(why) = try_break(ctx, &copy.dir, b)? {
                out.push(finding(
                    RuleGroup::Tests,
                    format!("Breaking “{}”: {why}", b.behaviour),
                ));
            }
        }
    }
    let left_out = sub
        .breaks_left_out
        .iter()
        .chain(sub.breaks.iter().skip(MAX_BREAKS).map(|b| &b.behaviour));
    notes.extend(left_out.map(|b| format!("Not broken on purpose: {b}")));
    for item in proof_diff::weakened(changes) {
        match sub
            .weakened
            .iter()
            .find(|r| r.item == item && !r.reason.trim().is_empty())
        {
            Some(r) => notes.push(format!("{item}: {}", r.reason.trim())),
            None => out.push(finding(
                RuleGroup::Tests,
                format!("{item}: no reason given"),
            )),
        }
    }
    if proof_diff::changes_behaviour(paths)
        && sub.breaks.is_empty()
        && !proof_diff::adds_tests(changes)
    {
        out.push(finding(
            RuleGroup::Tests,
            "The app changed and no test covers the change".into(),
        ));
    }
    Ok(out)
}

pub fn replay(ctx: &ReplayCtx, sub: &Submission) -> Result<ProofReport, CouldNotRun> {
    fs::create_dir_all(ctx.run_dir)
        .map_err(|e| CouldNotRun(format!("cannot make the run's folder: {e}")))?;
    let changes = git::changes(ctx.repo, ctx.base_sha, ctx.sha)
        .map_err(|e| CouldNotRun(format!("cannot read the diff: {e:#}")))?;
    let paths: Vec<String> = changes.iter().map(|c| c.path.clone()).collect();
    let app_changed = proof_diff::app_changed(&paths);
    let nothing = sub.nothing_to_run.as_deref().filter(|_| !app_changed);

    let mut notes = Vec::new();
    let mut findings = Vec::new();
    let mut criteria = sub.criteria.clone();
    if nothing.is_none() {
        let ran = if sub.scripts.is_empty() {
            Ok((JobResult::default(), None))
        } else {
            match run_ticket(ctx, sub) {
                Ok(ticket) => match run_base(ctx, sub) {
                    Ok(base) => Ok((ticket, Some(base))),
                    Err(Trouble::Build(e) | Trouble::Start(e)) => {
                        return Err(CouldNotRun(format!("the base version didn't run:\n{e}")))
                    }
                    Err(Trouble::Other(e)) => return Err(e),
                },
                Err(e) => Err(e),
            }
        };
        match ran {
            Ok((ticket, base)) => {
                let base = base.unwrap_or_default();
                if !ticket.screens.is_empty() {
                    if !ticket.sandbox {
                        notes.push("The browser ran without its sandbox.".into());
                    }
                    if design_guide(ctx.cfg, &ctx.worktree.join(ctx.subdir)).is_none() {
                        notes.push(
                            "No design guide: styles were compared with neighbouring screens only."
                                .into(),
                        );
                    }
                }
                criteria = judge(sub, &ticket, &base);
                findings.extend(layout_findings(&ticket, &base));
                findings.extend(style_findings(&ticket, &base));
                findings.extend(function_findings(&ticket, &base));
                findings.extend(unnamed_failures(sub, &ticket));
                for claim in &sub.screens {
                    let Some(name) = claim.screen.as_deref() else {
                        continue;
                    };
                    if !ticket.screens.iter().any(|s| s.name == name) {
                        notes.push(format!(
                            "No script measured the screen “{name}”, named for {}.",
                            claim.file
                        ));
                    }
                }
            }
            Err(Trouble::Build(output)) => {
                findings.push(finding(RuleGroup::Functions, "The build failed".into()));
                notes.push(output);
                criteria = judge(sub, &JobResult::default(), &JobResult::default());
            }
            Err(Trouble::Start(log)) => {
                findings.push(finding(
                    RuleGroup::Functions,
                    "The app doesn't start".into(),
                ));
                notes.push(log);
                criteria = judge(sub, &JobResult::default(), &JobResult::default());
            }
            Err(Trouble::Other(e)) => return Err(e),
        }
        findings.extend(sub.style_issues.iter().map(|i| Finding {
            screen: Some(i.screen.clone()),
            ..finding(RuleGroup::Styles, format!("{} ({})", i.issue, i.rule))
        }));
        if ctx.check_tests {
            findings.extend(test_findings(ctx, sub, &changes, &paths, &mut notes)?);
        }
    }

    let outcome = proof::settle(&criteria, &findings, app_changed, nothing);
    let reason = match outcome {
        proof::ProofOutcome::NothingToRun => nothing.map(str::to_string),
        proof::ProofOutcome::Held => Some("The app changed but nothing could be run.".into()),
        _ => None,
    };
    Ok(ProofReport {
        outcome,
        reason,
        criteria,
        findings,
        notes,
    })
}

#[cfg(test)]
#[path = "tests/proof_replay_tests.rs"]
mod tests;
