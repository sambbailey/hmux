//! `hmux-daemon serve`: start the runtime headless and serve it.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use hmux_core::paths::Paths;
use hmux_core::settings::Settings;
use hmux_core::store::Store;
use hmux_core::tmux::Tmux;
use hmux_runtime::acp_runtime::{self, app::AppAcpSink};
use hmux_runtime::app_state::{AppState, CoreState};
use hmux_runtime::notify::{Banner, Notifier};
use hmux_runtime::{boot, eventlog, hooks_runtime, hooks_setup, usage_poller, FLAVOR};
use hmux_runtime::{subagents_runtime, teams_runtime};

use crate::host::DaemonHost;
use crate::server::{serve, ServerHandle};
use crate::token::{load_or_create_token, token_path};

pub const DEFAULT_PORT: u16 = 7777;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub port: u16,
    pub data_dir: Option<PathBuf>,
}

/// No desktop to show a banner on: log it.
struct LogNotifier;

impl Notifier for LogNotifier {
    fn request_permission(&self) {}
    fn notify(&self, b: Banner) {
        eventlog::log(format!("notify {}: {} {}", b.agent_id, b.title, b.body));
    }
}

pub fn parse_args(args: &[String]) -> Result<Options> {
    let mut o = Options {
        port: DEFAULT_PORT,
        data_dir: None,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--port" => {
                let v = it.next().context("--port needs a value")?;
                o.port = v.parse().with_context(|| format!("bad port {v:?}"))?;
            }
            "--data-dir" => {
                o.data_dir = Some(it.next().context("--data-dir needs a value")?.into());
            }
            other => anyhow::bail!("unknown argument {other:?}"),
        }
    }
    Ok(o)
}

pub struct Running {
    pub handle: ServerHandle,
    pub token_file: PathBuf,
}

/// Bring the runtime up, then serve it on 127.0.0.1.
pub fn start(o: &Options) -> Result<Running> {
    let paths = match &o.data_dir {
        Some(d) => Paths::at(d),
        None => Paths::from_env_for(FLAVOR)?,
    };
    paths.ensure()?;
    eventlog::init(paths.event_log.clone());
    eventlog::log(format!(
        "daemon startup data_dir {} flavor {}",
        paths.data_dir.display(),
        FLAVOR.as_str()
    ));
    let token = load_or_create_token(&paths.data_dir)?;
    let token_file = token_path(&paths.data_dir);

    let socket =
        hmux_core::paths::tmux_socket_name_for(std::env::var_os("HMUX_TMUX_SOCKET"), FLAVOR);
    let tmux = Tmux::new(&socket, paths.tmux_conf.clone())
        .context("tmux is required: install it and retry")?;
    if let Ok(removed) = tmux.scrub_global_env() {
        if !removed.is_empty() {
            eventlog::log(format!("tmux global env scrubbed: {}", removed.join(" ")));
        }
    }
    let mut store = Store::load(&paths.store)?;
    boot::reconcile_store(&mut store, &tmux)?;
    let _ = hooks_setup::install_for(FLAVOR, false);

    let settings = Settings::load(&paths.settings);
    let core =
        Arc::new(CoreState::new(store, paths, Box::new(LogNotifier)).with_settings(settings));
    let hook = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("hmux-hook")))
        .filter(|p| p.is_file());
    *core.board_hook.lock().unwrap_or_else(|e| e.into_inner()) = hook.clone();
    let acp_host = hook.as_ref().map(|h| {
        Arc::new(acp_runtime::host::Host::new(
            tmux.clone(),
            core.paths.data_dir.join("acp"),
            h.clone(),
        ))
    });
    let launcher = match &acp_host {
        Some(h) => acp_runtime::host::host_launcher(h.clone(), FLAVOR),
        None => {
            eventlog::log("acp host unavailable: hmux-hook missing");
            acp_runtime::app::real_launcher(FLAVOR)
        }
    };
    core.start_usage_history();

    let mut poller = usage_poller::Poller::new(core.clone());
    if let Some(p) = hmux_core::usage_desktop::default_path() {
        poller = poller.with_desktop_path(p);
    }
    let poller = Arc::new(poller);
    let state = Arc::new(AppState::new(core.clone(), tmux));
    let host = DaemonHost::new(state.clone(), poller.clone());
    let _ = state.acp.set(acp_runtime::AcpRuntime::new(
        core,
        Arc::new(AppAcpSink(host.clone())),
        launcher,
    ));
    let engine_host = host.clone();
    boot::finish_acp(&host, hook, acp_host, move |e| engine_host.set_engine(e));

    hooks_runtime::start(host.clone())?;
    usage_poller::start(host.clone(), poller);
    teams_runtime::start(host.clone());
    subagents_runtime::start(host.clone());
    boot::start_session_watch(host.clone());

    let addr: SocketAddr = ([127, 0, 0, 1], o.port).into();
    let handle = serve(host, addr, token).with_context(|| format!("bind {addr}"))?;
    eventlog::log(format!("daemon listening {}", handle.addr()));
    Ok(Running { handle, token_file })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn args_default_and_flags() {
        assert_eq!(
            parse_args(&[]).unwrap(),
            Options {
                port: DEFAULT_PORT,
                data_dir: None
            }
        );
        let o = parse_args(&a(&["--port", "9", "--data-dir", "/x"])).unwrap();
        assert_eq!(o.port, 9);
        assert_eq!(o.data_dir, Some("/x".into()));
    }

    #[test]
    fn args_reject_unknown_and_missing() {
        assert!(parse_args(&a(&["--nope"])).is_err());
        assert!(parse_args(&a(&["--port"])).is_err());
        assert!(parse_args(&a(&["--port", "x"])).is_err());
    }
}
