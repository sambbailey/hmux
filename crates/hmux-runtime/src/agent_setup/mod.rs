//! Settings › Agents: which of Claude, Codex and Grok Build this Mac has, and
//! whether each is ready to use. Only added agents are offered for new tabs.

pub mod install;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Duration;

use hmux_core::settings::AGENT_IDS;
use hmux_core::store::AgentKind;
use install::Outcome;
use serde::Serialize;

use crate::acp_runtime::{agent_auth, auth, codex, grok, launch};
use crate::app_state::CoreState;
use crate::eventlog;
use crate::host::Host;

/// What Settings shows for one agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AgentState {
    NotFound,
    /// On this Mac, not added.
    Found,
    /// Only a version hmux can't use (Codex).
    TooOld {
        path: String,
    },
    SignedOut,
    Ready,
    Installing,
    Failed {
        message: String,
        /// The installer's last lines.
        output: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSetupDto {
    pub id: String,
    pub added: bool,
    #[serde(flatten)]
    pub state: AgentState,
}

/// Whether an agent's program is on this Mac.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence {
    Missing,
    TooOld(PathBuf),
    At(PathBuf),
}

/// How hmux looks at the Mac. Tests answer for it.
pub trait Probe: Send + Sync {
    fn presence(&self, id: &str) -> Presence;
    /// `Err` when the check itself failed.
    fn signed_in(&self, id: &str) -> Result<bool, String>;
    /// Run the vendor's installer in the folder `dir`. Blocks.
    fn install(&self, id: &str, dir: &Path, cancel: &AtomicBool) -> Outcome;
}

/// This Mac.
pub struct RealProbe;

/// How long a login check may take.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(10);

impl Probe for RealProbe {
    fn presence(&self, id: &str) -> Presence {
        let path = hmux_core::paths::login_path();
        let path = Some(OsStr::new(&path));
        let home = dirs::home_dir();
        let found = match id {
            "claude" => launch::find_claude(path, home.as_deref()),
            "codex" => return codex::presence(path, home.as_deref()),
            "grok" => grok::find(path, home.as_deref()),
            _ => None,
        };
        found.map_or(Presence::Missing, Presence::At)
    }

    fn signed_in(&self, id: &str) -> Result<bool, String> {
        let id = id.to_string();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let path = hmux_core::paths::login_path();
            let path = Some(OsStr::new(&path));
            let home = dirs::home_dir();
            let logged_in = |s| s == agent_auth::AuthStatus::LoggedIn;
            let _ = tx.send(match id.as_str() {
                "codex" => codex::auth_status(path, home.as_deref()).map(logged_in),
                "grok" => grok::auth_status(path, home.as_deref()).map(logged_in),
                _ => claude_signed_in(),
            });
        });
        rx.recv_timeout(LOGIN_TIMEOUT)
            .unwrap_or_else(|_| Err("timed out".into()))
    }

    fn install(&self, id: &str, dir: &Path, cancel: &AtomicBool) -> Outcome {
        let Some(i) = install::installer(id) else {
            return Outcome::Cancelled;
        };
        let fetch = |to: &Path| install::download(i.url, to, cancel);
        install::run(
            dir,
            fetch,
            i.shell,
            install::TIMEOUT,
            cancel,
            || match self.presence(id) {
                Presence::At(_) => Ok(()),
                Presence::TooOld(p) => Err(format!(
                    "It installed, but hmux still finds the old one at {}.",
                    p.display()
                )),
                Presence::Missing => {
                    Err("It installed, but hmux can't find it. Restart hmux and try again.".into())
                }
            },
        )
    }
}

fn claude_signed_in() -> Result<bool, String> {
    let path = hmux_core::paths::login_path();
    let bin = launch::find_claude(Some(OsStr::new(&path)), dirs::home_dir().as_deref())
        .ok_or("Claude Code isn't installed")?;
    let out = auth::run_auth(&bin, &["auth", "status", "--json"], LOGIN_TIMEOUT)?;
    auth::parse_status(&String::from_utf8_lossy(&out.stdout)).map(|s| s.logged_in)
}

