use std::path::PathBuf;

/// tauri-build validates that every `bundle.externalBin` exists. During a plain
/// `cargo build --workspace` the real sidecar may not have been copied yet
/// (`scripts/copy-hook.sh` does that for `npm run dev/build`), so drop in a
/// harmless placeholder that exits 0. The copy script always overwrites it.
fn ensure_sidecar_placeholder() {
    let triple = std::env::var("TARGET").expect("TARGET set by cargo");
    let ext = if triple.contains("windows") { ".exe" } else { "" };
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("binaries");
    let file = dir.join(format!("agmen-hook-{triple}{ext}"));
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

fn main() {
    ensure_sidecar_placeholder();
    tauri_build::build()
}
