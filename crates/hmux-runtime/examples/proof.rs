//! Run Proof's replay from the command line, with hmux's own build, start and
//! stop scripts and no agent:
//!
//! cargo run -p hmux-runtime --example proof -- --repo <dir> --commit <sha> \
//!   --base <sha> --submission <file.json> --out <dir> [--no-tests]
//!
//! `--out` keeps the base build between runs. Playwright is the one in
//! `scripts/proof` (`npm ci` there first).
//!
//! cargo run -p hmux-runtime --example proof -- --board
//!
//! runs the whole board flow on a throwaway repo and data folder: the real
//! engine, runner and browser, with scripted agents.

use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use hmux_runtime::tickets::checks;
use hmux_runtime::tickets::config::BoardConfig;
use hmux_runtime::tickets::git;
use hmux_runtime::tickets::proof_replay::{replay, NodeRunner, ReplayCtx, Submission};

// The engine's tests' stand-in for the app, used by `--board`; it names
// `crate::` paths, given here.
mod acp_runtime {
    pub use hmux_runtime::acp_runtime::*;
}
mod link {
    pub use hmux_runtime::link::*;
}
mod notify {
    pub use hmux_runtime::notify::*;
}
mod tickets {
    pub use crate::fake_host;
    pub use hmux_runtime::tickets::*;
}
#[path = "proof_trial/board.rs"]
mod board;
#[allow(dead_code)]
#[path = "../src/tickets/tests/fake_host.rs"]
pub mod fake_host;

const USAGE: &str = "usage: proof --repo <dir> --commit <sha> --base <sha> \
--submission <file.json> --out <dir> [--no-tests]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--board") => return board::run(&scripts()),
        Some("--board-crash") => return board::crash_child(Path::new(&args[1]), &scripts()),
        _ => {}
    }
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(2);
    }
}

/// hmux's own `scripts/proof`, from where this example was built.
fn scripts() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/proof")
}

/// hmux's own board, as `docs/qa/proof.md` sets it up.
fn own_board() -> BoardConfig {
    BoardConfig {
        proof_build_command: format!("\"{}\"", scripts().join("build.sh").display()),
        proof_start_command: "./start.sh".into(),
        proof_stop_command: "./stop.sh".into(),
        proof_sizes: vec![700, 1000, 1440],
        check_timeout_secs: 1800,
        ..Default::default()
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| -> Result<String, String> {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1).cloned())
            .ok_or_else(|| format!("{name} is missing\n{USAGE}"))
    };
    let repo = PathBuf::from(value("--repo")?);
    let repo = repo.canonicalize().map_err(|e| format!("--repo: {e}"))?;
    let sha = git::rev(&repo, &value("--commit")?).map_err(|e| format!("--commit: {e:#}"))?;
    let base = git::rev(&repo, &value("--base")?).map_err(|e| format!("--base: {e:#}"))?;
    let file = value("--submission")?;
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
    let submission: Submission = serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?;
    let out = PathBuf::from(value("--out")?);
    std::fs::create_dir_all(&out).map_err(|e| format!("--out: {e}"))?;
    let out = out.canonicalize().map_err(|e| format!("--out: {e}"))?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let run_dir = out.join(format!("run-{stamp}"));
    let worktree = run_dir.join("ticket");
    git::add_detached(&repo, &worktree, &sha).map_err(|e| format!("{e:#}"))?;
    let runner = NodeRunner {
        js: scripts(),
        playwright: scripts(),
        browsers: None,
    };
    let cfg = own_board();
    let began = Instant::now();
    let report = replay(
        &ReplayCtx {
            repo: &repo,
            worktree: &worktree,
            subdir: Path::new(""),
            sha: &sha,
            base_sha: &base,
            cfg: &cfg,
            project_dir: &out,
            run_dir: &run_dir,
            check_tests: !args.iter().any(|a| a == "--no-tests"),
            turn: &|what| checks::slot(what, || true),
            runner: &runner,
        },
        &submission,
    );
    git::drop_detached(&repo, &worktree);
    let report = report.map_err(|e| format!("Proof couldn't run: {}", e.0))?;
    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    std::fs::write(run_dir.join("report.json"), &json).map_err(|e| e.to_string())?;
    println!("{json}");
    println!(
        "outcome: {} in {} s; pictures in {}",
        report.outcome.as_str(),
        began.elapsed().as_secs(),
        run_dir.display()
    );
    Ok(())
}
