//! `hmux-daemon serve`: start the runtime headless and serve it.

use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use hmux_core::build_id;
use hmux_core::data_lock::DataLock;
use hmux_core::paths::{Paths, SERVER_OWNED};
use hmux_core::settings::Settings;
use hmux_core::store::Store;
use hmux_core::tmux::Tmux;
use hmux_runtime::acp_runtime::{self, app::AppAcpSink};
use hmux_runtime::app_state::{set_own_exe, sidecar_path, AppState, CoreState};
use hmux_runtime::host::Host;
use hmux_runtime::notify::Notifier;
use hmux_runtime::{boot, eventlog, hooks_runtime, hooks_setup, keep_awake, usage_poller, FLAVOR};
use hmux_runtime::{phone_alerts, subagents_runtime, teams_runtime};

use crate::apns::Apns;
use crate::attention::{Attention, Opener, SystemClock};
use crate::host::{AttentionNotifier, DaemonHost, HubNotifier};
use crate::hub::Hub;
use crate::server::{serve, ServerHandle};
use crate::sim::SimHub;
use crate::token::{load_or_create_token, token_path};

pub const DEFAULT_PORT: u16 = 7777;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub port: u16,
    pub data_dir: Option<PathBuf>,
    /// This Mac's own server, which does the app's startup work. A daemon on a
    /// remote server is not.
    pub local: bool,
}

/// `exe`: this binary.
pub fn parse_args(args: &[String], exe: &Path) -> Result<Options> {
    let mut o = Options {
        port: DEFAULT_PORT,
        data_dir: None,
        local: in_app_bundle(&real_path(exe)),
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
            "--local" => o.local = true,
            other => anyhow::bail!("unknown argument {other:?}"),
        }
    }
    Ok(o)
}

/// `exe` with links followed, or as given when that fails.
fn real_path(exe: &Path) -> PathBuf {
    exe.canonicalize().unwrap_or_else(|_| exe.into())
}

/// Whether `exe` is in `<name>.app/Contents/MacOS`.
fn in_app_bundle(exe: &Path) -> bool {
    let mut up = exe.ancestors().skip(1);
    up.next().is_some_and(|d| d.ends_with("MacOS"))
        && up.next().is_some_and(|d| d.ends_with("Contents"))
        && up
            .next()
            .is_some_and(|d| d.extension().is_some_and(|e| e == "app"))
}

/// The data dir this daemon uses (not created). `env`: `HMUX_DATA_DIR`.
pub fn data_dir(o: &Options, env: Option<OsString>) -> Result<PathBuf> {
    Ok(match &o.data_dir {
        Some(d) => d.clone(),
        None => Paths::resolve(env, dirs::data_dir(), FLAVOR)?.data_dir,
    })
}

/// Opens the app with macOS.
struct OpenApp;

