//! What the user's Codex and Grok Build accounts have left, for the title-bar
//! meter. Each CLI is asked itself (it owns the login): a short-lived process,
//! two calls, no session and no model use. Claude's plan usage is separate
//! (`usage_poller`).
//!
//! An agent is asked while hmux is in front and it has a tab, or while the
//! usage card is open, at most every [`GAP_MS`]; ↻ asks at once.

use std::ffi::OsStr;
use std::sync::Mutex;

use serde::Serialize;
use serde_json::{json, Value};

use crate::acp_runtime::cursor_auth::AuthStatus;
use crate::acp_runtime::model_probe::{converse, ModelsError};
use crate::acp_runtime::{codex, grok, launch};
use crate::app_state::lock;
use crate::hooks_runtime::EventSink;

/// The agents asked, by their `acp_agent` name, in the card's order.
pub const AGENTS: [&str; 2] = ["codex", "grok"];
/// Between two checks of one agent.
const GAP_MS: u64 = 5 * 60_000;
/// Between a check and a manual ↻.
const MANUAL_FLOOR_MS: u64 = 30_000;

/// One limit of an account: how much of it is used, and when it starts over.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LimitWindowDto {
    /// How long the window is, if the agent says.
    pub minutes: Option<u64>,
    pub pct: f64,
    /// Unix seconds, if known.
    pub resets_at: Option<u64>,
}

/// An agent's account limits (`get_agent_limits`, `agent-limits-changed`).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentLimitsDto {
    /// `"codex" | "grok"`.
    pub agent: &'static str,
    /// The plan's name as the agent gives it.
    pub plan: Option<String>,
    /// Shortest window first; never empty.
    pub windows: Vec<LimitWindowDto>,
    pub observed_ms: u64,
}

/// The plan's name and its windows.
type Found = (Option<String>, Vec<LimitWindowDto>);
/// What a check found: `Ok(None)` is an account without limits.
pub type Reading = Result<Option<Found>, ModelsError>;
/// Asks one agent.
pub type ProbeFn<'a> = &'a dyn Fn(&str) -> Reading;

#[derive(Default)]
struct Entry {
    limits: Option<AgentLimitsDto>,
    last_ms: Option<u64>,
    force: bool,
    in_flight: bool,
}

#[derive(Default)]
pub struct AgentLimits(Mutex<[Entry; AGENTS.len()]>);

impl AgentLimits {
    /// Every agent whose limits are known.
    pub fn current(&self) -> Vec<AgentLimitsDto> {
        lock(&self.0)
            .iter()
            .filter_map(|e| e.limits.clone())
            .collect()
    }

    /// Manual ↻ for one agent. `Err("next check in Ns")` right after a check.
    pub fn request_refresh(&self, agent: &str, now_ms: u64) -> Result<(), String> {
        let i = AGENTS
            .iter()
            .position(|a| *a == agent)
            .ok_or_else(|| format!("{agent} has no usage to check"))?;
        let e = &mut lock(&self.0)[i];
        if e.in_flight {
            return Err("a check is already running".to_string());
        }
        let since = e.last_ms.map_or(u64::MAX, |t| now_ms.saturating_sub(t));
        if since < MANUAL_FLOOR_MS {
            let left = (MANUAL_FLOOR_MS - since).div_ceil(1000);
            return Err(format!("next check in {left}s"));
        }
        e.force = true;
        Ok(())
    }

    /// Ask every agent that is due and for which `wanted` holds; a manual ↻
    /// needs neither. Blocks while an agent answers.
    pub fn tick(
        &self,
        now_ms: u64,
        wanted: impl Fn(&str) -> bool,
        probe: ProbeFn,
        sink: &mut impl EventSink,
    ) {
        for (i, agent) in AGENTS.into_iter().enumerate() {
            {
                let e = &mut lock(&self.0)[i];
                let due = e.last_ms.is_none_or(|t| now_ms.saturating_sub(t) >= GAP_MS);
                if e.in_flight || !(e.force || due && wanted(agent)) {
                    continue;
                }
                e.force = false;
                e.in_flight = true;
                e.last_ms = Some(now_ms);
            }
            let reading = probe(agent);
            let changed = {
                let e = &mut lock(&self.0)[i];
                e.in_flight = false;
                let new = match reading {
                    Ok(found) => found.map(|(plan, windows)| AgentLimitsDto {
                        agent,
                        plan,
                        windows,
                        observed_ms: now_ms,
                    }),
                    // Not there, or logged out: the old numbers are nobody's.
                    Err(ModelsError::NotInstalled | ModelsError::NotLoggedIn) => None,
                    // No answer this time: they still hold, and grow old.
                    Err(ModelsError::Failed) => e.limits.clone(),
                };
                let changed = new != e.limits;
                e.limits = new;
                changed
            };
            if changed {
                sink.agent_limits(&self.current());
            }
        }
    }
}

