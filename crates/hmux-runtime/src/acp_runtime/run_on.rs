//! A tab whose Claude runs on the app's Mac (`run_on`): a bridge stands in for
//! the adapter here, the app is told it is wanted, and the tab waits when no app
//! is there. The tab's history, cards and subagents stay here.

use std::collections::BTreeMap;
use std::time::Duration;

use hmux_core::store::RunOn;
use serde::{Deserialize, Serialize};

use super::*;

/// How often a launched bridge is looked at until something can join it.
const SOCKET_POLL: Duration = Duration::from_millis(50);
/// The longest project rules file passed on; the app takes no more.
const MAX_RULES: u64 = 64 * 1024;

/// What the app needs to run a Claude for one of this machine's tabs. The same
/// JSON is read by `hmux-remotes`. No `Debug`: `mcp_env` is secret.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Wanted {
    pub agent_id: String,
    /// The folder the tab works in.
    pub root: String,
    /// The tab's folder, where its bridge listens.
    pub dir: String,
    /// This machine's `hmux-hook`.
    pub hook: String,
    /// For the hmux MCP server here. Secret: never logged or stored.
    pub mcp_env: BTreeMap<String, String>,
    pub project_rules: String,
}

/// What starts the bridge in place of a local adapter.
#[derive(Clone)]
pub struct Bridge {
    /// The `hmux-hook` here, which the app runs over ssh.
    pub hook: PathBuf,
    /// The tab's folder, where its bridge listens.
    pub dir: Arc<dyn Fn(&str) -> PathBuf + Send + Sync>,
    pub launcher: Launcher,
}

/// Why the app could not run a tab's Claude. Its own words stay on its Mac: they
/// can name its account or files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HereFailed {
    NotInstalled,
    Crashed,
}

impl HereFailed {
    fn sentence(self, mac: &str) -> String {
        match self {
            HereFailed::NotInstalled => format!("Claude Code isn't installed on {mac}."),
            HereFailed::Crashed => {
                format!("Claude stopped on {mac}. The details are shown there.")
            }
        }
    }
}

pub(super) fn token_hash(token: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, token.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Nothing has answered this connection yet: the app has not joined the bridge,
/// or its adapter is only starting.
fn unanswered(tab: &Tab) -> bool {
    tab.conn
        .as_ref()
        .is_some_and(|c| c.pending.values().any(|k| *k == Pending::Initialize))
}

/// A regular file's text, at most [`MAX_RULES`] of it.
fn rules_file(path: &Path) -> Option<String> {
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(MAX_RULES).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes).trim().to_string();
    (!text.is_empty()).then_some(text)
}

impl AcpRuntime {
    /// How to start the bridge of a `run_on` tab.
    pub fn set_bridge(&self, bridge: Bridge) {
        *lock(&self.0.bridge) = Some(bridge);
    }

    /// The app whose Mac runs the tab's Claude, if not this machine.
    pub(super) fn run_on(&self, agent_id: &str) -> Option<RunOn> {
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .and_then(|i| i.run_on.clone())
    }

    pub(super) fn launch_bridge(&self, agent_id: &str, cwd: &Path) -> Result<Spawned, LaunchError> {
        let launcher = lock(&self.0.bridge).as_ref().map(|b| b.launcher.clone());
        match launcher {
            Some(l) => l(agent_id, cwd, "claude"),
            None => Err(LaunchError::AdapterMissing("hmux-hook".into())),
        }
    }

    /// Whether `token` is the one the tab's Mac was given before hmux restarted;
    /// if so it is the current token again.
    pub(super) fn run_token_known(&self, agent_id: &str, token: &str) -> bool {
        let stored = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .and_then(|i| i.run_token_hash.clone());
        let known = stored.is_some_and(|h| h == token_hash(token));
        if known {
            self.keep_token(agent_id, token);
        }
        known
    }

    /// `None` once something has joined the tab's bridge (or it has none), else
    /// whether it can be joined yet.
    pub(super) fn awaiting_join(&self, agent_id: &str, tab: &Tab) -> Option<bool> {
        if !unanswered(tab) {
            return None;
        }
        let dir = lock(&self.0.bridge).as_ref().map(|b| b.dir.clone())?;
        let dir = dir(agent_id);
        // The bridge leaves `joined` behind when it takes its client.
        if dir.join("joined").exists() {
            return None;
        }
        Some(!tab.quiet && !tab.reattaching && dir.join("bridge.sock").exists())
    }

