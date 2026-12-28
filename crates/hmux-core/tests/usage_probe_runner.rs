//! `run_probe` against fake `claude` scripts. Never touches the real `claude`.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hmux_core::usage::UsageSource;
use hmux_core::usage_probe::{run_probe, ProbeConfig, ProbeOutcome};

const FIXTURE: &str = include_str!("fixtures/usage_reply_full.json");

struct Fake {
    dir: tempfile::TempDir,
    bin: PathBuf,
}

impl Fake {
    fn log(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default()
    }
}

/// A fake `claude`: logs argv/env/stdin under the tempdir, then runs `body`
/// (shell) per stdin line, with `$line` set.
fn fake(body: &str) -> Fake {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().display();
    let compact: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    std::fs::write(dir.path().join("reply.json"), compact.to_string()).unwrap();
    let script = format!(
        r#"#!/bin/sh
echo "$@" > {d}/args
env > {d}/env
echo $$ > {d}/pid
REPLY={d}/reply.json
while IFS= read -r line; do
  echo "$line" >> {d}/stdin
  {body}
done
"#
    );
    let bin = dir.path().join("claude");
    std::fs::write(&bin, script).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    Fake { dir, bin }
}

const GOOD: &str = r#"case "$line" in
    *'"request_id":"init1"'*) echo '{"type":"control_response","response":{"subtype":"success","request_id":"init1","response":{}}}';;
    *'"request_id":"u1"'*) printf '{"type":"control_response","response":{"subtype":"success","request_id":"u1","response":%s}}\n' "$(cat "$REPLY")";;
  esac"#;

fn cfg(f: &Fake, cwd: &Path) -> ProbeConfig {
    ProbeConfig {
        claude_bin: f.bin.clone(),
        path_env: "/usr/bin:/bin".into(),
        cwd: cwd.to_path_buf(),
        timeout: Duration::from_secs(5),
    }
}

#[test]
fn probe_returns_parsed_usage() {
    let f = fake(GOOD);
    let out = run_probe(&cfg(&f, f.dir.path()), || 1234).unwrap();
    let ProbeOutcome::Usage(u) = out else {
        panic!("expected usage, got {out:?}")
    };
    assert_eq!(u.seven_day.unwrap().pct, 76.0);
    assert_eq!(u.observed_ms, 1234);
    assert_eq!(u.source, UsageSource::ClaudeCode);
}

/// When its live fetch fails, Claude Code answers `get_usage` with an old
/// reading from its cache, as a success.
#[test]
fn cached_reply_keeps_the_time_it_was_read() {
    let f = fake(GOOD);
    let mut reply: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    reply["rate_limits"]["seven_day_breakdown"]["as_of"] = "2026-11-30T14:00:00.5+00:00".into();
    std::fs::write(f.dir.path().join("reply.json"), reply.to_string()).unwrap();
    let as_of = 1_796_047_200_000;
    let observed = |now: u64| match run_probe(&cfg(&f, f.dir.path()), || now).unwrap() {
        ProbeOutcome::Usage(u) => u.observed_ms,
        out => panic!("expected usage, got {out:?}"),
    };
    assert_eq!(observed(as_of + 30 * 60_000), as_of, "cached");
    assert_eq!(observed(as_of + 5_000), as_of + 5_000, "live");
}

#[test]
fn probe_sends_initialize_then_get_usage_and_never_a_user_message() {
    let f = fake(GOOD);
    run_probe(&cfg(&f, f.dir.path()), || 1).unwrap();
    let lines: Vec<String> = f.log("stdin").lines().map(str::to_string).collect();
    assert_eq!(
        lines,
        vec![
            r#"{"type":"control_request","request_id":"init1","request":{"subtype":"initialize"}}"#,
            r#"{"type":"control_request","request_id":"u1","request":{"subtype":"get_usage","skip_behaviors":true}}"#,
        ]
    );
    assert!(!f.log("stdin").contains(r#""type":"user""#));
}

#[test]
fn argv_matches_recipe() {
    let f = fake(GOOD);
    run_probe(&cfg(&f, f.dir.path()), || 1).unwrap();
    assert_eq!(
        f.log("args").trim(),
        r#"-p --input-format stream-json --output-format stream-json --verbose --strict-mcp-config --settings {"disableAllHooks":true}"#
    );
}

#[test]
fn hmux_env_is_stripped() {
    let f = fake(GOOD);
    std::env::set_var("HMUX_SOCKET", "/should/not/leak");
    std::env::set_var("HMUX_AGENT_ID", "a1");
    run_probe(&cfg(&f, f.dir.path()), || 1).unwrap();
    let env = f.log("env");
    assert!(!env.lines().any(|l| l.starts_with("HMUX_")), "{env}");
    assert!(env.lines().any(|l| l == "PATH=/usr/bin:/bin"), "{env}");
}

#[test]
fn runs_in_the_given_cwd() {
    let f = fake(GOOD);
    let cwd = tempfile::tempdir().unwrap();
    // The script logs `env`, which includes PWD of the spawned shell.
    run_probe(&cfg(&f, cwd.path()), || 1).unwrap();
    let real = std::fs::canonicalize(cwd.path()).unwrap();
    assert!(
        f.log("env")
            .lines()
            .any(|l| l == format!("PWD={}", real.display())
                || l == format!("PWD={}", cwd.path().display())),
        "{}",
        f.log("env")
    );
}

#[test]
fn null_reply_backs_off() {
    let f = fake(
        r#"case "$line" in
    *'"request_id":"u1"'*) echo '{"type":"control_response","response":{"subtype":"success","request_id":"u1","response":{"rate_limits_available":true,"rate_limits":null}}}';;
  esac"#,
    );
    assert_eq!(
        run_probe(&cfg(&f, f.dir.path()), || 1).unwrap(),
        ProbeOutcome::Unavailable
    );
}

#[test]
fn error_reply_429_is_rate_limited() {
    let f = fake(
        r#"case "$line" in
    *'"request_id":"u1"'*) echo '{"type":"control_response","response":{"subtype":"error","request_id":"u1","error":"usage request failed: 429 (retry-after: 90)"}}';;
  esac"#,
    );
    assert_eq!(
        run_probe(&cfg(&f, f.dir.path()), || 1).unwrap(),
        ProbeOutcome::RateLimited {
            retry_after_secs: Some(90)
        }
    );
}

#[test]
fn hung_claude_is_killed_at_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("pid");
    let bin = dir.path().join("claude");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\necho $$ > {}\nexec sleep 60\n",
            pidfile.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cfg = ProbeConfig {
        claude_bin: bin,
        path_env: "/usr/bin:/bin".into(),
        cwd: dir.path().to_path_buf(),
        timeout: Duration::from_secs(1),
    };
    let t = Instant::now();
    assert!(run_probe(&cfg, || 1).is_err());
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    let pid: i32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "child {pid} still alive");
}

#[test]
fn claude_exiting_without_a_reply_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("claude");
    std::fs::write(&bin, "#!/bin/sh\nexit 3\n").unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cfg = ProbeConfig {
        claude_bin: bin,
        path_env: "/usr/bin:/bin".into(),
        cwd: dir.path().to_path_buf(),
        timeout: Duration::from_secs(5),
    };
    assert!(run_probe(&cfg, || 1).is_err());
}

#[test]
fn missing_claude_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = ProbeConfig {
        claude_bin: dir.path().join("no-such-claude"),
        path_env: "/usr/bin:/bin".into(),
        cwd: dir.path().to_path_buf(),
        timeout: Duration::from_secs(1),
    };
    assert!(run_probe(&cfg, || 1).is_err());
}
