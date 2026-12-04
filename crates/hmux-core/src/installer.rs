//! Installs hmux hooks into Claude Code's user settings
//! (`~/.claude/settings.json`), merged non-destructively with a backup.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context};
use serde_json::{json, Map, Value};

pub const HOOK_EVENTS: [&str; 10] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PermissionRequest",
    "Notification",
    "Stop",
    "SessionEnd",
    "SubagentStart",
    "SubagentStop",
];

/// File names of the hook binary, current first; our commands invoke a path
/// ending in one of them. `mavvy-hook` and `agmen-hook` are the pre-rename
/// names: entries Mavvy or Agmen wrote are recognised as ours so an install
/// replaces them, not duplicates.
const HOOK_BIN_NAMES: [&str; 3] = ["hmux-hook", "mavvy-hook", "agmen-hook"];

/// Add hmux's hook entry for every event in [`HOOK_EVENTS`] to a Claude Code
/// settings file. Existing hmux entries are removed first (handles a moved
/// binary); every other key and entry is preserved in order. Returns whether
/// the file changed. A missing file is created; invalid JSON is an error and
/// the file is left untouched. An existing file is backed up before change.
pub fn install_hooks(settings: &Path, hook_bin: &Path) -> anyhow::Result<bool> {
    let current = load(settings)?;
    let mut root = current.clone().unwrap_or_else(|| Value::Object(Map::new()));
    let hooks = hooks_obj(&mut root, settings)?;
    for ev in HOOK_EVENTS {
        let slot = hooks
            .entry(ev.to_string())
            .or_insert_with(|| Value::Array(vec![]));
        let arr = slot
            .as_array_mut()
            .ok_or_else(|| anyhow!("{}: hooks.{ev} is not an array", settings.display()))?;
        strip_ours(arr);
        arr.push(our_entry(hook_bin, ev));
    }
    store(settings, current.as_ref(), &root)
}

/// Remove every hmux entry. Event arrays left empty by the removal are
/// dropped, as is a `hooks` object left empty by it. Missing file → `Ok(false)`.
pub fn uninstall_hooks(settings: &Path) -> anyhow::Result<bool> {
    let Some(current) = load(settings)? else {
        return Ok(false);
    };
    if current.get("hooks").is_none() {
        return Ok(false);
    }
    let mut root = current.clone();
    let hooks = hooks_obj(&mut root, settings)?;
    let was_empty = hooks.is_empty();
    let mut emptied = vec![];
    for (ev, slot) in hooks.iter_mut() {
        if let Some(arr) = slot.as_array_mut() {
            let before = arr.len();
            strip_ours(arr);
            if arr.is_empty() && before > 0 {
                emptied.push(ev.clone());
            }
        }
    }
    for ev in emptied {
        hooks.shift_remove(&ev);
    }
    if hooks.is_empty() && !was_empty {
        root.as_object_mut()
            .expect("load() guarantees an object")
            .shift_remove("hooks");
    }
    store(settings, Some(&current), &root)
}

/// True iff every event in [`HOOK_EVENTS`] has exactly one hmux entry and it
/// is the exact entry `install_hooks(settings, hook_bin)` would write.
/// Missing file → `Ok(false)`.
pub fn hooks_installed(settings: &Path, hook_bin: &Path) -> anyhow::Result<bool> {
    let Some(root) = load(settings)? else {
        return Ok(false);
    };
    let Some(hooks) = root.get("hooks").and_then(Value::as_object) else {
        return Ok(false);
    };
    Ok(HOOK_EVENTS.iter().all(|ev| {
        let ours: Vec<&Value> = hooks
            .get(*ev)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter(|e| is_ours(e)).collect())
            .unwrap_or_default();
        ours.len() == 1 && *ours[0] == our_entry(hook_bin, ev)
    }))
}

/// `test -x '<bin>' && '<bin>' <Event>; exit 0` — a no-op (exit 0) if the
/// binary later disappears, so a removed app never breaks Claude Code.
fn hook_command(hook_bin: &Path, event: &str) -> String {
    let q = sh_quote(&hook_bin.to_string_lossy());
    format!("test -x {q} && {q} {event}; exit 0")
}

/// POSIX single-quote a string.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn our_entry(hook_bin: &Path, event: &str) -> Value {
    json!({
        "hooks": [{
            "type": "command",
            "command": hook_command(hook_bin, event),
            "timeout": 5
        }]
    })
}

/// Parse one POSIX single-quoted word (`'...'` with `'\''` escapes) at the
/// start of `s`; returns the unquoted text and the remainder.
fn parse_sq(s: &str) -> Option<(String, &str)> {
    let mut rest = s.strip_prefix('\'')?;
    let mut out = String::new();
    loop {
        let end = rest.find('\'')?;
        out.push_str(&rest[..end]);
        rest = &rest[end + 1..];
        match rest.strip_prefix("\\''") {
            Some(r) => {
                out.push('\'');
                rest = r;
            }
            None => return Some((out, rest)),
        }
    }
}

