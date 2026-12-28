use std::path::PathBuf;

/// tauri-build validates that every `bundle.externalBin` exists. During a plain
/// `cargo build --workspace` the real sidecar may not have been copied yet
/// (`scripts/copy-hook.sh` does that for `npm run dev/build`), so drop in a
/// harmless placeholder that exits 0. The copy script always overwrites it
/// (`scripts/fetch-acp-adapter.sh` and `scripts/fetch-codex-adapter.sh` for the ACP adapters).
fn ensure_sidecar_placeholder() {
    let triple = std::env::var("TARGET").expect("TARGET set by cargo");
    let ext = if triple.contains("windows") {
        ".exe"
    } else {
        ""
    };
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("binaries");
    // hmux-daemon is bundled on macOS only.
    for name in [
        "hmux-hook",
        "hmux-cli",
        "claude-agent-acp",
        "codex-acp",
        "hmux-voice",
        "hmux-sim",
        "hmux-daemon",
    ] {
        let file = dir.join(format!("{name}-{triple}{ext}"));
        if !file.exists() {
            std::fs::create_dir_all(&dir).expect("create binaries dir");
            std::fs::write(&file, "#!/bin/sh\nexit 0\n").expect("write sidecar placeholder");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
    }
}

/// Expose the short git commit as `HMUX_GIT_SHA` (shown next to the version).
/// A "+" suffix marks a build with uncommitted changes.
fn git_sha() {
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-changed=../.git/logs/HEAD");
    println!("cargo:rerun-if-changed=../.git/index");
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    if let Some(sha) = run(&["rev-parse", "--short", "HEAD"]) {
        let dirty =
            run(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
        println!(
            "cargo:rustc-env=HMUX_GIT_SHA={sha}{}",
            if dirty { "+" } else { "" }
        );
    }
}

fn main() {
    ensure_sidecar_placeholder();
    git_sha();
    tauri_build::build()
}
