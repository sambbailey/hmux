//! The Proof agent's lifecycle and tools, with a fake host and runner.

use super::*;
use crate::tickets::proof_agent::sweep_pictures;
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
fn a_machine_that_cannot_prove_holds_the_ticket() {
    let Some(e) = started(cfg()) else { return };
    *e.host.proof_missing.lock().unwrap() = Some("Proof needs Node".into());
    to_review(&e, 1, "b.txt", "b\n");
    wait_until("the hold", || has_event(&e, 1, "proof_held"));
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
