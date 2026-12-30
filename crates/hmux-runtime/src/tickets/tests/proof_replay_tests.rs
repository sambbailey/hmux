use std::sync::Mutex;

use super::*;
use crate::tickets::proof::ProofOutcome;

fn sh(dir: &Path, cmd: &str) -> String {
    let out = Command::new("/bin/sh")
        .args(["-c", cmd])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{cmd}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

const GIT: &str = "git -c user.name=t -c user.email=t@t";

/// A repo whose ticket worktree changes `one()` and, unless told not to, adds
/// a test for it.
struct Fixture {
    tmp: tempfile::TempDir,
    repo: PathBuf,
    wt: PathBuf,
    base: String,
    sha: String,
}

fn fixture_with(change: &str) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    fs::write(repo.join("app.js"), "function one() {\n  return 0;\n}\n").unwrap();
    fs::write(
        repo.join("t.sh"),
        "echo running t_one\ngrep -q 'return 1' app.js || { echo 'FAIL t_one'; exit 1; }\n",
    )
    .unwrap();
    sh(
        &repo,
        &format!("git init -q -b master && git add . && {GIT} commit -qm base"),
    );
    let base = sh(&repo, "git rev-parse HEAD");
    let wt = tmp.path().join("wt");
    sh(
        &repo,
        &format!("git worktree add -q -b ticket {}", wt.display()),
    );
    sh(
        &wt,
        &format!("{change} && git add . && {GIT} commit -qm change"),
    );
    let sha = sh(&wt, "git rev-parse HEAD");
    Fixture {
        tmp,
        repo,
        wt,
        base,
        sha,
    }
}

fn fixture() -> Fixture {
    fixture_with(
        "printf 'function one() {\\n  return 1;\\n}\\n' > app.js \
         && printf \"test('one', () => {});\\n\" > one.test.js",
    )
}

/// Answers each job from a closure that is told whether it is the base.
struct Fake<F: Fn(bool, &Job) -> JobResult + Send + Sync> {
    answer: F,
    jobs: Mutex<Vec<Job>>,
}

impl<F: Fn(bool, &Job) -> JobResult + Send + Sync> Runner for Fake<F> {
    fn run(&self, job: &Job) -> Result<JobResult, String> {
        self.jobs.lock().unwrap().push(job.clone());
        let base = job.cwd.to_string_lossy().contains("base-");
        Ok((self.answer)(base, job))
    }
}

fn fake<F: Fn(bool, &Job) -> JobResult + Send + Sync>(answer: F) -> Fake<F> {
    Fake {
        answer,
        jobs: Mutex::default(),
    }
}

/// Every script passes on the ticket and fails on the base.
fn red_green(base: bool, job: &Job) -> JobResult {
    JobResult {
        sandbox: true,
        scripts: job
            .scripts
            .iter()
            .map(|s| ScriptResult {
                id: s.id.clone(),
                ok: !base,
                error: base.then(|| "not there".into()),
                ..Default::default()
            })
            .collect(),
        screens: vec![],
    }
}

fn criterion(text: &str, script: &str) -> Criterion {
    Criterion {
        text: text.into(),
        own_reading: false,
        result: CriterionResult::Proved,
        saw: String::new(),
        expected: None,
        script: Some(script.into()),
        keeps: false,
        shots: vec![],
        output: String::new(),
        looked_ms: None,
    }
}

fn a_break() -> Break {
    Break {
        behaviour: "one returns 1".into(),
        patch: "--- a/app.js\n+++ b/app.js\n@@ -1,3 +1,3 @@\n function one() {\n-  return 1;\n+  return 2;\n }\n"
            .into(),
        test_command: "sh t.sh".into(),
        test_name: "t_one".into(),
        fail_line: "FAIL t_one".into(),
    }
}

fn submission() -> Submission {
    Submission {
        criteria: vec![criterion("one returns 1", "s1")],
        scripts: vec![ProofScript {
            id: "s1".into(),
            kind: ScriptKind::Command,
            body: "sh t.sh".into(),
        }],
        breaks: vec![a_break()],
        ..Default::default()
    }
}