/// The state of an agent that isn't being installed. `signed_in` is asked only
/// when it matters: the agent is here and wanted.
pub fn state_of(
    present: &Presence,
    signed_in: impl FnOnce() -> Result<bool, String>,
    added: bool,
    pending: bool,
) -> AgentState {
    match present {
        Presence::Missing => AgentState::NotFound,
        Presence::TooOld(p) => AgentState::TooOld {
            path: p.display().to_string(),
        },
        Presence::At(_) if !added && !pending => AgentState::Found,
        // A check that broke says nothing about the login; a tab reports it.
        Presence::At(_) => match signed_in() {
            Ok(false) => AgentState::SignedOut,
            Ok(true) | Err(_) => AgentState::Ready,
        },
    }
}

/// The first list of agents: the ones `found` here plus those with a tab open.
pub fn agents_to_fill(found: &[&str], open_tabs: &[&str]) -> Vec<&'static str> {
    AGENT_IDS
        .into_iter()
        // Local is only ever added by its owner; an open tab still counts.
        .filter(|id| (found.contains(id) && *id != "local") || open_tabs.contains(id))
        .collect()
}

/// Which agents the open tabs run.
fn open_tabs(core: &CoreState) -> Vec<&'static str> {
    let store = crate::app_state::lock(&core.store);
    let agents = || store.workspaces.iter().flat_map(|w| &w.agents);
    AGENT_IDS
        .into_iter()
        .filter(|id| {
            agents().any(|a| match a.kind {
                AgentKind::Claude => *id == "claude",
                AgentKind::Shell => false,
                AgentKind::Acp => a.acp.as_ref().is_some_and(|i| i.agent == *id),
            })
        })
        .collect()
}

/// Give a user who never chose agents the ones they have.
pub fn ensure_filled<H: Host>(host: &H) {
    let core = &host.state().core;
    if core.settings().agents.is_some() {
        return;
    }
    let found: Vec<_> = AGENT_IDS
        .into_iter()
        .filter(|id| matches!(core.agent_setup.probe.presence(id), Presence::At(_)))
        .collect();
    match core.fill_agents(&agents_to_fill(&found, &open_tabs(core))) {
        Ok(Some(s)) => host.emit("settings-changed", serde_json::json!(s)),
        Ok(None) => {}
        Err(e) => eventlog::log(format!("agents not filled: {e:#}")),
    }
}

/// [`ensure_filled`] on a thread of its own: `codex --version` may take
/// seconds, and nothing at startup waits for it.
pub fn fill_at_start<H: Host>(host: &H) {
    let host = host.clone();
    let spawned = std::thread::Builder::new()
        .name("hmux-agents-fill".into())
        .spawn(move || ensure_filled(&host));
    if let Err(e) = spawned {
        eventlog::log(format!("agents not filled: {e}"));
    }
}

/// Emitted with every agent's state when an install starts or ends.
pub const CHANGED: &str = "agents-setup-changed";

/// Look at all agents, at the same time. One the user asked for that turns out
/// ready joins the list here.
pub fn check<H: Host>(host: &H) -> Vec<AgentSetupDto> {
    ensure_filled(host);
    let core = &host.state().core;
    let states: Vec<(&str, AgentState)> = std::thread::scope(|s| {
        AGENT_IDS
            .map(|id| (id, s.spawn(move || look(core, id))))
            .into_iter()
            .map(|(id, t)| (id, t.join().unwrap_or(AgentState::NotFound)))
            .collect()
    });
    for (id, state) in &states {
        if *state == AgentState::Ready && core.agent_setup.installs.pending(id) {
            core.agent_setup.installs.clear(id);
            if let Err(e) = set_added(host, id, true) {
                eventlog::log(format!("agent {id} not added: {e}"));
            }
        }
    }
    states
        .into_iter()
        .map(|(id, state)| AgentSetupDto {
            id: id.into(),
            added: is_added(core, id),
            state,
        })
        .collect()
}

fn is_added(core: &CoreState, id: &str) -> bool {
    core.settings().agents.iter().flatten().any(|a| a == id)
}

fn look(core: &CoreState, id: &str) -> AgentState {
    let AgentSetup { installs, probe } = &core.agent_setup;
    let step = installs.state(id);
    if step == Some(AgentState::Installing) {
        return AgentState::Installing;
    }
    let present = probe.presence(id);
    match (step, &present) {
        // A failure stands until the agent turns up some other way.
        (Some(failed), Presence::Missing | Presence::TooOld(_)) => failed,
        _ => state_of(
            &present,
            || probe.signed_in(id),
            is_added(core, id),
            installs.pending(id),
        ),
    }
}

