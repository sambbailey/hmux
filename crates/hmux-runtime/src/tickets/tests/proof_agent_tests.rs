//! The Proof agent's lifecycle and tools, with a fake host and runner.

use super::*;
use crate::tickets::proof_agent::sweep_pictures;
use crate::tickets::proof_env;
use crate::tickets::proof_replay::{Job, JobResult, Runner, ScriptResult};

/// Scripts pass in `proof_try` and on the ticket, and fail on the base; a body
/// saying `broken` fails in hmux's replay.
struct Scripts;

impl Runner for Scripts {
    fn run(&self, job: &Job) -> Result<JobResult, String> {
        let base = job.cwd.to_string_lossy().contains("base-");
        let tried = job.out.to_string_lossy().contains("try-");
        Ok(JobResult {
            sandbox: true,
            scripts: job
                .scripts
                .iter()
                .map(|s| {
                    let ok = !base && (tried || !s.body.contains("broken"));
                    ScriptResult {
                        id: s.id.clone(),
                        ok,
                        error: (!ok).then(|| "not there".into()),
                        ..Default::default()
                    }
                })
                .collect(),
            screens: vec![],
        })
    }
}

fn with_runner(e: &Env) {
    *e.host.proof_runner.lock().unwrap() = Some(Arc::new(Scripts));
}

fn tabs(e: &Env) -> usize {
    e.host
        .calls()
        .iter()
        .filter(|c| matches!(c, HostCall::CreateProofTab { .. }))
        .count()
}

fn prover_of(e: &Env, id: u32) -> Option<String> {
    e.eng
        .detail(P, id)
        .unwrap()
        .run
        .and_then(|r| r.proof_agent_id)
        .filter(|a| a != "starting")
}

/// The ticket's Proof tab, once it has been told what to do.
fn prover(e: &Env, id: u32) -> String {
    wait_until("the Proof agent's prompt", || {
        prover_of(e, id).is_some_and(|a| !agent_prompts(e, &a).is_empty())
    });
    prover_of(e, id).unwrap()
}

fn cfg() -> Value {
    json!({"proof_enabled": true, "max_concurrent": 2})
}

/// A ticket being proved; returns the Proof tab.
fn proving() -> Option<(Env, String)> {
    let e = started(cfg())?;
    with_runner(&e);
    to_review(&e, 1, "b.txt", "b\n");
    let a = prover(&e, 1);
    Some((e, a))
}

fn submission(result: &str, body: &str) -> Value {
    json!({
        "criteria": [{"text": "b is there", "result": result, "script": "a", "saw": "it"}],
        "scripts": [{"id": "a", "kind": "command", "body": body}],
    })
}

fn call(e: &Env, agent: &str, tool: &str, args: Value) -> Result<String, String> {
    let res = e.eng.proof_call(agent, tool, &args);
    e.eng.idle();
    res
}

fn proved_sha(e: &Env, id: u32) -> Option<String> {
    e.eng.detail(P, id).unwrap().run.and_then(|r| r.proved_sha)
}

fn head(e: &Env, id: u32) -> String {
    let run = e.eng.detail(P, id).unwrap().run.unwrap();
    git::rev(&run.worktree_path, "HEAD").unwrap()
}

#[test]
fn the_proof_agent_gets_its_own_tab_and_only_its_tools() {
    let Some((e, a)) = proving() else { return };
    assert_eq!(state(&e, 1).sub_status.as_deref(), Some("proving"));
    assert!(e.eng.is_proof_agent(&a));
    assert!(!e.eng.is_reviewer_agent(&a));
    assert_eq!(e.eng.agents_at_work(), std::slice::from_ref(&a));
    let tools = e.eng.proof_allowed_tools(&a);
    assert!(tools.iter().any(|t| t == "Read"));
    assert!(tools.iter().any(|t| t.starts_with("Read(//")), "{tools:?}");
    assert!(!tools.iter().any(|t| t.starts_with("Edit")));
    let text = &agent_prompts(&e, &a)[0];
    assert!(text.contains("proof_submit"), "{text}");
    assert!(!text.contains("{{"), "{text}");
}