fn run_with(
    f: &Fixture,
    cfg: &BoardConfig,
    sub: &Submission,
    runner: &dyn Runner,
) -> Result<ProofReport, CouldNotRun> {
    let proofs = f.tmp.path().join("proofs");
    replay(
        &ReplayCtx {
            repo: &f.repo,
            worktree: &f.wt,
            subdir: Path::new(""),
            sha: &f.sha,
            base_sha: &f.base,
            cfg,
            project_dir: &proofs,
            run_dir: &proofs.join("T-1/1"),
            check_tests: true,
            turn: &|what| checks::slot(what, || true),
            runner,
        },
        sub,
    )
}

fn report(f: &Fixture, sub: &Submission, runner: &dyn Runner) -> ProofReport {
    run_with(f, &BoardConfig::default(), sub, runner).unwrap()
}

fn whats(r: &ProofReport) -> Vec<String> {
    r.findings.iter().map(|f| f.what.clone()).collect()
}

fn tree(dir: &Path) -> String {
    sh(dir, "git status --porcelain && git rev-parse HEAD")
}

#[test]
fn a_good_ticket_is_proved_and_nothing_is_left() {
    let f = fixture();
    let before = tree(&f.wt);
    let r = report(&f, &submission(), &fake(red_green));
    assert_eq!(r.outcome, ProofOutcome::Proved, "{r:?}");
    assert!(r.findings.is_empty(), "{:?}", whats(&r));
    assert_eq!(tree(&f.wt), before);
    let trees = sh(&f.repo, "git worktree list");
    assert_eq!(trees.lines().count(), 2, "{trees}");
}

#[test]
fn a_flaky_script_passes_on_the_second_run() {
    let f = fixture();
    let first = Mutex::new(true);
    let runner = fake(|base, job| {
        let mut r = red_green(base, job);
        if !base && std::mem::replace(&mut *first.lock().unwrap(), false) {
            r.scripts[0].ok = false;
        }
        r
    });
    assert_eq!(
        report(&f, &submission(), &runner).outcome,
        ProofOutcome::Proved
    );
    assert_eq!(runner.jobs.lock().unwrap().len(), 3);
}

#[test]
fn a_script_that_passes_on_both_proves_nothing_unless_it_keeps() {
    let f = fixture();
    let both = fake(|_, job| red_green(false, job));
    let r = report(&f, &submission(), &both);
    assert_eq!(r.outcome, ProofOutcome::Failed);
    assert_eq!(r.criteria[0].saw, PROVES_NOTHING);
    let mut sub = submission();
    sub.criteria[0].keeps = true;
    assert_eq!(report(&f, &sub, &both).outcome, ProofOutcome::Proved);
}

fn hit(size: u32, selector: &str) -> LayoutHit {
    LayoutHit {
        size,
        theme: "light".into(),
        rule: "overflow".into(),
        selector: selector.into(),
        text: "x".into(),
        shot: None,
    }
}

fn used(prop: &str, value: &str) -> Used {
    Used {
        prop: prop.into(),
        value: value.into(),
        selector: "p.a".into(),
    }
}

fn screen(layout: Vec<LayoutHit>, styles: Vec<Used>) -> Vec<Screen> {
    vec![Screen {
        name: "Board".into(),
        script: "s1".into(),
        layout,
        styles: Some(Styles {
            used: styles,
            tokens: vec!["rgb(1, 2, 3)".into(), "13px".into()],
        }),
    }]
}

#[test]
fn layout_problems_the_base_has_are_old() {
    let f = fixture();
    let runner = fake(|base, job| {
        let mut r = red_green(base, job);
        let mut hits = vec![hit(375, "div.old")];
        if !base {
            hits.push(hit(375, "div.new"));
        }
        r.screens = screen(hits, vec![]);
        r
    });
    let r = report(&f, &submission(), &runner);
    assert_eq!(r.outcome, ProofOutcome::Failed);
    let old: Vec<bool> = r.findings.iter().map(|f| f.old).collect();
    assert_eq!(old, [true, false], "{:?}", whats(&r));
    assert!(r.findings[1].what.contains("overflow at 375 px: div.new"));
}

#[test]
fn a_style_value_must_be_a_token_or_on_the_base() {
    let f = fixture();
    let runner = fake(|base, job| {
        let mut r = red_green(base, job);
        let mut values = vec![used("color", "rgb(9, 9, 9)")];
        if !base {
            values.push(used("color", "rgba(1, 2, 3, 0.5)"));
            values.push(used("background-color", "rgb(200, 0, 0)"));
            values.push(used("font-size", "13px"));
            values.push(used("border-radius", "7px"));
        }
        r.screens = screen(vec![], values);
        r
    });
    let got = whats(&report(&f, &submission(), &runner));
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].starts_with("background-color rgb(200, 0, 0)"));
    assert!(got[1].starts_with("border-radius 7px"));
}

