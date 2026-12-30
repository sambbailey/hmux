use std::path::PathBuf;

const PLACEHOLDER: &str = "#!/bin/sh\nexit 0\n";

/// tauri-build validates that every `bundle.externalBin` exists. During a plain
/// `cargo build --workspace` the real sidecar may not have been copied yet
/// (`scripts/copy-hook.sh` does that for `npm run dev/build`), so drop in a
/// harmless placeholder that exits 0. The copy script always overwrites it
/// (`scripts/build-acp-adapters.sh` for the ACP adapters).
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
        "hmux-acp",
        "hmux-voice",
        "hmux-sim",
        "hmux-daemon",
    ] {
        let file = dir.join(format!("{name}-{triple}{ext}"));
        if !file.exists() {
            std::fs::create_dir_all(&dir).expect("create binaries dir");
            std::fs::write(&file, PLACEHOLDER).expect("write sidecar placeholder");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
    }
}

/// tauri-build copies every `bundle.externalBin` next to the built programs,
/// over what cargo has just built there: a placeholder would replace the real
/// `hmux-daemon` or `hmux-hook`, which the daemon's tests run. So tauri-build is
/// told of the real sidecars only. Bundling reads the config itself.
fn leave_out_placeholders() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let triple = std::env::var("TARGET").expect("TARGET set by cargo");
    let os = std::env::var("CARGO_CFG_TARGET_OS").expect("set by cargo");
    let ext = if os == "windows" { ".exe" } else { "" };
    let json = |text: &str| serde_json::from_str::<serde_json::Value>(text).expect("valid JSON");
    // As tauri merges them: the platform's file, then TAURI_CONFIG.
    let mut given = std::env::var("TAURI_CONFIG").map_or_else(|_| json("{}"), |v| json(&v));
    let files = ["tauri.conf.json".into(), format!("tauri.{os}.conf.json")]
        .map(|f| std::fs::read_to_string(manifest.join(f)).map(|t| json(&t)));
    let listed = std::iter::once(&given)
        .chain(files.iter().rev().filter_map(|f| f.as_ref().ok()))
        .find_map(|c| c.pointer("/bundle/externalBin")?.as_array().cloned())
        .unwrap_or_default();
    let real: Vec<_> = listed
        .iter()
        .filter(|name| {
            let file = format!("{}-{triple}{ext}", name.as_str().unwrap_or_default());
            println!("cargo:rerun-if-changed={file}");
            std::fs::read(manifest.join(file)).is_ok_and(|b| b != PLACEHOLDER.as_bytes())
        })
        .cloned()
        .collect();
    if real.len() < listed.len() {
        given["bundle"]["externalBin"] = real.into();
        std::env::set_var("TAURI_CONFIG", given.to_string());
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
    leave_out_placeholders();
    git_sha();
    tauri_build::build()
}
