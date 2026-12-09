//! A project's saved commands: `.hmux/commands.json` (strict JSON) plus the
//! project's existing `.zed/tasks.json` (JSON with comments). Zed-style:
//! each runs in a Terminal tab named after the command.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context};
use serde::{Deserialize, Serialize};

const HMUX_FILE: &str = ".hmux/commands.json";
const ZED_FILE: &str = ".zed/tasks.json";

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCommand {
    pub name: String,
    /// Shell line, run with the user's login shell.
    pub line: String,
    /// Relative to the project (or absolute, checked when run).
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    /// `"hmux"` or `"zed"`.
    pub source: &'static str,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Loaded {
    pub commands: Vec<ProjectCommand>,
    /// One `"<file>: <error>"` per file that failed to parse.
    pub errors: Vec<String>,
}

#[derive(Deserialize)]
struct HmuxEntry {
    name: String,
    command: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct ZedTask {
    label: String,
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn read(project: &Path, rel: &str) -> Result<Option<String>, String> {
    match std::fs::read_to_string(project.join(rel)) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{rel}: {e}")),
    }
}

fn hmux_commands(project: &Path) -> Result<Vec<ProjectCommand>, String> {
    let Some(text) = read(project, HMUX_FILE)? else {
        return Ok(vec![]);
    };
    let entries: Vec<HmuxEntry> =
        serde_json::from_str(&text).map_err(|e| format!("{HMUX_FILE}: {e}"))?;
    Ok(entries
        .into_iter()
        .map(|e| ProjectCommand {
            name: e.name,
            line: e.command,
            cwd: e.cwd,
            env: e.env.into_iter().collect(),
            source: "hmux",
        })
        .collect())
}

fn zed_commands(project: &Path) -> Result<Vec<ProjectCommand>, String> {
    let Some(text) = read(project, ZED_FILE)? else {
        return Ok(vec![]);
    };
    let tasks: Vec<ZedTask> = json5::from_str(&text).map_err(|e| format!("{ZED_FILE}: {e}"))?;
    let root = project.to_string_lossy();
    let sub = |s: &str| {
        s.replace("${ZED_WORKTREE_ROOT}", &root)
            .replace("$ZED_WORKTREE_ROOT", &root)
    };
    let has_other = |s: &str| s.contains("$ZED_") || s.contains("${ZED_");
    let mut out = Vec::new();
    for t in tasks {
        let mut line = sub(&t.command);
        for a in &t.args {
            line.push(' ');
            line.push_str(&shell_quote(&sub(a)));
        }
        let cwd = t.cwd.as_deref().map(sub);
        let env: Vec<(String, String)> = t.env.iter().map(|(k, v)| (k.clone(), sub(v))).collect();
        let bad = has_other(&line)
            || cwd.as_deref().is_some_and(has_other)
            || env.iter().any(|(_, v)| has_other(v));
        if bad {
            continue;
        }
        out.push(ProjectCommand {
            name: t.label,
            line,
            cwd,
            env,
            source: "zed",
        });
    }
    Ok(out)
}

/// Both files merged: hmux commands in file order, then zed commands whose
/// name no hmux command has. Missing files give nothing; a file that fails to
/// parse adds an error.
pub fn load(project: &Path) -> Loaded {
    let mut out = Loaded::default();
    match hmux_commands(project) {
        Ok(c) => out.commands = c,
        Err(e) => out.errors.push(e),
    }
    match zed_commands(project) {
        Ok(zed) => {
            for z in zed {
                if !out.commands.iter().any(|c| c.name == z.name) {
                    out.commands.push(z);
                }
            }
        }
        Err(e) => out.errors.push(e),
    }
    out
}

pub fn find(project: &Path, name: &str) -> Option<ProjectCommand> {
    load(project).commands.into_iter().find(|c| c.name == name)
}

fn file_path(project: &Path) -> PathBuf {
    project.join(HMUX_FILE)
}

/// Append a command to `.hmux/commands.json` (created if missing).
pub fn add(
    project: &Path,
    name: &str,
    line: &str,
    cwd: Option<&str>,
    env: &[(String, String)],
) -> anyhow::Result<()> {
    let name = name.trim();
    let line = line.trim();
    if name.is_empty() {
        return Err(anyhow!("name is empty"));
    }
    if line.is_empty() {
        return Err(anyhow!("command is empty"));
    }
    let path = file_path(project);
    let mut entries: Vec<serde_json::Value> = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| anyhow!("{HMUX_FILE}: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => return Err(anyhow!("{HMUX_FILE}: {e}")),
    };
    if entries
        .iter()
        .any(|e| e.get("name").and_then(|n| n.as_str()) == Some(name))
    {
        return Err(anyhow!("a command named {name} already exists"));
    }
    let mut obj = serde_json::Map::new();
    obj.insert("name".into(), name.into());
    obj.insert("command".into(), line.into());
    if let Some(c) = cwd.map(str::trim).filter(|c| !c.is_empty()) {
        obj.insert("cwd".into(), c.into());
    }
    if !env.is_empty() {
        let m: serde_json::Map<String, serde_json::Value> = env
            .iter()
            .map(|(k, v)| (k.clone(), v.clone().into()))
            .collect();
        obj.insert("env".into(), m.into());
    }
    entries.push(obj.into());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mut text = serde_json::to_string_pretty(&entries)?;
    text.push('\n');
    hmux_core::atomic::write(&path, text)
}

/// `<project>/.hmux/commands.json`, with a one-entry example written first
/// only if the file is missing.
pub fn ensure_file(project: &Path) -> anyhow::Result<PathBuf> {
    let path = file_path(project);
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let example = r#"[
  {
    "name": "dev server",
    "command": "npm run dev",
    "cwd": ".",
    "env": { "PORT": "3000" }
  }
]
"#;
        hmux_core::atomic::write(&path, example)?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn hmux_file_parses() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            HMUX_FILE,
            r#"[{"name":"api","command":"cargo run","cwd":"server","env":{"A":"1"}},
                {"name":"web","command":"npm start"}]"#,
        );
        let l = load(d.path());
        assert!(l.errors.is_empty());
        assert_eq!(l.commands.len(), 2);
        assert_eq!(l.commands[0].name, "api");
        assert_eq!(l.commands[0].line, "cargo run");
        assert_eq!(l.commands[0].cwd.as_deref(), Some("server"));
        assert_eq!(l.commands[0].env, vec![("A".into(), "1".into())]);
        assert_eq!(l.commands[0].source, "hmux");
        assert_eq!(l.commands[1].cwd, None);
        assert!(l.commands[1].env.is_empty());
    }

    #[test]
    fn zed_label_args_env_and_root_var() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            ZED_FILE,
            r#"[{"label":"serve","command":"python","args":["-m","http.server","it's"],
                "cwd":"$ZED_WORKTREE_ROOT/site","env":{"ROOT":"${ZED_WORKTREE_ROOT}/x"}}]"#,
        );
        let l = load(d.path());
        let root = d.path().to_string_lossy().to_string();
        assert_eq!(l.commands.len(), 1);
        let c = &l.commands[0];
        assert_eq!(c.name, "serve");
        assert_eq!(c.line, "python '-m' 'http.server' 'it'\\''s'");
        assert_eq!(c.cwd.as_deref(), Some(format!("{root}/site").as_str()));
        assert_eq!(c.env, vec![("ROOT".into(), format!("{root}/x"))]);
        assert_eq!(c.source, "zed");
    }

    #[test]
    fn zed_task_with_other_zed_var_is_skipped() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            ZED_FILE,
            r#"[{"label":"file","command":"cat","args":["$ZED_FILE"]},
                {"label":"rel","command":"cat ${ZED_RELATIVE_FILE}"},
                {"label":"ok","command":"ls"}]"#,
        );
        let l = load(d.path());
        assert!(l.errors.is_empty());
        let names: Vec<_> = l.commands.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["ok"]);
    }

    #[test]
    fn zed_comments_and_trailing_commas_parse() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            ZED_FILE,
            "// tasks\n[\n  { \"label\": \"a\", /* why */ \"command\": \"ls\", },\n]\n",
        );
        let l = load(d.path());
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(l.commands.len(), 1);
    }

    #[test]
    fn hmux_wins_on_same_name_and_both_listed_otherwise() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            HMUX_FILE,
            r#"[{"name":"api","command":"hmux-api"}]"#,
        );
        write(
            d.path(),
            ZED_FILE,
            r#"[{"label":"api","command":"zed-api"},{"label":"web","command":"zed-web"}]"#,
        );
        let l = load(d.path());
        let got: Vec<_> = l
            .commands
            .iter()
            .map(|c| (c.name.as_str(), c.line.as_str(), c.source))
            .collect();
        assert_eq!(
            got,
            vec![("api", "hmux-api", "hmux"), ("web", "zed-web", "zed")]
        );
        assert_eq!(find(d.path(), "api").unwrap().source, "hmux");
        assert!(find(d.path(), "nope").is_none());
    }

    #[test]
    fn bad_json_reports_file_and_error() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), HMUX_FILE, "[{oops");
        write(d.path(), ZED_FILE, "not json at all");
        let l = load(d.path());
        assert!(l.commands.is_empty());
        assert_eq!(l.errors.len(), 2);
        assert!(l.errors[0].starts_with(".hmux/commands.json: "));
        assert!(l.errors[1].starts_with(".zed/tasks.json: "));
    }

    #[test]
    fn missing_files_give_empty() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(load(d.path()), Loaded::default());
    }

    #[test]
    fn add_appends_and_rejects_duplicate_or_empty() {
        let d = tempfile::tempdir().unwrap();
        add(
            d.path(),
            " api ",
            " cargo run ",
            Some("server"),
            &[("A".into(), "1".into())],
        )
        .unwrap();
        add(d.path(), "web", "npm start", None, &[]).unwrap();
        let l = load(d.path());
        assert!(l.errors.is_empty());
        assert_eq!(l.commands[0].name, "api");
        assert_eq!(l.commands[0].line, "cargo run");
        assert_eq!(l.commands[0].cwd.as_deref(), Some("server"));
        assert_eq!(l.commands[0].env, vec![("A".into(), "1".into())]);
        assert_eq!(l.commands[1].name, "web");
        let e = add(d.path(), "api", "x", None, &[]).unwrap_err();
        assert_eq!(e.to_string(), "a command named api already exists");
        assert_eq!(
            add(d.path(), " ", "x", None, &[]).unwrap_err().to_string(),
            "name is empty"
        );
        assert_eq!(
            add(d.path(), "n", " ", None, &[]).unwrap_err().to_string(),
            "command is empty"
        );
        // zed names do not count as duplicates
        write(d.path(), ZED_FILE, r#"[{"label":"z","command":"ls"}]"#);
        add(d.path(), "z", "ls", None, &[]).unwrap();
    }

    #[test]
    fn ensure_file_creates_example_once() {
        let d = tempfile::tempdir().unwrap();
        let p = ensure_file(d.path()).unwrap();
        assert_eq!(p, d.path().join(".hmux/commands.json"));
        assert_eq!(load(d.path()).commands.len(), 1);
        std::fs::write(&p, "[]").unwrap();
        ensure_file(d.path()).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "[]");
    }
}