    /// Tell the app it is wanted once the bridge of launch `run` can be joined.
    /// Ends with the launch: the bridge gives up by itself when nobody comes.
    pub(super) fn watch_for_join(&self, agent_id: &str, run: u64) {
        if self.run_on(agent_id).is_none() {
            return;
        }
        let weak = Arc::downgrade(&self.0);
        let id = agent_id.to_string();
        std::thread::spawn(move || loop {
            let Some(inner) = weak.upgrade() else { return };
            let rt = AcpRuntime(inner);
            let ready = {
                let tabs = rt.tabs();
                let Some(tab) = tabs.get(&id).filter(|t| t.bridge_run == run) else {
                    return;
                };
                // A replayed log does not say yet whether anything answered.
                match rt.awaiting_join(&id, tab) {
                    Some(ready) => ready,
                    None if tab.quiet => false,
                    None => return,
                }
            };
            if ready {
                if let Some(run_on) = rt.run_on(&id) {
                    rt.0.sink.claude_wanted(&run_on.app_id, &id);
                }
                return;
            }
            drop(rt);
            std::thread::sleep(SOCKET_POLL);
        });
    }

    /// The tabs whose bridge waits for the app `app_id`.
    pub fn claude_wanted(&self, app_id: &str) -> Vec<Wanted> {
        let waiting: Vec<String> = {
            let tabs = self.tabs();
            tabs.iter()
                .filter(|(id, tab)| self.awaiting_join(id, tab) == Some(true))
                .map(|(id, _)| id.clone())
                .collect()
        };
        waiting
            .iter()
            .filter(|id| self.run_on(id).is_some_and(|r| r.app_id == app_id))
            .filter_map(|id| self.wanted(id))
            .collect()
    }

    fn wanted(&self, agent_id: &str) -> Option<Wanted> {
        let (hook, dir) = lock(&self.0.bridge)
            .as_ref()
            .map(|b| (b.hook.clone(), b.dir.clone()))?;
        let root = self.agent_cwd(agent_id)?;
        let mcp_env = self
            .mcp_env(agent_id, || self.current_token(agent_id))
            .unwrap_or_default();
        let project_rules = if self.project_trusted(agent_id) {
            ["CLAUDE.md", ".claude/CLAUDE.md"]
                .iter()
                .filter_map(|f| rules_file(&root.join(f)))
                .collect::<Vec<_>>()
                .join("\n\n")
        } else {
            String::new()
        };
        let text = |p: &Path| p.to_string_lossy().into_owned();
        Some(Wanted {
            agent_id: agent_id.to_string(),
            root: text(&root),
            dir: text(&dir(agent_id)),
            hook: text(&hook),
            mcp_env: mcp_env
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
            project_rules,
        })
    }

    /// The app gave up on a tab that waits for it to join.
    pub fn claude_here_failed(&self, agent_id: &str, why: HereFailed) {
        let Some(run_on) = self.run_on(agent_id) else {
            return;
        };
        {
            let mut tabs = self.tabs();
            let Some(tab) = tabs.get_mut(agent_id) else {
                return;
            };
            // Its bridge may be seen to go before the app's word arrives.
            let lost = tab.never_joined && matches!(tab.state(), AcpTabState::WaitingForApp { .. });
            if !unanswered(tab) && !lost {
                return;
            }
            tab.never_joined = false;
            let sentence = why.sentence(&run_on.name);
            let state = AcpTabState::Crashed {
                stderr_tail: sentence.clone(),
            };
            self.end_bridge(agent_id, tab, state, &sentence);
        }
        eventlog::log(format!("acp {agent_id} claude here failed: {why:?}"));
        self.notify_waiters();
        self.deliver_due();
        self.set_status(agent_id, Status::Stopped, "claude here failed", false);
    }

    /// The bridge is gone because the app is: the next message starts it again.
    /// A tab that asks for a sign-in goes on asking, as after a crash.
    pub(super) fn wait_for_app(&self, agent_id: &str, tab: &mut Tab, name: String) {
        tab.never_joined = unanswered(tab);
        let why = format!("the connection to {name} was lost");
        let state = match tab.state() {
            AcpTabState::NotLoggedIn => AcpTabState::NotLoggedIn,
            _ => AcpTabState::WaitingForApp { name },
        };
        self.end_bridge(agent_id, tab, state, &why);
        eventlog::log(format!("acp {agent_id} waiting for app"));
    }