impl Opener for OpenApp {
    fn open(&self) {
        eventlog::log("an agent needs the owner: opening hmux");
        let opened = Command::new("/usr/bin/open")
            .args(["-g", "-b", FLAVOR.app_id(), "--args", "--background"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match opened {
            Ok(s) if s.success() => {}
            Ok(s) => eventlog::log(format!("open: {s}")),
            Err(e) => eventlog::log(format!("open: {e}")),
        }
    }
}

/// For a server on a data folder of its own: the installed app is not its app.
struct NoApp;

impl Opener for NoApp {
    fn open(&self) {
        eventlog::log("an agent needs the owner: no app to open for this data folder");
    }
}

/// Whether this server opens the installed app. `env_dir`: `HMUX_DATA_DIR`.
fn opens_app(o: &Options, env_dir: Option<&OsString>) -> bool {
    o.local && o.data_dir.is_none() && env_dir.is_none()
}

pub struct Running {
    pub handle: ServerHandle,
    pub token_file: PathBuf,
    /// Held while the daemon runs: no other hmux uses its data folder.
    pub lock: DataLock,
    state: Arc<AppState>,
}

/// `build` tells two builds of one commit apart, for the update check
/// (scripts/qa-server.sh status).
fn startup_line(data_dir: &std::path::Path, build: Option<&str>) -> String {
    let mut line = format!(
        "daemon startup data_dir {} flavor {}",
        data_dir.display(),
        FLAVOR.as_str()
    );
    if let Some(build) = build.filter(|b| !b.is_empty()) {
        line.push_str(&format!(" build {build}"));
    }
    line
}

/// tmux for a daemon on a remote server: no socket from before a rename.
fn remote_tmux(paths: &Paths, socket_override: Option<OsString>) -> Result<Tmux> {
    let socket = hmux_core::paths::tmux_socket_name_for(socket_override, FLAVOR);
    let tmux = Tmux::new(&socket, paths.tmux_conf.clone())?;
    if let Ok(removed) = tmux.scrub_global_env() {
        if !removed.is_empty() {
            eventlog::log(format!("tmux global env scrubbed: {}", removed.join(" ")));
        }
    }
    Ok(tmux)
}

/// Bring the runtime up, then serve it on 127.0.0.1.
pub fn start(o: &Options) -> Result<Running> {
    // First: the file can be replaced while we run.
    let build = std::env::current_exe().and_then(|e| build_id::of(&e));
    if let Some(exe) = std::env::current_exe().ok().filter(|_| o.local) {
        set_own_exe(real_path(&exe));
    }
    let env_dir = std::env::var_os("HMUX_DATA_DIR").filter(|d| !d.is_empty());
    let opens_app = opens_app(o, env_dir.as_ref());
    // Before anything creates the data folder.
    let data_migration = if o.local {
        boot::migrate_data(FLAVOR, o.data_dir.is_some() || env_dir.is_some())
    } else {
        vec![]
    };
    let paths = Paths::at(&data_dir(o, env_dir)?);
    // Before anything is read or written: a second hmux must do no damage.
    let claim = boot::claim(&paths)?;
    paths.ensure()?;
    eventlog::init(paths.event_log.clone());
    let exe_dir = boot::exe_dir();
    // Agents on a server need `hmux` (`full-run`, `term`) too.
    boot::link_command(&paths, &exe_dir);
    if o.local {
        let owned = paths.data_dir.join(SERVER_OWNED);
        if let Err(e) = std::fs::write(&owned, "") {
            eventlog::log(format!("{} not written: {e}", owned.display()));
        }
    }
    eventlog::log(startup_line(&paths.data_dir, option_env!("HMUX_QA_BUILD")));
    for line in data_migration {
        eventlog::log(line);
    }
    let build = build.unwrap_or_else(|e| {
        eventlog::log(format!("daemon build id unknown: {e}"));
        String::new()
    });
    let token = load_or_create_token(&paths.data_dir)?;
    let token_file = token_path(&paths.data_dir);
    let hub = Arc::new(Hub::default());

    let socket_override = std::env::var_os("HMUX_TMUX_SOCKET");
    let tmux = if o.local {
        boot::open_tmux(&paths, FLAVOR, socket_override)
    } else {
        remote_tmux(&paths, socket_override)
    }
    .context("tmux is required: install it and retry")?;
    let mut store = Store::load(&paths.store)?;
    let death = boot::reconcile_store(&mut store, &tmux)?;
    let settings = Settings::load(&paths.settings);
    if o.local {
        boot::claude_setup(FLAVOR, &paths, &settings, &exe_dir);
    } else {
        let _ = hooks_setup::install_for(FLAVOR, false);
    }

    let attention = o.local.then(|| {
        let opener: Box<dyn Opener> = if opens_app {
            Box::new(OpenApp)
        } else {
            Box::new(NoApp)
        };
        Arc::new(Attention::new(opener, Arc::new(SystemClock)))
    });
    let notifier: Box<dyn Notifier> = match &attention {
        Some(a) => Box::new(AttentionNotifier::new(a.clone())),
        None => Box::new(HubNotifier::new(hub.clone())),
    };
    let core = Arc::new(
        CoreState::new(store, paths, notifier)
            .with_settings(settings)
            .with_local_server(o.local),
    );
    core.arm_recovery(death);
    let hook = sidecar_path().filter(|p| p.is_file());
    *core.board_hook.lock().unwrap_or_else(|e| e.into_inner()) = hook.clone();
    let acp_host = hook.as_ref().map(|h| {
        Arc::new(acp_runtime::host::Host::new(
            tmux.clone(),
            core.paths.data_dir.join("acp"),
            h.clone(),
        ))
    });
    acp_runtime::claude_models::init(FLAVOR);
    let launcher = match &acp_host {
        Some(h) => acp_runtime::host::host_launcher(h.clone(), FLAVOR, core.paths.data_dir.clone()),
        None => {
            eventlog::log("acp host unavailable: hmux-hook missing");
            acp_runtime::app::real_launcher(FLAVOR, core.paths.data_dir.clone())
        }
    };
    core.start_usage_history();

    let mut poller =
        usage_poller::Poller::new(core.clone()).with_min_interval(FLAVOR.usage_min_interval_ms());
    if let Some(p) = hmux_core::usage_desktop::default_path() {
        poller = poller.with_desktop_path(p);
    }
    let poller = Arc::new(poller);
    let state = Arc::new(AppState::new(core.clone(), tmux));
    let host = DaemonHost::with_hub(state.clone(), poller.clone(), hub);
    // A remote server has none: the rules are kept on the user's own machine.
    if o.local {
        boot::start_about_you(host.clone(), &core, FLAVOR);
        boot::start_servers(host.clone(), &core);
        let xcode = || hmux_runtime::simctl::Simctl::find().is_ok();
        let _ = core.sim_probe.set(Box::new(xcode));
    }
    let _ = state.acp.set(acp_runtime::AcpRuntime::new(
        core,
        Arc::new(AppAcpSink(host.clone())),
        launcher,
    ));
    let engine_host = host.clone();
    boot::finish_acp(&host, hook, acp_host, move |e| engine_host.set_engine(e));

    hooks_runtime::start(host.clone(), claim.hooks)?;
    usage_poller::start(host.clone(), poller);
    teams_runtime::start(host.clone());
    subagents_runtime::start(host.clone());
    hmux_runtime::heat::start(host.clone());
    boot::start_session_watch(host.clone());
    let apns = Apns::new(state.core.paths.data_dir.clone());
    phone_alerts::start(host.clone(), Arc::new(apns));
    if o.local {
        keep_awake::hold::start(host.clone());
        hmux_runtime::simulators::start(host.clone());
        phone_alerts::presence::start(host.clone());
        hmux_runtime::agent_setup::fill_at_start(&host);
    }

    let host = match attention {
        Some(a) => {
            a.start()?;
            host.with_attention(a)
        }
        None => host,
    };
    let host = with_sims(host);

    let addr: SocketAddr = ([127, 0, 0, 1], o.port).into();
    let handle = serve(host, addr, token, build).with_context(|| format!("bind {addr}"))?;
    eventlog::log(format!("daemon listening {}", handle.addr()));
    Ok(Running {
        handle,
        token_file,
        lock: claim.lock,
        state,
    })
}

/// Simulators are shown by the helper next to this program, if it is there.
fn with_sims(host: DaemonHost) -> DaemonHost {
    let helper = std::env::current_exe()
        .map(|exe| exe.with_file_name("hmux-sim"))
        .unwrap_or_default();
    if !helper.exists() {
        return host;
    }
    let (paste, gone) = (host.clone(), host.clone());
    host.with_sims(SimHub::new(
        helper,
        Arc::new(move |udid, text| paste.state().sims.ctl()?.paste(udid, text)),
        Arc::new(move |_| drop(hmux_runtime::simulators::refresh(&gone))),
    ))
}

impl Running {
    /// Block until a client asks the server to exit, then let go of panes and
    /// Claude tabs as the app does on quit.
    pub fn wait(self) {
        self.handle.exit_asked(Duration::MAX);
        self.state.detach_all();
        if let Some(rt) = self.state.acp.get() {
            rt.detach_all();
        }
        eventlog::log("daemon exit: panes detached, tmux sessions and Claude tabs left running");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = "/usr/local/bin/hmux-daemon";

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn args_default_and_flags() {
        assert_eq!(
            parse_args(&[], Path::new(EXE)).unwrap(),
            Options {
                port: DEFAULT_PORT,
                data_dir: None,
                local: false,
            }
        );
        let o = parse_args(&a(&["--port", "9", "--data-dir", "/x"]), Path::new(EXE)).unwrap();
        assert_eq!(o.port, 9);
        assert_eq!(o.data_dir, Some("/x".into()));
    }

    #[test]
    fn only_a_local_server_on_the_real_data_folder_opens_the_app() {
        let o = |local, data_dir: Option<&str>| Options {
            port: 1,
            data_dir: data_dir.map(PathBuf::from),
            local,
        };
        assert!(opens_app(&o(true, None), None));
        assert!(!opens_app(&o(true, Some("/x")), None));
        assert!(!opens_app(&o(true, None), Some(&"/x".into())));
        assert!(!opens_app(&o(false, None), None));
    }

    #[test]
    fn data_dir_is_the_flag_or_the_flavour_default_and_is_not_created() {
        let d = tempfile::tempdir().unwrap();
        let want = d.path().join("nope");
        let o = Options {
            port: 1,
            data_dir: Some(want.clone()),
            local: false,
        };
        assert_eq!(data_dir(&o, None).unwrap(), want);
        assert!(!want.exists());
        let o = Options {
            port: 1,
            data_dir: None,
            local: false,
        };
        assert!(data_dir(&o, None).unwrap().is_absolute());
    }

    #[test]
    fn default_data_dir_follows_the_feature() {
        let want = if cfg!(feature = "qa") {
            "hmux-qa"
        } else if cfg!(feature = "dev") {
            "hmux-dev"
        } else {
            "hmux"
        };
        let o = Options {
            port: 1,
            data_dir: None,
            local: false,
        };
        assert_eq!(data_dir(&o, None).unwrap().file_name().unwrap(), want);
        // The shell's own HMUX_DATA_DIR is not read here.
        assert_eq!(data_dir(&o, Some("/x".into())).unwrap(), Path::new("/x"));
    }

    #[test]
    fn local_is_the_flag_or_the_app_bundle() {
        let local = |args: &[&str], exe| parse_args(&a(args), Path::new(exe)).unwrap().local;
        assert!(local(&[], "/A/hmux.app/Contents/MacOS/hmux-daemon"));
        assert!(!local(&[], EXE));
        assert!(local(&["--local"], EXE));
        for exe in [
            "",
            "hmux-daemon",
            "/A/hmux/Contents/MacOS/hmux-daemon",
            "/A/hmux.app/Contents/Resources/hmux-daemon",
            "/A/hmux.app/MacOS/hmux-daemon",
        ] {
            assert!(!local(&[], exe), "{exe:?}");
        }
    }

    #[test]
    fn a_link_into_the_app_bundle_is_local() {
        let d = tempfile::tempdir().unwrap();
        let bundle = d.path().join("hmux.app/Contents/MacOS");
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::write(bundle.join("hmux-daemon"), "").unwrap();
        std::fs::write(d.path().join("other"), "").unwrap();
        let local_via = |target: &Path, name: &str| {
            let link = d.path().join(name);
            std::os::unix::fs::symlink(target, &link).unwrap();
            parse_args(&[], &link).unwrap().local
        };
        assert!(local_via(&bundle.join("hmux-daemon"), "into"));
        assert!(!local_via(&d.path().join("other"), "beside"));
    }

    #[test]
    fn the_startup_line_names_the_build_only_when_there_is_one() {
        let dir = std::path::Path::new("/x y");
        let plain = format!("daemon startup data_dir /x y flavor {}", FLAVOR.as_str());
        assert_eq!(startup_line(dir, None), plain);
        assert_eq!(startup_line(dir, Some("")), plain);
        assert_eq!(startup_line(dir, Some("two")), format!("{plain} build two"));
    }

    #[test]
    fn args_reject_unknown_and_missing() {
        assert!(parse_args(&a(&["--nope"]), Path::new(EXE)).is_err());
        assert!(parse_args(&a(&["--port"]), Path::new(EXE)).is_err());
        assert!(parse_args(&a(&["--port", "x"]), Path::new(EXE)).is_err());
    }
}

#[cfg(test)]
mod service_tests {
    const UNIT: &str = include_str!("service/hmux-daemon.service");
    const PLIST: &str = include_str!("service/com.hmux.daemon.plist");

    #[test]
    fn the_service_files_restart_the_daemon_and_leave_agents_alone() {
        for key in [
            "Restart=always",
            "KillMode=process",
            "ExecStart=@BIN@ serve --port @PORT@",
            "WantedBy=default.target",
        ] {
            assert!(UNIT.contains(key), "systemd unit lacks {key}");
        }
        for key in [
            "<key>KeepAlive</key>",
            "<key>RunAtLoad</key>",
            "<key>AbandonProcessGroup</key>",
            "@BIN@",
            "@PORT@",
        ] {
            assert!(PLIST.contains(key), "launchd plist lacks {key}");
        }
    }

    #[test]
    fn neither_service_binds_beyond_loopback_or_names_a_host() {
        for f in [UNIT, PLIST] {
            assert!(!f.contains("0.0.0.0") && !f.contains("--bind") && !f.contains("--host"));
        }
    }
}