/// Change the list and tell every client, unless it is so already.
pub fn set_added<H: Host>(host: &H, id: &str, added: bool) -> Result<(), String> {
    let core = &host.state().core;
    if is_added(core, id) == added {
        return Ok(());
    }
    let saved = core
        .set_agent_added(id, added)
        .map_err(|e| format!("{e:#}"))?;
    host.emit("settings-changed", serde_json::json!(saved));
    Ok(())
}

/// Install `id` in the background; nothing when that is under way already.
/// It goes on when Settings closes.
pub fn start_install<H: Host>(host: &H, id: &str) -> Result<(), String> {
    let Some(cancel) = host.state().core.agent_setup.installs.begin(id) else {
        return Ok(());
    };
    let (thread_host, name) = (host.clone(), id.to_string());
    let spawned = std::thread::Builder::new()
        .name(format!("hmux-install-{id}"))
        .spawn(move || {
            let (host, id) = (thread_host, name);
            // The same thread tells both, so "ended" never comes before "started".
            host.emit(CHANGED, serde_json::json!(check(&host)));
            let core = &host.state().core;
            let dir = install::work_dir(&core.paths.data_dir, &id);
            eventlog::log(format!("agent {id} installing"));
            let outcome = core.agent_setup.probe.install(&id, &dir, &cancel);
            eventlog::log(format!("agent {id} install: {outcome:?}"));
            core.agent_setup.installs.finish(&id, outcome);
            host.emit(CHANGED, serde_json::json!(check(&host)));
        });
    spawned.map(|_| ()).map_err(|e| {
        let installs = &host.state().core.agent_setup.installs;
        installs.finish(id, Outcome::Cancelled);
        e.to_string()
    })
}

/// What the runtime keeps for Settings › Agents.
pub struct AgentSetup {
    pub installs: install::Installs,
    pub probe: Box<dyn Probe>,
}

impl Default for AgentSetup {
    fn default() -> Self {
        AgentSetup {
            installs: Default::default(),
            probe: Box::new(RealProbe),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at() -> Presence {
        Presence::At("/x/bin".into())
    }

    #[test]
    fn state_of_an_agent_that_is_not_there() {
        assert_eq!(
            state_of(
                &Presence::Missing,
                || panic!("no login to check"),
                true,
                true
            ),
            AgentState::NotFound
        );
        assert_eq!(
            state_of(
                &Presence::TooOld("/old/codex".into()),
                || panic!("no login to check"),
                false,
                false
            ),
            AgentState::TooOld {
                path: "/old/codex".into()
            }
        );
    }

    #[test]
    fn state_of_an_installed_agent() {
        // Not wanted yet: its login is nobody's business.
        assert_eq!(
            state_of(&at(), || panic!("not asked for"), false, false),
            AgentState::Found
        );
        for (added, pending) in [(true, false), (false, true)] {
            assert_eq!(
                state_of(&at(), || Ok(false), added, pending),
                AgentState::SignedOut
            );
            assert_eq!(
                state_of(&at(), || Ok(true), added, pending),
                AgentState::Ready
            );
            assert_eq!(
                state_of(&at(), || Err("timed out".into()), added, pending),
                AgentState::Ready,
                "a check that broke doesn't lock the agent out"
            );
        }
    }

    #[test]
    fn fills_with_the_found_ones_and_those_in_use() {
        assert_eq!(agents_to_fill(&["codex"], &["claude"]), ["claude", "codex"]);
        assert_eq!(agents_to_fill(&["grok"], &["cursor", "grok"]), ["grok"]);
        assert!(agents_to_fill(&[], &[]).is_empty());
    }

    #[test]
    fn local_is_never_filled_by_itself() {
        assert_eq!(agents_to_fill(&["claude", "local"], &[]), ["claude"]);
        assert_eq!(agents_to_fill(&[], &["local"]), ["local"], "a tab is open");
    }

    #[test]
    fn the_ui_gets_flat_states() {
        let dto = AgentSetupDto {
            id: "codex".into(),
            added: false,
            state: AgentState::TooOld {
                path: "/old/codex".into(),
            },
        };
        assert_eq!(
            serde_json::to_value(dto).unwrap(),
            serde_json::json!({"id": "codex", "added": false, "state": "too_old", "path": "/old/codex"})
        );
    }
}