#[test]
fn a_new_console_error_and_a_style_issue_are_findings() {
    let f = fixture();
    let runner = fake(|base, job| {
        let mut r = red_green(base, job);
        let port = if base { 1111 } else { 2222 };
        r.scripts[0]
            .console_errors
            .push(format!("http://127.0.0.1:{port}/x missing"));
        if !base {
            r.scripts[0].failed_requests.push("GET /new: 500".into());
        }
        r
    });
    let mut sub = submission();
    sub.style_issues.push(StyleIssue {
        screen: "Board".into(),
        issue: "outline on a resting card".into(),
        rule: "selection by contrast".into(),
    });
    let got = whats(&report(&f, &sub, &runner));
    assert_eq!(
        got,
        [
            "new failed request: GET /new: 500",
            "outline on a resting card (selection by contrast)"
        ]
    );
}

#[test]
fn a_break_must_make_its_test_fail() {
    let f = fixture();
    let runner = fake(red_green);
    type Spoil = fn(&mut Break);
    let cases: [(Spoil, &str); 4] = [
        (
            |b| b.test_command = "echo running t_one".into(),
            "did not fail",
        ),
        (
            |b| b.test_command = "grep -q 'return 1' app.js && echo t_one".into(),
            "a build error doesn't count",
        ),
        (
            |b| b.patch = b.patch.replace("return 1", "return 7"),
            "does not apply",
        ),
        (
            |b| b.patch = b.patch.replace("app.js", "one.test.js"),
            "changes a test",
        ),
    ];
    for (spoil, says) in cases {
        let mut sub = submission();
        spoil(&mut sub.breaks[0]);
        let r = report(&f, &sub, &runner);
        let got = whats(&r);
        assert!(got[0].contains(says), "{says}: {got:?}");
        assert_eq!(r.findings[0].rule, RuleGroup::Tests);
    }
}

#[test]
fn breaks_past_five_and_left_out_ones_are_notes() {
    let f = fixture();
    let mut sub = submission();
    sub.breaks = vec![a_break(); 6];
    sub.breaks_left_out = vec!["the colour".into()];
    let r = report(&f, &sub, &fake(red_green));
    assert_eq!(r.outcome, ProofOutcome::Proved);
    assert_eq!(
        r.notes,
        [
            "Not broken on purpose: the colour",
            "Not broken on purpose: one returns 1"
        ]
    );
}

#[test]
fn a_weakened_test_needs_a_reason_and_a_change_needs_a_test() {
    let f = fixture_with(
        "printf 'function one() {\\n  return 1;\\n}\\n' > app.js && echo 'echo ok' > t.sh \
         && printf \"xit('later', () => {});\\n\" > old.test.js",
    );
    let mut sub = submission();
    sub.breaks = vec![];
    let got = whats(&report(&f, &sub, &fake(red_green)));
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].ends_with("no reason given"));
    assert!(got[1].contains("no test covers"));
    sub.weakened = vec![Reason {
        item: got[0].trim_end_matches(": no reason given").into(),
        reason: "the ticket removes it".into(),
    }];
    assert_eq!(whats(&report(&f, &sub, &fake(red_green))).len(), 1);
}

#[test]
fn docs_alone_are_nothing_to_run() {
    let f = fixture_with("echo hi > README.md");
    let sub = Submission {
        nothing_to_run: Some("only the README changed".into()),
        ..Default::default()
    };
    let runner = fake(red_green);
    let r = report(&f, &sub, &runner);
    assert_eq!(r.outcome, ProofOutcome::NothingToRun);
    assert_eq!(r.reason.as_deref(), Some("only the README changed"));
    assert!(runner.jobs.lock().unwrap().is_empty());
}

/// A stand-in app: the start command serves the folder it runs in.
fn served() -> BoardConfig {
    BoardConfig {
        proof_build_command: "cp app.js $HMUX_PROOF_OUT/".into(),
        proof_start_command: "printf '{\"url\":\"http://127.0.0.1:%s/\"}' $HMUX_PROOF_PORT \
            > $HMUX_PROOF_READY\nexec python3 -m http.server $HMUX_PROOF_PORT --bind 127.0.0.1"
            .into(),
        ..Default::default()
    }
}