/// Ask the user's own CLI what `agent`'s account has left.
pub fn probe(agent: &str) -> Reading {
    let path = hmux_core::paths::login_path();
    let path = Some(OsStr::new(&path));
    let home = dirs::home_dir();
    let home = home.as_deref();
    let cwd = std::env::temp_dir();
    let env = std::env::vars_os().collect();
    let reading = if agent == "codex" {
        let bin = codex::find(path, home).ok_or(ModelsError::NotInstalled)?;
        let spec = launch::cli_spec(bin, &["app-server"], &cwd, env, path);
        ask(spec.command(), "account/rateLimits/read", parse_codex)
    } else {
        let spec = grok::spec(&cwd, env, path, home).map_err(|_| ModelsError::NotInstalled)?;
        ask(spec.command(), "_x.ai/account/usage", parse_grok)
    };
    // Both answer a logged-out user with an error like any other.
    if reading == Err(ModelsError::Failed) {
        let auth = if agent == "codex" {
            codex::auth_status(path, home)
        } else {
            grok::auth_status(path, home)
        };
        if auth == Ok(AuthStatus::LoggedOut) {
            return Err(ModelsError::NotLoggedIn);
        }
    }
    reading
}

fn ask(cmd: std::process::Command, method: &str, parse: fn(&Value) -> Option<Found>) -> Reading {
    converse(cmd, |ask| {
        let info = json!({"name": "hmux", "version": env!("CARGO_PKG_VERSION")});
        let init = json!({"protocolVersion": 1, "clientCapabilities": {}, "clientInfo": info});
        for (id, method, params) in [(1, "initialize", init), (2, method, json!({}))] {
            let reply = ask(id, method, params)?;
            match reply.get("result") {
                Some(result) if id == 2 => return Ok(parse(result)),
                Some(_) => {}
                None => return Err(ModelsError::Failed),
            }
        }
        Err(ModelsError::Failed)
    })
}

/// Codex's `account/rateLimits/read`: up to two windows of the account.
fn parse_codex(v: &Value) -> Option<Found> {
    let limits = &v["rateLimits"];
    let mut windows: Vec<_> = [&limits["primary"], &limits["secondary"]]
        .into_iter()
        .filter_map(|w| {
            Some(LimitWindowDto {
                minutes: w["windowDurationMins"].as_u64(),
                pct: w["usedPercent"].as_f64()?,
                resets_at: w["resetsAt"].as_u64(),
            })
        })
        .collect();
    windows.sort_by_key(|w| w.minutes.unwrap_or(u64::MAX));
    let plan = limits["planType"].as_str().filter(|p| *p != "unknown");
    (!windows.is_empty()).then(|| (plan.map(plan_name), windows))
}