/// True iff `cmd` is exactly a command [`hook_command`] writes:
/// `test -x '<.../hmux-hook>' && '<same>' <Event>; exit 0` (or the
/// pre-rename `mavvy-hook` / `agmen-hook`).
fn is_our_command(cmd: &str) -> bool {
    let Some(rest) = cmd.strip_prefix("test -x ") else {
        return false;
    };
    let Some((bin, rest)) = parse_sq(rest) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix(" && ") else {
        return false;
    };
    let Some((bin2, rest)) = parse_sq(rest) else {
        return false;
    };
    let Some(event) = rest
        .strip_prefix(' ')
        .and_then(|r| r.strip_suffix("; exit 0"))
    else {
        return false;
    };
    bin == bin2
        && Path::new(&bin)
            .file_name()
            .is_some_and(|n| HOOK_BIN_NAMES.iter().any(|b| n == *b))
        && HOOK_EVENTS.contains(&event)
}

fn is_our_hook(h: &Value) -> bool {
    h.get("command")
        .and_then(Value::as_str)
        .is_some_and(is_our_command)
}

/// An entry is ours iff any of its commands is one hmux wrote.
fn is_ours(entry: &Value) -> bool {
    entry
        .get("hooks")
        .and_then(Value::as_array)
        .is_some_and(|hs| hs.iter().any(is_our_hook))
}

/// Remove hmux's commands from every entry; an entry left with no commands
/// by that removal is dropped. Foreign commands sharing an entry stay.
fn strip_ours(arr: &mut Vec<Value>) {
    arr.retain_mut(|e| {
        if !is_ours(e) {
            return true;
        }
        let hs = e
            .get_mut("hooks")
            .and_then(Value::as_array_mut)
            .expect("is_ours checked hooks array");
        hs.retain(|h| !is_our_hook(h));
        !hs.is_empty()
    });
}

/// Parse the settings file. Missing → `None`. Invalid JSON / non-object → error.
fn load(settings: &Path) -> anyhow::Result<Option<Value>> {
    let text = match std::fs::read_to_string(settings) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", settings.display())),
    };
    let v: Value = serde_json::from_str(&text)
        .with_context(|| format!("{} is not valid JSON", settings.display()))?;
    if !v.is_object() {
        bail!("{}: top level is not a JSON object", settings.display());
    }
    Ok(Some(v))
}

/// The `hooks` object of `root` (created if absent). Non-object → error.
fn hooks_obj<'a>(
    root: &'a mut Value,
    settings: &Path,
) -> anyhow::Result<&'a mut Map<String, Value>> {
    root.as_object_mut()
        .expect("load() guarantees an object")
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| anyhow!("{}: \"hooks\" is not an object", settings.display()))
}

/// Copy `target` to a new `<settings>.hmux-bak-<ms>[-<n>]`, never
/// overwriting an existing backup (two installs in the same millisecond
/// would otherwise replace the pre-hmux original with an intermediate).
fn write_backup(settings: &Path, target: &Path, ms: u128) -> anyhow::Result<std::path::PathBuf> {
    use std::io::Write;
    let data = std::fs::read(target).with_context(|| format!("reading {}", target.display()))?;
    for n in 0u32.. {
        let mut name = settings.file_name().unwrap_or_default().to_os_string();
        if n == 0 {
            name.push(format!(".hmux-bak-{ms}"));
        } else {
            name.push(format!(".hmux-bak-{ms}-{n}"));
        }
        let backup = settings.with_file_name(name);
        let mut f = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("backing up to {}", backup.display())),
        };
        if let Ok(meta) = std::fs::metadata(target) {
            let _ = f.set_permissions(meta.permissions());
        }
        f.write_all(&data)
            .with_context(|| format!("backing up to {}", backup.display()))?;
        return Ok(backup);
    }
    unreachable!("u32 backup suffixes exhausted")
}

/// Write `new` if it differs from `old`: back up an existing file first, then
/// replace atomically (following a symlinked settings file to its target).
fn store(settings: &Path, old: Option<&Value>, new: &Value) -> anyhow::Result<bool> {
    if old == Some(new) {
        return Ok(false);
    }
    let mut text = serde_json::to_string_pretty(new)?;
    text.push('\n');
    let target = if old.is_some() {
        let target = std::fs::canonicalize(settings)
            .with_context(|| format!("resolving {}", settings.display()))?;
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        write_backup(settings, &target, ms)?;
        target
    } else {
        if let Some(parent) = settings.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        settings.to_path_buf()
    };
    let mut tmp_name = target.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(format!(".hmux-tmp-{}", std::process::id()));
    let tmp = target.with_file_name(tmp_name);
    std::fs::write(&tmp, &text).with_context(|| format!("writing {}", tmp.display()))?;
    if let Ok(meta) = std::fs::metadata(&target) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    std::fs::rename(&tmp, &target).with_context(|| format!("replacing {}", target.display()))?;
    Ok(true)
}

// ---------------------------------------------------------------------------
// statusLine
// ---------------------------------------------------------------------------

/// Argument that makes the hook binary print the statusline.
pub const STATUSLINE_ARG: &str = "statusline";
/// How often (seconds) Claude Code re-runs our statusline when idle, so the
/// plan usage stays fresh.
pub const STATUSLINE_REFRESH_SECS: u64 = 60;