#[test]
fn each_version_runs_in_an_app_of_its_own_and_only_the_base_build_stays() {
    let f = fixture();
    let mut sub = submission();
    sub.scripts[0].kind = ScriptKind::Browser;
    let runner = fake(|base, job| {
        assert!(job.url.is_some());
        red_green(base, job)
    });
    let r = run_with(&f, &served(), &sub, &runner).unwrap();
    assert_eq!(r.outcome, ProofOutcome::Proved, "{r:?}");
    let proofs = f.tmp.path().join("proofs");
    let base = proofs.join(format!("base-{}", f.base));
    assert!(base.join("out/app.js").is_file());
    assert!(!base.join("src").exists());
    assert!(!proofs.join("T-1/1/build").exists());
}

#[test]
fn an_app_that_does_not_start_fails_and_a_broken_base_could_not_run() {
    let f = fixture();
    let mut cfg = served();
    cfg.proof_start_command =
        "grep -q 'return 0' app.js && exec sleep 0; echo no port; exit 1".into();
    let mut sub = submission();
    sub.scripts[0].kind = ScriptKind::Browser;
    let r = run_with(&f, &cfg, &sub, &fake(red_green)).unwrap();
    assert_eq!(r.outcome, ProofOutcome::Failed);
    assert_eq!(whats(&r)[0], "The app doesn't start");
    assert!(r.notes[0].contains("no port"));

    cfg = served();
    cfg.proof_build_command = "grep -q 'return 1' app.js && cp app.js $HMUX_PROOF_OUT/".into();
    let err = run_with(&f, &cfg, &sub, &fake(red_green)).unwrap_err();
    assert!(err.0.contains("base version"), "{}", err.0);
}

/// `red_green`, but the script `bad` fails on the ticket too.
fn but_bad_fails(base: bool, job: &Job) -> JobResult {
    let mut r = red_green(base, job);
    for s in r.scripts.iter_mut().filter(|s| s.id == "bad") {
        s.ok = false;
        s.error = Some("no screen".into());
    }
    r
}

fn bad_script() -> ProofScript {
    ProofScript {
        id: "bad".into(),
        kind: ScriptKind::Command,
        body: "sh bad.sh".into(),
    }
}

#[test]
fn a_failing_script_no_criterion_names_stops_a_pass() {
    let f = fixture();
    let mut sub = submission();
    sub.scripts.push(bad_script());
    let r = report(&f, &sub, &fake(but_bad_fails));
    assert_eq!(r.outcome, ProofOutcome::Failed);
    assert!(
        whats(&r)
            .iter()
            .any(|w| w == "script `bad` failed: no screen"),
        "{:?}",
        whats(&r)
    );
}

#[test]
fn a_failing_script_fails_a_criterion_left_to_the_owner() {
    let f = fixture();
    for left in [CriterionResult::NeedsYou, CriterionResult::NeedsMac] {
        let mut sub = submission();
        sub.scripts.push(bad_script());
        sub.criteria.push(Criterion {
            result: left,
            ..criterion("it looks right", "bad")
        });
        let r = report(&f, &sub, &fake(but_bad_fails));
        assert_eq!(r.outcome, ProofOutcome::Failed);
        assert_eq!(r.criteria[1].result, CriterionResult::Failed);
        assert_eq!(r.criteria[1].saw, "no screen");
    }
}

#[test]
fn a_screen_no_script_measured_is_said() {
    let f = fixture();
    let mut sub = submission();
    sub.screens.push(ScreenFor {
        file: "app.js".into(),
        screen: Some("Settings".into()),
        reason: None,
    });
    let r = report(&f, &sub, &fake(red_green));
    let note = "No script measured the screen “Settings”, named for app.js.";
    assert!(r.notes.iter().any(|n| n == note), "{:?}", r.notes);
}

struct NoBrowser;

impl Runner for NoBrowser {
    fn run(&self, _: &Job) -> Result<JobResult, String> {
        Err("no browser".into())
    }
}

#[test]
fn a_run_that_could_not_finish_keeps_no_build() {
    let f = fixture();
    let cfg = BoardConfig {
        proof_build_command: "touch $HMUX_PROOF_OUT/built".into(),
        ..Default::default()
    };
    assert!(run_with(&f, &cfg, &submission(), &NoBrowser).is_err());
    assert!(!f.tmp.path().join("proofs/T-1/1/build").exists());
}