/// `self_serve_business` → `Self Serve Business`.
fn plan_name(id: &str) -> String {
    id.split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Grok Build's `x.ai/account/usage`: one window, named rather than measured.
fn parse_grok(v: &Value) -> Option<Found> {
    let window = LimitWindowDto {
        minutes: match v["period"].as_str() {
            Some("daily") => Some(24 * 60),
            Some("weekly") => Some(7 * 24 * 60),
            Some("monthly") => Some(30 * 24 * 60),
            _ => None,
        },
        pct: v["usedPercent"].as_f64()?,
        resets_at: v["resetsAtMs"].as_u64().map(|ms| ms / 1000),
    };
    Some((v["plan"].as_str().map(str::to_string), vec![window]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Rec(Vec<Vec<AgentLimitsDto>>);
    impl EventSink for Rec {
        fn agent_status(&mut self, _: &str, _: hmux_core::status::Status, _: bool) {}
        fn agent_limits(&mut self, limits: &[AgentLimitsDto]) {
            self.0.push(limits.to_vec());
        }
    }

    const T0: u64 = 1_000_000_000;

    fn reading(pct: f64) -> Reading {
        let w = LimitWindowDto {
            minutes: Some(10_080),
            pct,
            resets_at: None,
        };
        Ok(Some((None, vec![w])))
    }

    #[test]
    fn codex_windows_come_shortest_first_with_the_plan() {
        let v = json!({"rateLimits": {
            "primary": {"usedPercent": 40, "windowDurationMins": 10080, "resetsAt": 20},
            "secondary": {"usedPercent": 2, "windowDurationMins": 300, "resetsAt": 10},
            "planType": "edu_plus"}});
        let (plan, w) = parse_codex(&v).unwrap();
        assert_eq!(plan.as_deref(), Some("Edu Plus"));
        let got: Vec<_> = w.iter().map(|w| (w.minutes, w.pct, w.resets_at)).collect();
        assert_eq!(
            got,
            [(Some(300), 2.0, Some(10)), (Some(10080), 40.0, Some(20))]
        );
    }

    #[test]
    fn accounts_without_a_limit_have_none() {
        let codex = json!({"rateLimits": {"primary": null, "secondary": null, "planType": "pro"}});
        assert_eq!(parse_codex(&codex), None);
        assert_eq!(parse_grok(&json!({"kind": "apiKey"})), None);
    }

    #[test]
    fn grok_names_its_window() {
        let v = json!({"kind": "planUsage", "plan": "Premium", "period": "weekly",
            "usedPercent": 16.77, "resetsAtMs": 1_798_618_614_066u64});
        let (plan, w) = parse_grok(&v).unwrap();
        assert_eq!(plan.as_deref(), Some("Premium"));
        assert_eq!(
            (w[0].minutes, w[0].resets_at),
            (Some(10_080), Some(1_798_618_614))
        );
    }

    #[test]
    fn only_wanted_agents_are_asked_and_not_again_before_the_gap() {
        let l = AgentLimits::default();
        let asked = RefCell::new(vec![]);
        let probe = |a: &str| {
            asked.borrow_mut().push(a.to_string());
            reading(5.0)
        };
        let mut sink = Rec::default();
        for t in [T0, T0 + 1_000, T0 + GAP_MS] {
            l.tick(t, |a| a == "grok", &probe, &mut sink);
        }
        assert_eq!(*asked.borrow(), ["grok", "grok"]);
        assert_eq!(sink.0[0][0].agent, "grok");
    }

    #[test]
    fn a_refresh_asks_at_once_but_not_right_after_a_check() {
        let l = AgentLimits::default();
        let mut sink = Rec::default();
        l.request_refresh("codex", T0).unwrap();
        l.tick(T0, |_| false, &|_| reading(5.0), &mut sink);
        assert_eq!(l.current()[0].agent, "codex");
        assert_eq!(
            l.request_refresh("codex", T0 + 10_000),
            Err("next check in 20s".to_string())
        );
        assert!(l.request_refresh("codex", T0 + 30_000).is_ok());
        assert!(l.request_refresh("cursor", T0).is_err());
    }

    #[test]
    fn a_failed_check_keeps_the_numbers_and_a_logout_drops_them() {
        let l = AgentLimits::default();
        let mut sink = Rec::default();
        let codex = |a: &str| a == "codex";
        l.tick(T0, codex, &|_| reading(5.0), &mut sink);
        let failed = |_: &str| Err(ModelsError::Failed);
        l.tick(T0 + GAP_MS, codex, &failed, &mut sink);
        assert_eq!(l.current()[0].observed_ms, T0);
        let out = |_: &str| Err(ModelsError::NotLoggedIn);
        l.tick(T0 + 2 * GAP_MS, codex, &out, &mut sink);
        assert_eq!(l.current(), []);
        assert_eq!(sink.0.len(), 2, "the failure told nobody");
    }

    /// The user's real Codex and Grok Build (no model use):
    /// `cargo test -p hmux-runtime --lib real_agent_limits -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_agent_limits() {
        for agent in AGENTS {
            println!("{agent}: {:?}", probe(agent));
        }
    }
}