/// `'<hook_bin>' statusline`.
fn statusline_command(hook_bin: &Path) -> String {
    format!("{} {STATUSLINE_ARG}", sh_quote(&hook_bin.to_string_lossy()))
}

fn our_statusline(hook_bin: &Path) -> Value {
    json!({
        "type": "command",
        "command": statusline_command(hook_bin),
        "refreshInterval": STATUSLINE_REFRESH_SECS
    })
}

/// True iff a `statusLine` value is one hmux (or Mavvy/Agmen before the
/// rename) wrote: its command names the hook binary and ends in
/// ` statusline`, wherever the binary lives.
pub fn is_our_statusline(v: &Value) -> bool {
    let Some(cmd) = v.get("command").and_then(Value::as_str) else {
        return false;
    };
    let cmd = cmd.trim_end();
    let Some(head) = cmd.strip_suffix(STATUSLINE_ARG) else {
        return false;
    };
    let Some(head) = head.strip_suffix(' ') else {
        return false;
    };
    let head = head.trim_end().trim_end_matches(['\'', '"']);
    HOOK_BIN_NAMES
        .iter()
        .any(|b| head.ends_with(&format!("/{b}")) || head == *b)
}

/// The statusLine state, for the Settings UI and startup repair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatuslineStatus {
    /// `statusLine` is exactly what [`install_statusline`] writes for this binary.
    pub installed: bool,
    /// `statusLine` is ours, maybe for another binary path (moved/updated app).
    pub ours: bool,
    /// The user's previous statusLine is saved in the backup file.
    pub has_backup: bool,
}

/// Inspect `settings` (and the backup file). Missing settings → nothing installed.
pub fn statusline_status(
    settings: &Path,
    hook_bin: &Path,
    backup: &Path,
) -> anyhow::Result<StatuslineStatus> {
    let current = load(settings)?.and_then(|v| v.get("statusLine").cloned());
    Ok(StatuslineStatus {
        installed: current.as_ref() == Some(&our_statusline(hook_bin)),
        ours: current.as_ref().is_some_and(is_our_statusline),
        has_backup: backup.exists(),
    })
}

/// Make hmux's statusline Claude Code's `statusLine`. A foreign statusLine
/// already there is saved verbatim to `backup` first (only when no backup
/// exists yet, so a reinstall never overwrites the user's original). Ours
/// at another path is simply replaced. Every other key keeps its place.
/// Returns whether the settings file changed.
pub fn install_statusline(settings: &Path, hook_bin: &Path, backup: &Path) -> anyhow::Result<bool> {
    let current = load(settings)?;
    let mut root = current.clone().unwrap_or_else(|| Value::Object(Map::new()));
    let obj = root.as_object_mut().expect("load() guarantees an object");
    if let Some(existing) = obj.get("statusLine") {
        if !is_our_statusline(existing) && !backup.exists() {
            save_statusline_backup(backup, existing)?;
        }
    }
    // Replacing an existing key keeps its position (preserve_order).
    obj.insert("statusLine".into(), our_statusline(hook_bin));
    store(settings, current.as_ref(), &root)
}

/// Undo [`install_statusline`]: put back the saved statusLine exactly (or
/// remove the key when there was none) and delete the backup. If the
/// current statusLine is not ours (the user changed it since), it is left
/// alone and the stale backup is discarded. Returns whether the settings
/// file changed.
pub fn uninstall_statusline(settings: &Path, backup: &Path) -> anyhow::Result<bool> {
    let saved = load_statusline_backup(backup)?;
    let Some(current) = load(settings)? else {
        remove_backup(backup)?;
        return Ok(false);
    };
    let ours = current.get("statusLine").is_some_and(is_our_statusline);
    if !ours {
        remove_backup(backup)?;
        return Ok(false);
    }
    let mut root = current.clone();
    let obj = root.as_object_mut().expect("load() guarantees an object");
    match saved {
        Some(v) => {
            obj.insert("statusLine".into(), v);
        }
        None => {
            obj.shift_remove("statusLine");
        }
    }
    let changed = store(settings, Some(&current), &root)?;
    remove_backup(backup)?;
    Ok(changed)
}

/// Backup file shape: `{"statusLine": <the user's value, verbatim>}`.
fn save_statusline_backup(backup: &Path, v: &Value) -> anyhow::Result<()> {
    if let Some(dir) = backup.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mut text = serde_json::to_string_pretty(&json!({ "statusLine": v }))?;
    text.push('\n');
    let mut tmp = backup.as_os_str().to_owned();
    tmp.push(format!(".hmux-tmp-{}", std::process::id()));
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, backup).with_context(|| format!("replacing {}", backup.display()))?;
    Ok(())
}

/// The saved statusLine; `None` when there is no backup. A corrupt backup is
/// an error (never silently drop the user's statusline).
fn load_statusline_backup(backup: &Path) -> anyhow::Result<Option<Value>> {
    let text = match std::fs::read_to_string(backup) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", backup.display())),
    };
    let v: Value = serde_json::from_str(&text)
        .with_context(|| format!("{} is not valid JSON", backup.display()))?;
    v.get("statusLine")
        .cloned()
        .map(Some)
        .ok_or_else(|| anyhow!("{}: no \"statusLine\" saved", backup.display()))
}