#[test]
fn a_replay_that_passes_is_recorded_against_the_commit() {
    let Some((e, a)) = proving() else { return };
    let out = call(&e, &a, "proof_submit", submission("proved", "true")).unwrap();
    assert!(out.contains("proved"), "{out}");
    assert_eq!(proved_sha(&e, 1), Some(head(&e, 1)));
    assert_eq!(state(&e, 1).sub_status, None);
    assert!(e.host.calls().contains(&HostCall::Archive(a.clone())));
    assert!(call(&e, &a, "proof_submit", submission("proved", "true")).is_err());
}

#[test]
fn a_claimed_pass_with_a_failing_script_goes_back() {
    let Some((e, a)) = proving() else { return };
    call(&e, &a, "proof_submit", submission("proved", "broken")).unwrap();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(proved_sha(&e, 1), None);
    let worker = agent_of(&e, 1);
    let told = agent_prompts(&e, &worker).pop().unwrap();
    assert!(
        told.contains("b is there") && told.contains("broken"),
        "{told}"
    );
}

#[test]
fn a_script_that_passed_for_the_agent_only_is_returned_twice() {
    let Some((e, a)) = proving() else { return };
    call(
        &e,
        &a,
        "proof_try",
        json!({"kind": "command", "body": "broken"}),
    )
    .unwrap();
    for _ in 0..2 {
        let out = call(&e, &a, "proof_submit", submission("proved", "broken")).unwrap();
        assert!(out.starts_with("Not stored"), "{out}");
        assert_eq!(state(&e, 1).sub_status.as_deref(), Some("proving"));
    }
    call(&e, &a, "proof_submit", submission("proved", "broken")).unwrap();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn nothing_proved_holds_the_ticket_for_the_owner() {
    let Some((e, a)) = proving() else { return };
    let sub = json!({
        "criteria": [{"text": "feels fast", "result": "needs_you", "saw": "quick here"}],
        "scripts": [],
    });
    call(&e, &a, "proof_submit", sub).unwrap();
    let t = state(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    assert!(has_event(&e, 1, "proof_held"));
    assert_eq!(proved_sha(&e, 1), None);
}

#[test]
fn an_incomplete_submission_is_refused_with_what_is_missing() {
    let Some((e, a)) = proving() else { return };
    let no_script = json!({"criteria": [{"text": "x", "result": "proved"}], "scripts": []});
    let err = call(&e, &a, "proof_submit", no_script).unwrap_err();
    assert!(err.contains("has no script"), "{err}");
    let unknown =
        json!({"criteria": [{"text": "x", "result": "proved", "script": "z"}], "scripts": []});
    let err = call(&e, &a, "proof_submit", unknown).unwrap_err();
    assert!(err.contains("`z`"), "{err}");
    assert_eq!(state(&e, 1).sub_status.as_deref(), Some("proving"));
}

#[test]
fn an_agent_that_changes_the_code_gets_no_pass() {
    let Some((e, a)) = proving() else { return };
    let wt = e.eng.detail(P, 1).unwrap().run.unwrap().worktree_path;
    std::fs::write(wt.join("b.txt"), "edited\n").unwrap();
    let sub = submission("proved", "true");
    assert!(call(&e, &a, "proof_submit", sub.clone()).is_err());
    run_git(&wt, &["commit", "-qam", "sneaky"]);
    assert!(call(&e, &a, "proof_submit", sub).is_err());
    assert_eq!(proved_sha(&e, 1), None);
}

#[test]
fn without_a_start_command_there_is_no_app() {
    let Some((e, a)) = proving() else { return };
    let out = call(&e, &a, "proof_start", json!({})).unwrap();
    assert!(out.contains("no start command"), "{out}");
    let err = call(&e, &a, "proof_try", json!({"kind": "browser", "body": "x"})).unwrap_err();
    assert!(err.contains("proof_start"), "{err}");
}

#[test]
fn a_machine_that_cannot_prove_stops_the_ticket() {
    let Some(e) = started(cfg()) else { return };
    *e.host.proof_missing.lock().unwrap() = Some("Proof needs Node".into());
    to_review(&e, 1, "b.txt", "b\n");
    wait_until("the stop", || has_event(&e, 1, "proof_failed"));
    assert_eq!(tabs(&e), 0);
}

#[test]
fn a_turn_that_ends_without_a_result_leaves_the_ticket_to_the_owner() {
    let Some((e, a)) = proving() else { return };
    e.eng.on_agent_event(&a, AgentEvent::TurnEnded);
    e.eng.idle();
    assert_eq!(state(&e, 1).sub_status, None);
    assert!(has_event(&e, 1, "proof_failed"));
    assert!(e.host.calls().contains(&HostCall::Archive(a)));
}

#[test]
fn unattended_a_proof_that_could_not_run_is_tried_once_more() {
    let mut cfg = cfg();
    cfg["unattended"] = json!(true);
    cfg["check_command"] = json!("true");
    let Some(e) = started(cfg) else { return };
    with_runner(&e);
    to_review(&e, 1, "b.txt", "b\n");
    // Unattended turns the reviewer on: its pass hands the ticket to Proof.
    let pass = Input::ReviewPass {
        summary: "good".into(),
    };
    e.eng.input(P, 1, pass).unwrap();
    e.eng.idle();
    let a = prover(&e, 1);
    e.eng.on_agent_event(&a, AgentEvent::TurnEnded);
    e.eng.idle();
    wait_until("a second Proof tab", || tabs(&e) == 2);
    let b = prover(&e, 1);
    assert_ne!(a, b);
    e.eng.on_agent_event(&b, AgentEvent::TurnEnded);
    e.eng.idle();
    assert!(has_event(&e, 1, "proof_failed"));
    assert_eq!(tabs(&e), 2);
}

#[test]
fn an_agent_over_its_limit_is_stopped() {
    let Some(e) = started(cfg()) else { return };
    with_runner(&e);
    *e.host.proof_limit.lock().unwrap() = Some(Duration::from_millis(100));
    to_review(&e, 1, "b.txt", "b\n");
    wait_until("the limit", || has_event(&e, 1, "proof_failed"));
}

#[test]
fn a_second_ticket_waits_for_the_turn() {
    let Some(e) = env(cfg()) else { return };
    with_runner(&e);
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    to_review(&e, 1, "b.txt", "b\n");
    let a = prover(&e, 1);
    to_review(&e, 2, "c.txt", "c\n");
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(tabs(&e), 1);
    call(&e, &a, "proof_submit", submission("proved", "true")).unwrap();
    wait_until("the second ticket's tab", || tabs(&e) == 2);
    prover(&e, 2);
}

#[test]
fn a_restart_starts_the_proof_over() {
    let Some((e, a)) = proving() else { return };
    e.eng.forget_proofs();
    e.eng.reconcile_all();
    e.eng.idle();
    wait_until("a new Proof tab", || tabs(&e) == 2);
    assert_ne!(prover(&e, 1), a);
    assert!(e.host.calls().contains(&HostCall::Archive(a)));
    assert_eq!(state(&e, 1).sub_status.as_deref(), Some("proving"));
}

#[test]
fn old_pictures_go_and_reports_stay() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("p/T-1/1");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::write(run.join("a.png"), "x").unwrap();
    std::fs::write(run.join("result.json"), "{}").unwrap();
    sweep_pictures(dir.path(), std::time::SystemTime::now());
    assert!(run.join("a.png").exists());
    let later = std::time::SystemTime::now() + Duration::from_secs(31 * 24 * 3600);
    sweep_pictures(dir.path(), later);
    assert!(!run.join("a.png").exists());
    assert!(run.join("result.json").exists());
}

// ---- What may merge ----

fn auto_cfg() -> Value {
    json!({"proof_enabled": true, "reviewer_enabled": true, "reviewer_auto_merge": true, "max_concurrent": 2})
}

/// Passes the review and Proof's turn starts.
fn to_proof(e: &Env) -> String {
    to_review(e, 1, "b.txt", "b\n");
    let pass = Input::ReviewPass {
        summary: "good".into(),
    };
    e.eng.input(P, 1, pass).unwrap();
    e.eng.idle();
    prover(e, 1)
}

fn move_base(e: &Env) {
    std::fs::write(e.repo_path.join("z.txt"), "z\n").unwrap();
    run_git(&e.repo_path, &["add", "."]);
    run_git(&e.repo_path, &["commit", "-qm", "base moved"]);
}

fn in_base(e: &Env, file: &str) -> bool {
    e.repo_path.join(file).exists()
}

#[test]
fn a_proved_commit_lands_by_itself() {
    let Some(e) = started(auto_cfg()) else { return };
    with_runner(&e);
    let a = to_proof(&e);
    assert!(!in_base(&e, "b.txt"));
    call(&e, &a, "proof_submit", submission("proved", "true")).unwrap();
    wait_until("the merge", || state(&e, 1).state == TicketState::Done);
    assert!(in_base(&e, "b.txt"));
}

#[test]
fn a_clean_catch_up_is_replayed_before_it_lands() {
    let Some(e) = started(auto_cfg()) else { return };
    with_runner(&e);
    let a = to_proof(&e);
    move_base(&e);
    let first = head(&e, 1);
    call(&e, &a, "proof_submit", submission("proved", "true")).unwrap();
    wait_until("the merge", || state(&e, 1).state == TicketState::Done);
    let proof = e.eng.with_db(|db| db.last_proof(P, 1)).unwrap().unwrap();
    assert_ne!(proof.sha, first, "the caught-up commit was replayed");
    assert!(in_base(&e, "b.txt") && in_base(&e, "z.txt"));
}

/// Passes until the base has `z.txt`.
struct BreaksWithBase;

impl Runner for BreaksWithBase {
    fn run(&self, job: &Job) -> Result<JobResult, String> {
        let mut r = Scripts.run(job)?;
        if job.cwd.join("z.txt").exists() && !job.cwd.to_string_lossy().contains("base-") {
            for s in &mut r.scripts {
                s.ok = false;
                s.error = Some("gone".into());
            }
        }
        Ok(r)
    }
}

#[test]
fn a_replay_that_fails_sends_back_and_leaves_the_base() {
    let Some(e) = started(auto_cfg()) else { return };
    *e.host.proof_runner.lock().unwrap() = Some(Arc::new(BreaksWithBase));
    let a = to_proof(&e);
    move_base(&e);
    call(&e, &a, "proof_submit", submission("proved", "true")).unwrap();
    wait_until("the send back", || {
        state(&e, 1).state == TicketState::InProgress
    });
    assert!(!in_base(&e, "b.txt"));
    let worker = agent_of(&e, 1);
    let told = agent_prompts(&e, &worker).pop().unwrap();
    assert!(told.contains("broke when combined with main"), "{told}");
}

#[test]
fn the_owner_may_merge_without_a_proof_and_it_says_so() {
    let Some(e) = started(auto_cfg()) else { return };
    with_runner(&e);
    let a = to_proof(&e);
    e.eng.approve(P, 1).unwrap();
    wait_until("the merge", || state(&e, 1).state == TicketState::Done);
    assert!(in_base(&e, "b.txt"));
    assert!(e.host.calls().contains(&HostCall::Archive(a)));
    let events = e.eng.detail(P, 1).unwrap().events;
    let approve = events.iter().find(|ev| ev.kind == "approve").unwrap();
    assert_eq!(approve.payload["without_proof"], json!(true));
}

#[test]
fn a_commit_after_the_proof_is_not_merged() {
    let Some(e) = started(auto_cfg()) else { return };
    with_runner(&e);
    let a = to_proof(&e);
    let wt = e.eng.detail(P, 1).unwrap().run.unwrap().worktree_path;
    let proved = head(&e, 1);
    // As if Proof had passed the commit before this one.
    std::fs::write(wt.join("late.txt"), "late\n").unwrap();
    run_git(&wt, &["add", "."]);
    run_git(&wt, &["commit", "-qm", "late"]);
    let tip = head(&e, 1);
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    e.eng
        .with_db(|db| {
            db.set_submitted_sha(run.id, &tip)?;
            db.set_proved_sha(run.id, Some(&proved))
        })
        .unwrap();
    let pass = Input::ProofPass {
        outcome: crate::tickets::proof::ProofOutcome::Proved,
        reason: None,
        sha: proved,
    };
    e.eng.input(P, 1, pass).unwrap();
    wait_until("the refusal", || has_event(&e, 1, "merge_error"));
    assert!(!in_base(&e, "late.txt"));
    drop(a);
}

/// Proved, then hmux stopped while the merge was under way, and the base moved.
fn proved_and_merging(runner: Arc<dyn Runner>) -> Option<Env> {
    let e = started(cfg())?;
    *e.host.proof_runner.lock().unwrap() = Some(runner);
    to_review(&e, 1, "b.txt", "b\n");
    let a = prover(&e, 1);
    call(&e, &a, "proof_submit", submission("proved", "true")).unwrap();
    e.eng.idle();
    move_base(&e);
    leave_sub_status(&e, 1, "merging");
    Some(e)
}

#[test]
fn a_merge_resumed_after_a_restart_is_still_replayed() {
    let Some(e) = proved_and_merging(Arc::new(Scripts)) else {
        return;
    };
    let first = head(&e, 1);
    e.eng.reconcile_all();
    wait_until("the merge", || state(&e, 1).state == TicketState::Done);
    let proof = e.eng.with_db(|db| db.last_proof(P, 1)).unwrap().unwrap();
    assert_ne!(proof.sha, first, "the caught-up commit was replayed");
}

#[test]
fn a_resumed_merge_whose_replay_fails_leaves_the_base() {
    let Some(e) = proved_and_merging(Arc::new(BreaksWithBase)) else {
        return;
    };
    e.eng.reconcile_all();
    wait_until("the send back", || {
        state(&e, 1).state == TicketState::InProgress
    });
    assert!(!in_base(&e, "b.txt"));
}

#[test]
fn an_approve_without_proof_still_stands_after_a_restart() {
    let Some((e, _)) = proving() else { return };
    e.eng.forget_proofs();
    e.eng
        .with_db(|db| {
            db.transition(P, 1, |t| {
                t.sub_status = Some("merging".into());
                Ok(vec![("approve".into(), json!({"without_proof": true}))])
            })
        })
        .unwrap();
    e.eng.reconcile_all();
    wait_until("the merge", || state(&e, 1).state == TicketState::Done);
    assert!(in_base(&e, "b.txt"));
}

#[test]
fn an_unnamed_script_that_passed_for_the_agent_only_is_returned() {
    let Some((e, a)) = proving() else { return };
    let tried = json!({"kind": "command", "body": "broken"});
    call(&e, &a, "proof_try", tried).unwrap();
    let mut sub = submission("proved", "true");
    let scripts = sub["scripts"].as_array_mut().unwrap();
    scripts.push(json!({"id": "screens", "kind": "command", "body": "broken"}));
    let out = call(&e, &a, "proof_submit", sub).unwrap();
    assert!(out.starts_with("Not stored"), "{out}");
    assert!(out.contains("script `screens` failed"), "{out}");
}

/// The folder of the ticket's one proof run.
fn run_dir(e: &Env) -> std::path::PathBuf {
    let ticket = e.host.worktree_root.join(".proofs").join(P).join("T-1");
    let mut runs = std::fs::read_dir(&ticket).unwrap().flatten();
    runs.next().unwrap().path()
}

/// What `git worktree list` says about the project.
fn worktrees(e: &Env) -> String {
    let out = std::process::Command::new("git")
        .args(["worktree", "list"])
        .current_dir(&e.repo_path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_restart_ends_the_app_and_copies_a_killed_replay_left() {
    let Some(e) = proved_and_merging(Arc::new(Scripts)) else {
        return;
    };
    let run = run_dir(&e);
    let base = run.parent().unwrap().parent().unwrap().join("base-old");
    for copy in [run.join("broken"), base.join("src")] {
        let path = copy.to_str().unwrap().to_string();
        run_git(&e.repo_path, &["worktree", "add", "-q", "--detach", &path]);
    }
    for dir in ["build", "agent/build"] {
        std::fs::create_dir_all(run.join(dir)).unwrap();
    }
    let serve =
        "printf '{\"url\":\"http://127.0.0.1:%s/\"}' $HMUX_PROOF_PORT > $HMUX_PROOF_READY\n\
                 exec python3 -m http.server $HMUX_PROOF_PORT --bind 127.0.0.1";
    let env = proof_env::start(serve, &run.join("build"), &run.join("env"), "").unwrap();
    let (port, waiter) = env.abandon();

    e.eng.reconcile_all();

    wait_until("the app to end", || {
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err()
    });
    waiter.join().unwrap();
    wait_until("the merge", || state(&e, 1).state == TicketState::Done);
    assert!(!worktrees(&e).contains(".proofs"), "{}", worktrees(&e));
    for dir in ["build", "agent", "broken"] {
        assert!(!run.join(dir).exists(), "{dir}");
    }
}

#[test]
fn a_stopped_proof_keeps_no_build() {
    let Some((e, _)) = proving() else { return };
    let agent = run_dir(&e).join("agent");
    std::fs::create_dir_all(agent.join("build")).unwrap();
    e.eng.approve(P, 1).unwrap();
    wait_until("the build to go", || !agent.exists());
}