    /// End the bridge and whatever was under way: a turn is over (a lead hears
    /// `why`), cards are closed, and messages that never reached Claude are kept
    /// for the owner to send, or reported to the lead that sent them.
    fn end_bridge(&self, agent_id: &str, tab: &mut Tab, state: AcpTabState, why: &str) {
        Self::kill(agent_id, tab);
        tab.launching = None;
        // What it was blocked on reaches it later, as background work does.
        self.release_foreground(agent_id);
        if let Some(lead) = tab.parent.clone() {
            // The lead's Claude runs on the same Mac: a call it waits in is likely lost too.
            self.release_foreground_sub(&lead, agent_id);
            let undelivered = self.take_lead_messages(agent_id, tab);
            let told = notes::with_undelivered(why, &undelivered);
            if tab.turn_origin == Some(Origin::Lead) {
                self.report_lost_turn(agent_id, tab, &told);
            } else {
                self.report_lost_turn(agent_id, tab, why);
                if !undelivered.is_empty() {
                    self.route_to_lead(agent_id, &lead, Origin::Lead, told, true);
                }
            }
        } else {
            tab.turn_origin = None;
            self.save_turn(agent_id, None);
        }
        self.hold_unsent(agent_id, tab);
        tab.permissions.clear();
        tab.reload_after_turn = false;
        tab.quiet = false;
        self.set_state(agent_id, tab, state);
    }

    /// Take out what the lead sent a subagent that never reached it, oldest first.
    fn take_lead_messages(&self, agent_id: &str, tab: &mut Tab) -> Vec<String> {
        let mut texts = Vec::new();
        if tab.queued_origin == Origin::Lead {
            tab.queued_origin = Origin::default();
            if let Some((text, _)) = tab.queued.take() {
                texts.push(subagents::without_preamble(&text).to_string());
            }
        }
        let (lead, rest): (Vec<_>, Vec<_>) =
            tab.queue.drain(..).partition(|q| q.origin == Origin::Lead);
        tab.queue.extend(rest);
        if lead.is_empty() {
            return texts;
        }
        for q in lead {
            tab.held.remove(&q.id);
            if tab.editing == Some(q.id) {
                tab.editing = None;
            }
            texts.push(q.text);
        }
        self.announce_queue(agent_id, tab);
        texts
    }

    /// What was typed and never reached Claude waits in the queue, for the owner,
    /// in the order it was typed.
    fn hold_unsent(&self, agent_id: &str, tab: &mut Tab) {
        let mut unsent: Vec<AcpQueued> = Vec::new();
        if let Some((text, files)) = tab.queued.take() {
            let origin = std::mem::take(&mut tab.queued_origin);
            // A wake-up is still owed by the store, and goes with the next prompt.
            let wakes = lock(&self.0.core.store)
                .agent(&AgentId(agent_id.to_string()))
                .and_then(|a| a.acp.as_ref())
                .map(|i| i.pending_wakes.join("\n"));
            if wakes.as_ref() != Some(&text) {
                tab.next_queued_id += 1;
                unsent.push(AcpQueued {
                    id: tab.next_queued_id,
                    text,
                    files,
                    origin,
                    sent: false,
                    request: None,
                    why: None,
                });
            }
        }
        // Handed to the bridge already, so older than what still waits here.
        let mut handed: Vec<(u64, AcpQueued)> = tab.waiting.drain(..).collect();
        for (request, (mut q, _)) in tab.steers.drain() {
            tab.next_queued_id += 1;
            q.id = tab.next_queued_id;
            handed.push((request, q));
        }
        handed.sort_by_key(|(request, _)| *request);
        unsent.extend(handed.into_iter().map(|(_, q)| q));

        // What is held from before is older still.
        let kept = tab.queue.iter().take_while(|q| tab.held.contains(&q.id));
        let later = tab.queue.split_off(kept.count());
        unsent.extend(later);
        if unsent.is_empty() {
            return;
        }
        for q in unsent {
            tab.hold(q);
        }
        self.announce_queue(agent_id, tab);
    }
}