fn remove_backup(backup: &Path) -> anyhow::Result<()> {
    match std::fs::remove_file(backup) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("removing {}", backup.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::path::PathBuf;

    const BIN: &str = "/Applications/hmux.app/Contents/MacOS/hmux-hook";

    fn read(p: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    fn expected_cmd(bin: &str, ev: &str) -> String {
        format!("test -x '{bin}' && '{bin}' {ev}; exit 0")
    }

    /// The owner's existing shape: caveman node hooks + other top-level keys.
    fn owner_fixture() -> Value {
        json!({
            "model": "opus",
            "env": {"FOO": "bar"},
            "hooks": {
                "SessionStart": [
                    {"hooks": [{"type": "command", "command": "node ~/.claude/hooks/caveman-start.js"}]}
                ],
                "UserPromptSubmit": [
                    {"matcher": "", "hooks": [{"type": "command", "command": "node ~/.claude/hooks/caveman-prompt.js", "timeout": 10}]}
                ]
            },
            "statusLine": {"type": "command", "command": "echo hi"}
        })
    }

    #[test]
    fn hook_events_include_the_subagent_events() {
        assert!(HOOK_EVENTS.contains(&"SubagentStart") && HOOK_EVENTS.contains(&"SubagentStop"));
    }

    fn write_json(p: &Path, v: &Value) {
        std::fs::write(p, serde_json::to_string_pretty(v).unwrap()).unwrap();
    }

    fn ours_per_event(v: &Value) -> Vec<(String, usize)> {
        HOOK_EVENTS
            .iter()
            .map(|ev| {
                let n = v["hooks"][*ev]
                    .as_array()
                    .map(|a| a.iter().filter(|e| is_ours(e)).count())
                    .unwrap_or(0);
                (ev.to_string(), n)
            })
            .collect()
    }

    fn backups(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("settings.json.hmux-bak-")
            })
            .collect()
    }

    #[test]
    fn foreign_command_sharing_entry_survives() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.json");
        write_json(
            &p,
            &json!({"hooks": {"Stop": [{"hooks": [
                {"type": "command", "command": "echo hi"},
                {"type": "command", "command": expected_cmd("/x/hmux-hook", "Stop")}
            ]}]}}),
        );
        install_hooks(&p, Path::new(BIN)).unwrap();
        let v = read(&p);
        let cmds: Vec<&str> = v["hooks"]["Stop"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|e| e["hooks"].as_array().unwrap())
            .map(|h| h["command"].as_str().unwrap())
            .collect();
        assert_eq!(cmds, vec!["echo hi".to_string(), expected_cmd(BIN, "Stop")]);
        assert!(hooks_installed(&p, Path::new(BIN)).unwrap());
        uninstall_hooks(&p).unwrap();
        assert_eq!(
            read(&p),
            json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "echo hi"}]}]}})
        );
    }

    #[test]
    fn our_command_recognised_with_quoted_path() {
        let bin = Path::new("/Users/o'brien/hmux.app/Contents/MacOS/hmux-hook");
        assert!(is_our_command(&hook_command(bin, "Stop")));
        assert!(!is_our_command("/x/hmux-hook Stop"));
        assert!(!is_our_command(&hook_command(
            Path::new("/x/other"),
            "Stop"
        )));
    }

    #[test]
    fn command_merely_mentioning_marker_is_not_ours() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.json");
        let foreign = json!({"hooks": {"Stop": [{"hooks": [
            {"type": "command", "command": "cat ~/notes/hmux-hook-todo.txt"}
        ]}]}});
        write_json(&p, &foreign);
        install_hooks(&p, Path::new(BIN)).unwrap();
        assert_eq!(read(&p)["hooks"]["Stop"][0], foreign["hooks"]["Stop"][0]);
        uninstall_hooks(&p).unwrap();
        assert_eq!(read(&p), foreign);
    }

    #[test]
    fn rapid_installs_keep_every_backup() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.json");
        write_json(&p, &json!({"orig": 1}));
        for i in 0..6 {
            install_hooks(&p, Path::new(&format!("/b{i}/hmux-hook"))).unwrap();
        }
        let b = backups(d.path());
        assert_eq!(b.len(), 6, "{b:?}");
        assert!(
            b.iter().any(|f| read(f) == json!({"orig": 1})),
            "original settings lost"
        );
    }

    #[test]
    fn install_into_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path().join("sub").join("settings.json");
        assert!(install_hooks(&s, Path::new(BIN)).unwrap());
        let v = read(&s);
        let obj = v.as_object().unwrap();
        assert_eq!(obj.keys().collect::<Vec<_>>(), vec!["hooks"]);
        for ev in HOOK_EVENTS {
            assert_eq!(
                v["hooks"][ev],
                json!([{"hooks": [{"type": "command", "command": expected_cmd(BIN, ev), "timeout": 5}]}]),
                "{ev}"
            );
        }
        // Pretty-printed, 2-space indent.
        let text = std::fs::read_to_string(&s).unwrap();
        assert!(text.starts_with("{\n  \"hooks\": {"), "{text}");
        assert!(backups(s.parent().unwrap()).is_empty());
    }

    #[test]
    fn install_preserves_foreign_hooks() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path().join("settings.json");
        let before = owner_fixture();
        write_json(&s, &before);
        assert!(install_hooks(&s, Path::new(BIN)).unwrap());
        let v = read(&s);
        assert_eq!(v["model"], before["model"]);
        assert_eq!(v["env"], before["env"]);
        assert_eq!(v["statusLine"], before["statusLine"]);
        // Top-level key order preserved.
        let keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, vec!["model", "env", "hooks", "statusLine"]);
        // Foreign entries first and untouched, ours appended.
        for ev in ["SessionStart", "UserPromptSubmit"] {
            let arr = v["hooks"][ev].as_array().unwrap();
            assert_eq!(arr.len(), 2, "{ev}");
            assert_eq!(arr[0], before["hooks"][ev][0], "{ev}");
            assert!(is_ours(&arr[1]), "{ev}");
        }
        assert!(ours_per_event(&v).iter().all(|(_, n)| *n == 1));
    }

    #[test]
    fn install_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path().join("settings.json");
        write_json(&s, &owner_fixture());
        assert!(install_hooks(&s, Path::new(BIN)).unwrap());
        let first = std::fs::read_to_string(&s).unwrap();
        let nb = backups(dir.path()).len();
        assert!(!install_hooks(&s, Path::new(BIN)).unwrap());
        assert_eq!(std::fs::read_to_string(&s).unwrap(), first);
        assert_eq!(backups(dir.path()).len(), nb, "no backup when unchanged");
        assert!(ours_per_event(&read(&s)).iter().all(|(_, n)| *n == 1));
    }

    const AGMEN_BIN: &str = "/Applications/Agmen.app/Contents/MacOS/agmen-hook";
    const MAVVY_BIN: &str = "/Applications/Mavvy.app/Contents/MacOS/mavvy-hook";

    /// Settings with hook entries a pre-rename app wrote (one per event per
    /// `bins` path) next to the owner's own hooks.
    fn legacy_fixture(bins: &[&str]) -> Value {
        let mut v = owner_fixture();
        for old in bins {
            for ev in HOOK_EVENTS {
                let arr = v["hooks"]
                    .as_object_mut()
                    .unwrap()
                    .entry(ev)
                    .or_insert_with(|| json!([]));
                arr.as_array_mut().unwrap().push(json!({
                    "hooks": [{"type": "command", "command": expected_cmd(old, ev), "timeout": 5}]
                }));
            }
        }
        v
    }

    /// Settings as Agmen left them: its hook entries (old bundle path,
    /// `agmen-hook`) next to the owner's own hooks.
    fn agmen_fixture() -> (Value, &'static str) {
        (legacy_fixture(&[AGMEN_BIN]), AGMEN_BIN)
    }

    #[test]
    fn install_replaces_legacy_agmen_entries() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path().join("settings.json");
        let (fixture, old) = agmen_fixture();
        write_json(&s, &fixture);
        assert_eq!(
            ours_per_event(&read(&s))
                .iter()
                .map(|(_, n)| n)
                .sum::<usize>(),
            HOOK_EVENTS.len()
        );
        assert!(!hooks_installed(&s, Path::new(BIN)).unwrap());

        assert!(install_hooks(&s, Path::new(BIN)).unwrap());
        let v = read(&s);
        let text = serde_json::to_string(&v).unwrap();
        assert!(
            !text.contains("agmen-hook"),
            "legacy entry left behind: {text}"
        );
        assert!(!text.contains(old), "{text}");
        assert!(ours_per_event(&v).iter().all(|(_, n)| *n == 1), "{v}");
        assert!(hooks_installed(&s, Path::new(BIN)).unwrap());
        // The owner's hooks and other keys survive, in place.
        assert_eq!(
            v["hooks"]["SessionStart"][0],
            owner_fixture()["hooks"]["SessionStart"][0]
        );
        assert_eq!(
            v["hooks"]["UserPromptSubmit"][0],
            owner_fixture()["hooks"]["UserPromptSubmit"][0]
        );
        assert_eq!(v["model"], "opus");
        assert_eq!(v["statusLine"], owner_fixture()["statusLine"]);
        // Idempotent afterwards.
        assert!(!install_hooks(&s, Path::new(BIN)).unwrap());
    }

    #[test]
    fn uninstall_removes_legacy_agmen_entries() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path().join("settings.json");
        write_json(&s, &agmen_fixture().0);
        assert!(uninstall_hooks(&s).unwrap());
        assert_eq!(read(&s), owner_fixture());
    }

    /// Settings carrying both Agmen's and Mavvy's entries (and, for Mavvy,
    /// as Mavvy alone left them): an install leaves exactly one hmux entry
    /// per event and no legacy ones.
    #[test]
    fn install_replaces_legacy_agmen_and_mavvy_entries() {
        for bins in [&[AGMEN_BIN, MAVVY_BIN][..], &[MAVVY_BIN][..]] {
            let dir = tempfile::tempdir().unwrap();
            let s = dir.path().join("settings.json");
            write_json(&s, &legacy_fixture(bins));
            assert_eq!(
                ours_per_event(&read(&s))
                    .iter()
                    .map(|(_, n)| n)
                    .sum::<usize>(),
                HOOK_EVENTS.len() * bins.len()
            );
            assert!(!hooks_installed(&s, Path::new(BIN)).unwrap());

            assert!(install_hooks(&s, Path::new(BIN)).unwrap());
            let v = read(&s);
            let text = serde_json::to_string(&v).unwrap();
            for legacy in ["agmen-hook", "mavvy-hook", AGMEN_BIN, MAVVY_BIN] {
                assert!(!text.contains(legacy), "{legacy} left behind: {text}");
            }
            let per = ours_per_event(&v);
            assert_eq!(per.len(), HOOK_EVENTS.len(), "{v}");
            assert!(per.iter().all(|(_, n)| *n == 1), "{v}");
            assert!(hooks_installed(&s, Path::new(BIN)).unwrap());
            assert_eq!(
                v["hooks"]["SessionStart"][0],
                owner_fixture()["hooks"]["SessionStart"][0]
            );
            assert_eq!(
                v["hooks"]["UserPromptSubmit"][0],
                owner_fixture()["hooks"]["UserPromptSubmit"][0]
            );
            assert_eq!(v["model"], "opus");
            assert!(!install_hooks(&s, Path::new(BIN)).unwrap());
        }
    }

    #[test]
    fn uninstall_removes_legacy_mavvy_entries() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path().join("settings.json");
        write_json(&s, &legacy_fixture(&[AGMEN_BIN, MAVVY_BIN]));
        assert!(uninstall_hooks(&s).unwrap());
        assert_eq!(read(&s), owner_fixture());
    }

    #[test]
    fn foreign_mavvy_named_tool_is_not_ours() {
        assert!(!is_our_command("mavvy-hook Stop"));
        assert!(!is_our_command(
            "test -x '/x/mavvy-hooks' && '/x/mavvy-hooks' Stop; exit 0"
        ));
        assert!(is_our_command(&expected_cmd("/x/mavvy-hook", "Stop")));
    }

    #[test]
    fn foreign_agmen_named_tool_is_not_ours() {
        // Only the exact command shape counts, whatever the binary name.
        assert!(!is_our_command("agmen-hook Stop"));
        assert!(!is_our_command(
            "test -x '/x/agmen-hooks' && '/x/agmen-hooks' Stop; exit 0"
        ));
        assert!(is_our_command(&expected_cmd("/x/agmen-hook", "Stop")));
    }

    #[test]
    fn install_replaces_moved_binary() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path().join("settings.json");
        write_json(&s, &owner_fixture());
        install_hooks(&s, Path::new("/old/place/hmux-hook")).unwrap();
        assert!(install_hooks(&s, Path::new(BIN)).unwrap());
        let v = read(&s);
        let text = serde_json::to_string(&v).unwrap();
        assert!(!text.contains("/old/place"), "{text}");
        assert!(ours_per_event(&v).iter().all(|(_, n)| *n == 1));
        assert!(hooks_installed(&s, Path::new(BIN)).unwrap());
        assert!(!hooks_installed(&s, Path::new("/old/place/hmux-hook")).unwrap());
    }

    #[test]
    fn install_writes_backup() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path().join("settings.json");
        write_json(&s, &owner_fixture());
        let original = std::fs::read_to_string(&s).unwrap();
        install_hooks(&s, Path::new(BIN)).unwrap();
        let b = backups(dir.path());
        assert_eq!(b.len(), 1);
        assert_eq!(std::fs::read_to_string(&b[0]).unwrap(), original);
        let suffix = b[0]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .trim_start_matches("settings.json.hmux-bak-")
            .to_string();
        assert!(suffix.parse::<u64>().is_ok(), "{suffix}");
    }

    #[test]
    fn install_rejects_invalid_json() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path().join("settings.json");
        std::fs::write(&s, "{ not json").unwrap();
        assert!(install_hooks(&s, Path::new(BIN)).is_err());
        assert_eq!(std::fs::read_to_string(&s).unwrap(), "{ not json");
        assert!(backups(dir.path()).is_empty());
        // Valid JSON but not an object, or hooks not an object -> also refused.
        std::fs::write(&s, "[1]").unwrap();
        assert!(install_hooks(&s, Path::new(BIN)).is_err());
        std::fs::write(&s, r#"{"hooks": 3}"#).unwrap();
        assert!(install_hooks(&s, Path::new(BIN)).is_err());
        assert_eq!(std::fs::read_to_string(&s).unwrap(), r#"{"hooks": 3}"#);
        assert!(backups(dir.path()).is_empty());
    }

    #[test]
    fn uninstall_removes_only_ours() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path().join("settings.json");
        let before = owner_fixture();
        write_json(&s, &before);
        install_hooks(&s, Path::new(BIN)).unwrap();
        assert!(uninstall_hooks(&s).unwrap());
        assert_eq!(read(&s), before);
        assert!(!uninstall_hooks(&s).unwrap());
        let missing = dir.path().join("nope.json");
        assert!(!uninstall_hooks(&missing).unwrap());
        assert!(!missing.exists());
    }

    #[test]
    fn hooks_installed_true_after_install() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path().join("settings.json");
        assert!(!hooks_installed(&s, Path::new(BIN)).unwrap());
        write_json(&s, &owner_fixture());
        assert!(!hooks_installed(&s, Path::new(BIN)).unwrap());
        install_hooks(&s, Path::new(BIN)).unwrap();
        assert!(hooks_installed(&s, Path::new(BIN)).unwrap());
        uninstall_hooks(&s).unwrap();
        assert!(!hooks_installed(&s, Path::new(BIN)).unwrap());
    }

    #[test]
    fn command_quotes_paths_with_single_quotes() {
        let c = hook_command(Path::new("/x/it's/hmux-hook"), "Stop");
        assert_eq!(
            c,
            r#"test -x '/x/it'\''s/hmux-hook' && '/x/it'\''s/hmux-hook' Stop; exit 0"#
        );
    }

    #[cfg(unix)]
    #[test]
    fn install_follows_symlinked_settings() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles-settings.json");
        write_json(&real, &owner_fixture());
        let s = dir.path().join("settings.json");
        std::os::unix::fs::symlink(&real, &s).unwrap();
        install_hooks(&s, Path::new(BIN)).unwrap();
        assert!(std::fs::symlink_metadata(&s)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(hooks_installed(&real, Path::new(BIN)).unwrap());
    }

    // ----- statusLine -----

    fn sl_paths() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let s = d.path().join("settings.json");
        let b = d.path().join("data").join("statusline-backup.json");
        (d, s, b)
    }

    fn ours_sl(bin: &str) -> Value {
        json!({"type": "command", "command": format!("'{bin}' statusline"), "refreshInterval": 60})
    }

    #[test]
    fn statusline_install_backs_up_foreign_and_uninstall_restores_exactly() {
        let (_d, s, b) = sl_paths();
        let before = owner_fixture(); // statusLine: echo hi, after hooks
        write_json(&s, &before);
        let status = statusline_status(&s, Path::new(BIN), &b).unwrap();
        assert_eq!(
            status,
            StatuslineStatus {
                installed: false,
                ours: false,
                has_backup: false
            }
        );

        assert!(install_statusline(&s, Path::new(BIN), &b).unwrap());
        let v = read(&s);
        assert_eq!(v["statusLine"], ours_sl(BIN));
        let keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            vec!["model", "env", "hooks", "statusLine"],
            "key order kept"
        );
        assert_eq!(v["hooks"], before["hooks"]);
        assert_eq!(read(&b), json!({"statusLine": before["statusLine"]}));
        let status = statusline_status(&s, Path::new(BIN), &b).unwrap();
        assert_eq!(
            status,
            StatuslineStatus {
                installed: true,
                ours: true,
                has_backup: true
            }
        );

        assert!(uninstall_statusline(&s, &b).unwrap());
        assert_eq!(read(&s), before);
        let keys: Vec<_> = read(&s).as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, vec!["model", "env", "hooks", "statusLine"]);
        assert!(!b.exists(), "backup consumed");
        assert!(
            !uninstall_statusline(&s, &b).unwrap(),
            "second uninstall is a no-op"
        );
        assert_eq!(read(&s), before);
    }

    #[test]
    fn statusline_backup_is_verbatim() {
        let (_d, s, b) = sl_paths();
        let custom = json!({"type": "command", "command": "~/.claude/statusline-command.sh", "padding": 2, "extra": {"a": [1, 2]}});
        write_json(&s, &json!({"statusLine": custom, "model": "opus"}));
        install_statusline(&s, Path::new(BIN), &b).unwrap();
        assert_eq!(read(&b)["statusLine"], custom);
        uninstall_statusline(&s, &b).unwrap();
        assert_eq!(read(&s), json!({"statusLine": custom, "model": "opus"}));
    }

    #[test]
    fn statusline_none_before_means_key_removed_on_uninstall() {
        let (_d, s, b) = sl_paths();
        write_json(&s, &json!({"model": "opus"}));
        assert!(install_statusline(&s, Path::new(BIN), &b).unwrap());
        assert!(!b.exists(), "nothing to back up");
        assert_eq!(
            read(&s),
            json!({"model": "opus", "statusLine": ours_sl(BIN)})
        );
        assert!(uninstall_statusline(&s, &b).unwrap());
        assert_eq!(read(&s), json!({"model": "opus"}));

        // Missing settings file: created with just ours; uninstall empties it.
        let (_d2, s2, b2) = sl_paths();
        assert!(install_statusline(&s2, Path::new(BIN), &b2).unwrap());
        assert_eq!(read(&s2), json!({"statusLine": ours_sl(BIN)}));
        assert!(uninstall_statusline(&s2, &b2).unwrap());
        assert_eq!(read(&s2), json!({}));
    }

    #[test]
    fn statusline_install_is_idempotent_and_keeps_first_backup() {
        let (d, s, b) = sl_paths();
        write_json(&s, &owner_fixture());
        assert!(install_statusline(&s, Path::new(BIN), &b).unwrap());
        let text = std::fs::read_to_string(&s).unwrap();
        let nb = backups(d.path()).len();
        let backup_text = std::fs::read_to_string(&b).unwrap();
        assert!(!install_statusline(&s, Path::new(BIN), &b).unwrap());
        assert_eq!(std::fs::read_to_string(&s).unwrap(), text);
        assert_eq!(
            backups(d.path()).len(),
            nb,
            "no settings backup when unchanged"
        );
        // Moved app: path updated, backup untouched (still the user's original).
        assert!(install_statusline(&s, Path::new("/new/place/hmux-hook"), &b).unwrap());
        assert_eq!(read(&s)["statusLine"], ours_sl("/new/place/hmux-hook"));
        assert_eq!(std::fs::read_to_string(&b).unwrap(), backup_text);
        let st = statusline_status(&s, Path::new(BIN), &b).unwrap();
        assert!(st.ours && !st.installed);
        uninstall_statusline(&s, &b).unwrap();
        assert_eq!(read(&s), owner_fixture());
    }

    #[test]
    fn statusline_recognises_legacy_and_quoted_entries() {
        for cmd in [
            "'/Applications/hmux.app/Contents/MacOS/hmux-hook' statusline",
            "/Applications/Mavvy.app/Contents/MacOS/mavvy-hook statusline",
            "'/Applications/Agmen.app/Contents/MacOS/agmen-hook' statusline",
            "\"/x y/hmux-hook\" statusline ",
            "hmux-hook statusline",
            "'/Users/o'\\''brien/hmux-hook' statusline",
        ] {
            assert!(
                is_our_statusline(&json!({"type": "command", "command": cmd})),
                "{cmd}"
            );
        }
        for cmd in [
            "~/.claude/statusline-command.sh",
            "'/x/hmux-hook' usage",
            "'/x/hmux-hooks' statusline",
            "cat hmux-hook-notes statusline",
            "'/x/hmux-hook' statusline-extra",
        ] {
            assert!(
                !is_our_statusline(&json!({"type": "command", "command": cmd})),
                "{cmd}"
            );
        }
        assert!(!is_our_statusline(&json!("hmux-hook statusline")));
    }

    #[test]
    fn statusline_install_replaces_legacy_without_backing_it_up() {
        let (_d, s, b) = sl_paths();
        write_json(&s, &json!({"statusLine": ours_sl(MAVVY_BIN), "x": 1}));
        assert!(install_statusline(&s, Path::new(BIN), &b).unwrap());
        assert!(!b.exists(), "legacy entry is ours, not the user's");
        assert_eq!(read(&s)["statusLine"], ours_sl(BIN));
        assert!(uninstall_statusline(&s, &b).unwrap());
        assert_eq!(read(&s), json!({"x": 1}));
    }

    #[test]
    fn statusline_uninstall_leaves_a_users_replacement_alone() {
        let (_d, s, b) = sl_paths();
        write_json(
            &s,
            &json!({"statusLine": {"type": "command", "command": "old.sh"}}),
        );
        install_statusline(&s, Path::new(BIN), &b).unwrap();
        // The user swaps in another statusline by hand.
        let mine = json!({"statusLine": {"type": "command", "command": "new.sh"}});
        write_json(&s, &mine);
        assert!(!uninstall_statusline(&s, &b).unwrap());
        assert_eq!(read(&s), mine);
        assert!(!b.exists(), "stale backup dropped");
    }

    #[test]
    fn statusline_invalid_json_is_refused_untouched() {
        let (_d, s, b) = sl_paths();
        std::fs::write(&s, "{ nope").unwrap();
        assert!(install_statusline(&s, Path::new(BIN), &b).is_err());
        assert!(uninstall_statusline(&s, &b).is_err());
        assert_eq!(std::fs::read_to_string(&s).unwrap(), "{ nope");
        assert!(!b.exists());
        // A corrupt backup is never silently dropped.
        write_json(&s, &json!({"statusLine": ours_sl(BIN)}));
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        std::fs::write(&b, "junk").unwrap();
        assert!(uninstall_statusline(&s, &b).is_err());
        assert_eq!(read(&s)["statusLine"], ours_sl(BIN));
        assert!(b.exists());
    }

    #[test]
    fn hooks_install_and_statusline_coexist() {
        let (_d, s, b) = sl_paths();
        write_json(&s, &owner_fixture());
        install_statusline(&s, Path::new(BIN), &b).unwrap();
        install_hooks(&s, Path::new(BIN)).unwrap();
        assert_eq!(
            read(&s)["statusLine"],
            ours_sl(BIN),
            "hook install keeps our statusline"
        );
        uninstall_hooks(&s).unwrap();
        uninstall_statusline(&s, &b).unwrap();
        assert_eq!(read(&s), owner_fixture());
    }
}
