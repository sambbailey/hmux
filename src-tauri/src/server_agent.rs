//! Installs the bundled hmux-daemon as a launchd agent: the bundled plist
//! registered with SMAppService. Test runs write their own plist in
//! ~/Library/LaunchAgents instead.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context};

use crate::{eventlog, FLAVOR};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    SmApp,
    Plist,
}

pub struct Spec {
    pub label: String,
    pub bin: PathBuf,
    pub port: u16,
    pub data_dir: PathBuf,
    /// Set for test runs only; launchd does not pass the app's environment on.
    pub tmux_socket: Option<String>,
    pub log: PathBuf,
}

pub fn install(m: Method, s: &Spec) -> anyhow::Result<()> {
    match m {
        Method::Plist => install_plist(&System, &agents_dir()?, s, BOOTSTRAP_PAUSE),
        Method::SmApp => install_smapp(&smapp::Agent::new(&s.label)?, &System, s, BOOTSTRAP_PAUSE),
    }
}

pub fn uninstall(m: Method, s: &Spec) -> anyhow::Result<()> {
    match m {
        Method::Plist => uninstall_plist(&System, &agents_dir()?, &s.label, BOOTSTRAP_PAUSE),
        Method::SmApp => unregister(&smapp::Agent::new(&s.label)?),
    }
}

/// Whether SMAppService has the agent registered, switched on or not.
pub fn smapp_registered(label: &str) -> bool {
    smapp::Agent::new(label).is_ok_and(|svc| registered(&svc))
}

/// Whether the agent waits for the owner to allow it in Login Items.
pub fn smapp_needs_approval(label: &str) -> bool {
    smapp::Agent::new(label).is_ok_and(|svc| svc.status() == Status::RequiresApproval)
}

/// System Settings › General › Login Items.
pub fn open_login_items() {
    smapp::open_login_items();
}

/// Whether nothing is left of the agent: no job in launchd and no SMAppService
/// registration.
pub fn gone(label: &str) -> bool {
    match smapp::Agent::new(label) {
        Ok(svc) => gone_with(&System, &svc, label),
        // Without the class there is nothing to be registered with.
        Err(_) => no_job(&System, label),
    }
}

// ---- the plist ----

pub fn plist(s: &Spec) -> String {
    let path = |p: &Path| escape(&p.to_string_lossy());
    let args: String = [
        path(&s.bin),
        "serve".into(),
        "--port".into(),
        s.port.to_string(),
        "--data-dir".into(),
        path(&s.data_dir),
    ]
    .iter()
    .map(|a| format!("\t\t<string>{a}</string>\n"))
    .collect();
    let env = s.tmux_socket.as_ref().map_or_else(String::new, |socket| {
        format!(
            "\t<key>EnvironmentVariables</key>\n\t<dict>\n\t\t<key>HMUX_TMUX_SOCKET</key>\n\t\t<string>{}</string>\n\t</dict>\n",
            escape(socket)
        )
    });
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{label}</string>
	<key>ProgramArguments</key>
	<array>
{args}	</array>
{env}	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<true/>
	<key>AbandonProcessGroup</key>
	<true/>
	<key>ProcessType</key>
	<string>Interactive</string>
	<key>AssociatedBundleIdentifiers</key>
	<string>{app}</string>
	<key>StandardOutPath</key>
	<string>{log}</string>
	<key>StandardErrorPath</key>
	<string>{log}</string>
</dict>
</plist>
"#,
        label = escape(&s.label),
        app = FLAVOR.app_id(),
        log = path(&s.log),
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn plist_file(dir: &Path, label: &str) -> PathBuf {
    dir.join(format!("{label}.plist"))
}

/// Whether our own plist is in ~/Library/LaunchAgents.
pub fn plist_exists(s: &Spec) -> bool {
    agents_dir().is_ok_and(|dir| plist_file(&dir, &s.label).exists())
}

fn differs(dir: &Path, s: &Spec) -> bool {
    std::fs::read_to_string(plist_file(dir, &s.label)).ok() != Some(plist(s))
}

/// Writes only when the content differs. Whether it wrote.
pub fn write_plist(dir: &Path, s: &Spec) -> anyhow::Result<bool> {
    if !differs(dir, s) {
        return Ok(false);
    }
    let file = plist_file(dir, &s.label);
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    std::fs::write(&file, plist(s)).with_context(|| format!("write {}", file.display()))?;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644))
        .with_context(|| format!("set the mode of {}", file.display()))?;
    Ok(true)
}

fn agents_dir() -> anyhow::Result<PathBuf> {
    Ok(dirs::home_dir()
        .context("no home folder")?
        .join("Library/LaunchAgents"))
}

// ---- launchctl ----

/// A launchctl call that failed, with launchctl's own message.
struct Failed {
    code: Option<i32>,
    message: String,
}

trait Launchctl {
    /// Errs when launchd cannot say.
    fn loaded(&self, label: &str) -> anyhow::Result<bool>;
    fn bootstrap(&self, file: &Path) -> Result<(), Failed>;
    fn bootout(&self, label: &str) -> Result<(), Failed>;
}

struct System;

fn domain() -> String {
    // SAFETY: getuid cannot fail.
    format!("gui/{}", unsafe { libc::getuid() })
}

fn launchctl(command: &mut Command) -> Result<(), Failed> {
    let out = command.output().map_err(|e| Failed {
        code: None,
        message: format!("launchctl: {e}"),
    })?;
    if out.status.success() {
        return Ok(());
    }
    Err(Failed {
        code: out.status.code(),
        message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
    })
}

impl Launchctl for System {
    fn loaded(&self, label: &str) -> anyhow::Result<bool> {
        let target = format!("{}/{label}", domain());
        printed(launchctl(
            Command::new("/bin/launchctl").args(["print", &target]),
        ))
    }

    fn bootstrap(&self, file: &Path) -> Result<(), Failed> {
        launchctl(
            Command::new("/bin/launchctl")
                .args(["bootstrap", &domain()])
                .arg(file),
        )
    }

    fn bootout(&self, label: &str) -> Result<(), Failed> {
        let target = format!("{}/{label}", domain());
        launchctl(Command::new("/bin/launchctl").args(["bootout", &target]))
    }
}

/// launchctl's "Could not find service".
const NO_SUCH_SERVICE: i32 = 113;

/// What `launchctl print` said about a job.
fn printed(result: Result<(), Failed>) -> anyhow::Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(e) if e.code == Some(NO_SUCH_SERVICE) => Ok(false),
        Err(e) => match e.code {
            Some(code) => bail!("launchctl print failed ({code}): {}", e.message),
            None => bail!(e.message),
        },
    }
}

/// While the job bootout stopped is still going away, bootstrap fails with
/// EIO or EALREADY.
const STILL_GOING: [i32; 2] = [5, 37];
/// bootout's EINPROGRESS: the job is on its way out.
const IN_PROGRESS: i32 = 36;
const BOOTSTRAP_TRIES: usize = 25;
const BOOTSTRAP_PAUSE: Duration = Duration::from_millis(200);
/// How often an uninstall looks whether the job is gone: 5 s in all.
const GONE_TRIES: u32 = 25;

fn bootout(l: &dyn Launchctl, label: &str) -> anyhow::Result<()> {
    match l.bootout(label) {
        Err(e) if e.code != Some(IN_PROGRESS) => {
            if l.loaded(label).with_context(|| e.message.clone())? {
                bail!(e.message);
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn bootstrap(l: &dyn Launchctl, file: &Path, pause: Duration) -> anyhow::Result<()> {
    let mut tries = 1;
    loop {
        match l.bootstrap(file) {
            Ok(()) => return Ok(()),
            Err(e)
                if tries < BOOTSTRAP_TRIES && e.code.is_some_and(|c| STILL_GOING.contains(&c)) =>
            {
                tries += 1;
                std::thread::sleep(pause);
            }
            Err(e) => bail!(e.message),
        }
    }
}

fn install_plist(l: &dyn Launchctl, dir: &Path, s: &Spec, pause: Duration) -> anyhow::Result<()> {
    let changed = differs(dir, s);
    let loaded = l.loaded(&s.label)?;
    if loaded && !changed {
        return Ok(());
    }
    // Before writing: if this fails, the next install still sees a change.
    if loaded {
        bootout(l, &s.label)?;
    }
    write_plist(dir, s)?;
    bootstrap(l, &plist_file(dir, &s.label), pause)
}

/// Returns once the label is free for another job. The plist goes last: if
/// this fails, the next start still sees it and tries again.
fn uninstall_plist(
    l: &dyn Launchctl,
    dir: &Path,
    label: &str,
    pause: Duration,
) -> anyhow::Result<()> {
    if l.loaded(label)? {
        bootout(l, label)?;
        let mut tries = 0;
        while l.loaded(label)? {
            tries += 1;
            if tries > GONE_TRIES {
                bail!("{label} is still loaded 5 s after its bootout");
            }
            std::thread::sleep(pause);
        }
    }
    let file = plist_file(dir, label);
    match std::fs::remove_file(&file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("remove {}", file.display()))
        }
        _ => Ok(()),
    }
}

/// Whether launchd is sure it has no such job.
fn no_job(l: &dyn Launchctl, label: &str) -> bool {
    match l.loaded(label) {
        Ok(loaded) => !loaded,
        Err(e) => {
            eventlog::log(format!("server: {e:#}"));
            false
        }
    }
}

fn gone_with(l: &dyn Launchctl, svc: &dyn Service, label: &str) -> bool {
    no_job(l, label) && !registered(svc)
}

// ---- SMAppService ----

#[derive(Clone, Copy, PartialEq)]
enum Status {
    NotRegistered,
    Enabled,
    RequiresApproval,
    NotFound,
}

trait Service {
    fn status(&self) -> Status;
    fn register(&self) -> anyhow::Result<()>;
    fn unregister(&self) -> anyhow::Result<()>;
}

fn switched_off() -> String {
    format!(
        "{} is switched off in System Settings > Login Items",
        FLAVOR.product_name()
    )
}

fn install_smapp(
    svc: &dyn Service,
    l: &dyn Launchctl,
    s: &Spec,
    pause: Duration,
) -> anyhow::Result<()> {
    if s.tmux_socket.is_some() {
        bail!("SMAppService runs the bundled plist, which cannot set a tmux socket");
    }
    register(svc, l, &s.label, pause)
}

/// SMAppService can say Enabled when launchd has no job (seen after our own
/// plist job under the same label was removed). Only a new registration
/// brings it back. A running job is left alone, and so is one launchd cannot
/// be asked about.
fn register(
    svc: &dyn Service,
    l: &dyn Launchctl,
    label: &str,
    pause: Duration,
) -> anyhow::Result<()> {
    let mut refused = None;
    match svc.status() {
        Status::Enabled => {
            if l.loaded(label)? {
                return Ok(());
            }
            // Refused or not, registering is what can bring the job back.
            if let Err(e) = svc.unregister() {
                eventlog::log(format!("server: unregistering {label}: {e:#}"));
                refused = Some(format!("unregistering {label} was refused: {e:#}"));
            }
        }
        Status::RequiresApproval => bail!(switched_off()),
        _ => {}
    }
    let result = svc.register();
    if svc.status() == Status::RequiresApproval {
        bail!(switched_off());
    }
    match refused {
        Some(refused) => result.context(refused)?,
        None => result?,
    }
    // launchd can take a moment to have the job, or to answer.
    let mut failed = None;
    for tries in 0..=GONE_TRIES {
        if tries > 0 {
            std::thread::sleep(pause);
        }
        match l.loaded(label) {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(e) => failed = Some(e),
        }
    }
    match failed {
        Some(e) => Err(e),
        None => bail!("{label} is still not loaded 5 s after registering it"),
    }
}

fn registered(svc: &dyn Service) -> bool {
    matches!(svc.status(), Status::Enabled | Status::RequiresApproval)
}

fn unregister(svc: &dyn Service) -> anyhow::Result<()> {
    match svc.status() {
        Status::NotRegistered | Status::NotFound => Ok(()),
        _ => svc.unregister(),
    }
}

mod smapp {
    use anyhow::anyhow;
    use objc2::rc::Retained;
    use objc2::runtime::AnyClass;
    use objc2_foundation::{NSError, NSString};
    use objc2_service_management::{SMAppService, SMAppServiceStatus};

    use super::{Service, Status};

    pub struct Agent(Retained<SMAppService>);

    impl Agent {
        /// The bundled `Contents/Library/LaunchAgents/<label>.plist`.
        pub fn new(label: &str) -> anyhow::Result<Agent> {
            // The app runs on older systems than the class does.
            if AnyClass::get(c"SMAppService").is_none() {
                return Err(anyhow!("SMAppService needs macOS 13 or later"));
            }
            let name = NSString::from_str(&format!("{label}.plist"));
            // SAFETY: the class exists and takes any string.
            Ok(Agent(unsafe {
                SMAppService::agentServiceWithPlistName(&name)
            }))
        }
    }

    pub fn open_login_items() {
        // The app runs on older systems than the class does.
        if AnyClass::get(c"SMAppService").is_some() {
            // SAFETY: the class exists and the method takes nothing.
            unsafe { SMAppService::openSystemSettingsLoginItems() };
        }
    }

    fn message(e: Retained<NSError>) -> anyhow::Error {
        anyhow!("{}", e.localizedDescription())
    }

    impl Service for Agent {
        fn status(&self) -> Status {
            // SAFETY: a plain property read.
            match unsafe { self.0.status() } {
                SMAppServiceStatus::Enabled => Status::Enabled,
                SMAppServiceStatus::RequiresApproval => Status::RequiresApproval,
                SMAppServiceStatus::NotRegistered => Status::NotRegistered,
                _ => Status::NotFound,
            }
        }

        fn register(&self) -> anyhow::Result<()> {
            // SAFETY: no arguments beyond the error out-pointer.
            unsafe { self.0.registerAndReturnError() }.map_err(message)
        }

        fn unregister(&self) -> anyhow::Result<()> {
            // SAFETY: as above.
            unsafe { self.0.unregisterAndReturnError() }.map_err(message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::PermissionsExt;

    fn spec() -> Spec {
        Spec {
            label: "com.hmux.app.qa.server".into(),
            bin: "/Applications/hmux QA.app/Contents/MacOS/hmux-daemon".into(),
            port: 47602,
            data_dir: "/tmp/hmux-qa-data".into(),
            tmux_socket: None,
            log: "/tmp/hmux-qa-data/server.log".into(),
        }
    }

    /// `key` of the plist file, read back by plutil, as JSON.
    fn extract(file: &Path, key: &str) -> Option<serde_json::Value> {
        let out = std::process::Command::new("/usr/bin/plutil")
            .args(["-extract", key, "json", "-o", "-"])
            .arg(file)
            .output()
            .unwrap();
        out.status
            .success()
            .then(|| serde_json::from_slice(&out.stdout).unwrap())
    }

    fn raw(file: &Path, key: &str) -> String {
        let out = std::process::Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(file)
            .output()
            .unwrap();
        assert!(out.status.success(), "{key} is missing");
        String::from_utf8(out.stdout)
            .unwrap()
            .trim_end()
            .to_string()
    }

    fn written(s: &Spec) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        write_plist(dir.path(), s).unwrap();
        let file = dir.path().join(format!("{}.plist", s.label));
        (dir, file)
    }

    #[test]
    fn the_plist_runs_the_bundled_daemon() {
        let s = spec();
        let (_dir, file) = written(&s);
        assert_eq!(
            extract(&file, "ProgramArguments").unwrap(),
            serde_json::json!([
                "/Applications/hmux QA.app/Contents/MacOS/hmux-daemon",
                "serve",
                "--port",
                "47602",
                "--data-dir",
                "/tmp/hmux-qa-data"
            ])
        );
        for key in ["RunAtLoad", "KeepAlive", "AbandonProcessGroup"] {
            assert_eq!(raw(&file, key), "true", "{key}");
        }
        assert_eq!(raw(&file, "ProcessType"), "Interactive");
        assert_eq!(raw(&file, "Label"), s.label);
        assert_eq!(
            raw(&file, "StandardOutPath"),
            "/tmp/hmux-qa-data/server.log"
        );
        assert_eq!(
            raw(&file, "StandardErrorPath"),
            "/tmp/hmux-qa-data/server.log"
        );
        assert_eq!(raw(&file, "AssociatedBundleIdentifiers"), FLAVOR.app_id());
        assert!(!plist(&s).to_lowercase().contains("token"));
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);
    }

    #[test]
    fn paths_are_escaped() {
        let mut s = spec();
        s.data_dir = "/tmp/a & b <c>".into();
        let (_dir, file) = written(&s);
        assert_eq!(
            extract(&file, "ProgramArguments").unwrap()[5],
            "/tmp/a & b <c>"
        );
    }

    #[test]
    fn a_test_run_gets_its_own_tmux_socket() {
        let (_dir, file) = written(&spec());
        assert_eq!(extract(&file, "EnvironmentVariables"), None);
        let mut s = spec();
        s.tmux_socket = Some("hmux-test-1".into());
        let (_dir, file) = written(&s);
        assert_eq!(
            extract(&file, "EnvironmentVariables").unwrap(),
            serde_json::json!({ "HMUX_TMUX_SOCKET": "hmux-test-1" })
        );
    }

    #[test]
    fn a_moved_app_rewrites_the_plist() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = spec();
        assert!(write_plist(dir.path(), &s).unwrap());
        assert!(!write_plist(dir.path(), &s).unwrap());
        s.bin = "/elsewhere/hmux-daemon".into();
        assert!(write_plist(dir.path(), &s).unwrap());
    }

    /// The bundled plist is a fixed file: it must agree with the flavour.
    #[test]
    fn the_bundled_plist_matches_the_flavour() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("launchd")
            .join(format!("{}.plist", FLAVOR.server_label()));
        assert_eq!(raw(&file, "Label"), FLAVOR.server_label());
        assert_eq!(raw(&file, "BundleProgram"), "Contents/MacOS/hmux-daemon");
        assert_eq!(
            extract(&file, "ProgramArguments").unwrap(),
            serde_json::json!([
                "hmux-daemon",
                "serve",
                "--port",
                FLAVOR.server_port().to_string()
            ])
        );
        for key in ["RunAtLoad", "KeepAlive", "AbandonProcessGroup"] {
            assert_eq!(raw(&file, key), "true", "{key}");
        }
        assert_eq!(raw(&file, "ProcessType"), "Interactive");
    }

    #[derive(Default)]
    struct FakeLaunchctl {
        loaded: Cell<bool>,
        /// Failures the next bootstraps return, in order.
        failures: RefCell<Vec<i32>>,
        /// How many more times a job is reported after its bootout.
        lingers: Cell<usize>,
        /// How many looks before a registered job is reported.
        arrives: Cell<usize>,
        /// `loaded` cannot say.
        unreadable: Cell<bool>,
        /// How many more looks fail.
        flaky: Cell<usize>,
        calls: RefCell<Vec<&'static str>>,
    }

    impl Launchctl for FakeLaunchctl {
        fn loaded(&self, _label: &str) -> anyhow::Result<bool> {
            anyhow::ensure!(!self.unreadable.get(), "Could not read the domain");
            let flaky = self.flaky.get();
            if flaky > 0 {
                self.flaky.set(flaky - 1);
                anyhow::bail!("Could not read the domain");
            }
            let wait = self.arrives.get();
            if wait > 0 {
                self.arrives.set(wait - 1);
                return Ok(false);
            }
            let left = self.lingers.get();
            if !self.loaded.get() && left > 0 {
                self.lingers.set(left - 1);
                return Ok(true);
            }
            Ok(self.loaded.get())
        }
        fn bootstrap(&self, file: &Path) -> Result<(), Failed> {
            assert!(file.is_file(), "bootstrap before the plist was written");
            self.calls.borrow_mut().push("bootstrap");
            let mut failures = self.failures.borrow_mut();
            if !failures.is_empty() {
                let code = failures.remove(0);
                return Err(Failed {
                    code: Some(code),
                    message: format!("Bootstrap failed: {code}"),
                });
            }
            self.loaded.set(true);
            Ok(())
        }
        fn bootout(&self, _label: &str) -> Result<(), Failed> {
            self.calls.borrow_mut().push("bootout");
            self.loaded.set(false);
            Ok(())
        }
    }

    fn install_with(l: &FakeLaunchctl, dir: &Path, s: &Spec) -> anyhow::Result<()> {
        install_plist(l, dir, s, Duration::ZERO)
    }

    #[test]
    fn installing_loads_once_and_reloads_only_a_changed_plist() {
        let dir = tempfile::tempdir().unwrap();
        let l = FakeLaunchctl::default();
        let mut s = spec();
        install_with(&l, dir.path(), &s).unwrap();
        assert_eq!(l.calls.take(), ["bootstrap"]);
        install_with(&l, dir.path(), &s).unwrap();
        assert!(l.calls.take().is_empty());
        s.bin = "/elsewhere/hmux-daemon".into();
        install_with(&l, dir.path(), &s).unwrap();
        assert_eq!(l.calls.take(), ["bootout", "bootstrap"]);
        // Written before, but not loaded (a failed or removed job).
        l.loaded.set(false);
        install_with(&l, dir.path(), &s).unwrap();
        assert_eq!(l.calls.take(), ["bootstrap"]);
    }

    #[test]
    fn a_job_still_going_away_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let l = FakeLaunchctl::default();
        l.failures.replace(vec![5, 37]);
        install_with(&l, dir.path(), &spec()).unwrap();
        assert_eq!(l.calls.take(), ["bootstrap"; 3]);
    }

    #[test]
    fn a_bootstrap_that_keeps_failing_reports_launchctl() {
        let dir = tempfile::tempdir().unwrap();
        let l = FakeLaunchctl::default();
        l.failures.replace(vec![5; 100]);
        let err = install_with(&l, dir.path(), &spec()).unwrap_err();
        assert_eq!(err.to_string(), "Bootstrap failed: 5");
        assert_eq!(l.calls.take().len(), BOOTSTRAP_TRIES);
        // Any other failure is not retried.
        l.failures.replace(vec![78]);
        let err = install_with(&l, dir.path(), &spec()).unwrap_err();
        assert_eq!(err.to_string(), "Bootstrap failed: 78");
        assert_eq!(l.calls.take().len(), 1);
    }

    #[test]
    fn uninstalling_removes_only_its_own_plist() {
        let dir = tempfile::tempdir().unwrap();
        let l = FakeLaunchctl::default();
        let s = spec();
        uninstall_plist(&l, dir.path(), &s.label, Duration::ZERO).unwrap();
        assert!(l.calls.take().is_empty());

        let other = dir.path().join("com.example.other.plist");
        std::fs::write(&other, "x").unwrap();
        install_with(&l, dir.path(), &s).unwrap();
        l.calls.take();
        uninstall_plist(&l, dir.path(), &s.label, Duration::ZERO).unwrap();
        assert_eq!(l.calls.take(), ["bootout"]);
        assert!(other.exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn uninstalling_waits_until_the_label_is_free() {
        let dir = tempfile::tempdir().unwrap();
        let s = spec();
        let l = FakeLaunchctl::default();
        let uninstall = || uninstall_plist(&l, dir.path(), &s.label, Duration::ZERO);
        install_with(&l, dir.path(), &s).unwrap();
        l.lingers.set(3);
        uninstall().unwrap();
        assert_eq!(l.lingers.get(), 0);
        assert!(!plist_file(dir.path(), &s.label).exists());

        // Never free: an error, and the plist stays so that the next start
        // tries again.
        install_with(&l, dir.path(), &s).unwrap();
        l.lingers.set(1000);
        let err = uninstall().unwrap_err().to_string();
        assert!(err.contains(&s.label), "{err}");
        assert!(plist_file(dir.path(), &s.label).exists());
        assert_eq!(BOOTSTRAP_PAUSE * GONE_TRIES, Duration::from_secs(5));
    }

    struct FakeService<'a> {
        status: Cell<Status>,
        /// Status after a register, and whether it fails.
        register: (Status, bool),
        /// Where a register that leaves it enabled puts the job.
        launchd: Option<&'a FakeLaunchctl>,
        refuses_unregister: bool,
        calls: RefCell<Vec<&'static str>>,
    }

    impl Service for FakeService<'_> {
        fn status(&self) -> Status {
            self.status.get()
        }
        fn register(&self) -> anyhow::Result<()> {
            self.calls.borrow_mut().push("register");
            self.status.set(self.register.0);
            anyhow::ensure!(!self.register.1, "not permitted");
            if let Some(l) = self.launchd {
                l.loaded.set(self.register.0 == Status::Enabled);
            }
            Ok(())
        }
        fn unregister(&self) -> anyhow::Result<()> {
            self.calls.borrow_mut().push("unregister");
            anyhow::ensure!(!self.refuses_unregister, "not permitted");
            self.status.set(Status::NotRegistered);
            Ok(())
        }
    }

    fn service<'a>(now: Status, register: (Status, bool)) -> FakeService<'a> {
        FakeService {
            status: Cell::new(now),
            register,
            launchd: None,
            refuses_unregister: false,
            calls: RefCell::default(),
        }
    }

    fn register_with(svc: &FakeService, l: &FakeLaunchctl) -> anyhow::Result<()> {
        register(svc, l, &spec().label, Duration::ZERO)
    }

    #[test]
    fn registers_only_when_it_is_not_enabled() {
        for now in [Status::NotRegistered, Status::NotFound] {
            let l = FakeLaunchctl::default();
            let mut svc = service(now, (Status::Enabled, false));
            svc.launchd = Some(&l);
            register_with(&svc, &l).unwrap();
            assert_eq!(svc.calls.take(), ["register"]);
            register_with(&svc, &l).unwrap();
            assert!(svc.calls.take().is_empty());
        }
    }

    #[test]
    fn enabled_without_a_job_is_registered_again() {
        let l = FakeLaunchctl::default();
        let mut svc = service(Status::Enabled, (Status::Enabled, false));
        svc.launchd = Some(&l);
        register_with(&svc, &l).unwrap();
        assert_eq!(svc.calls.take(), ["unregister", "register"]);
        assert!(l.loaded.get());

        // launchd can take a moment to have it.
        l.loaded.set(false);
        l.arrives.set(4);
        register_with(&svc, &l).unwrap();
        assert_eq!(l.arrives.get(), 0);
    }

    #[test]
    fn a_job_that_never_loads_is_an_error() {
        let l = FakeLaunchctl::default();
        let svc = service(Status::Enabled, (Status::Enabled, false));
        let err = register_with(&svc, &l).unwrap_err().to_string();
        assert_eq!(svc.calls.take(), ["unregister", "register"]);
        assert!(err.contains(&spec().label), "{err}");
        assert!(err.contains("not loaded"), "{err}");
    }

    #[test]
    fn a_switched_off_item_says_where_to_switch_it_on() {
        let want = switched_off();
        let l = FakeLaunchctl::default();
        let off = Status::RequiresApproval;
        for svc in [
            service(off, (off, false)),
            service(Status::NotRegistered, (off, false)),
            service(Status::NotRegistered, (off, true)),
            service(Status::Enabled, (off, false)),
        ] {
            assert_eq!(register_with(&svc, &l).unwrap_err().to_string(), want);
        }
        let svc = service(Status::NotFound, (Status::NotFound, true));
        assert_eq!(
            register_with(&svc, &l).unwrap_err().to_string(),
            "not permitted"
        );
    }

    #[test]
    fn registered_is_enabled_or_waiting_for_approval() {
        for (now, want) in [
            (Status::Enabled, true),
            (Status::RequiresApproval, true),
            (Status::NotRegistered, false),
            (Status::NotFound, false),
        ] {
            let svc = service(now, (now, false));
            assert_eq!(registered(&svc), want);
        }
    }

    #[test]
    fn unregistering_nothing_succeeds() {
        for now in [Status::NotRegistered, Status::NotFound] {
            let svc = service(now, (now, false));
            unregister(&svc).unwrap();
            assert!(svc.calls.take().is_empty());
        }
        for now in [Status::Enabled, Status::RequiresApproval] {
            let svc = service(now, (now, false));
            unregister(&svc).unwrap();
            assert_eq!(svc.calls.take(), ["unregister"]);
        }
    }

    #[test]
    fn gone_needs_no_job_and_no_registration() {
        for (loaded, now, want) in [
            (false, Status::NotRegistered, true),
            (false, Status::NotFound, true),
            (true, Status::NotRegistered, false),
            (false, Status::Enabled, false),
            (false, Status::RequiresApproval, false),
        ] {
            let l = FakeLaunchctl::default();
            l.loaded.set(loaded);
            let svc = service(now, (now, false));
            assert_eq!(gone_with(&l, &svc, &spec().label), want);
        }
    }

    #[test]
    fn smapp_refuses_a_test_run() {
        let mut s = spec();
        s.tmux_socket = Some("hmux-test-1".into());
        let l = FakeLaunchctl::default();
        let svc = service(Status::NotRegistered, (Status::Enabled, false));
        let err = install_smapp(&svc, &l, &s, Duration::ZERO).unwrap_err();
        assert!(err.to_string().contains("tmux socket"), "{err}");
        assert!(svc.calls.take().is_empty());
    }

    #[test]
    fn only_no_such_service_means_not_loaded() {
        let failed = |code, message: &str| {
            Err(Failed {
                code,
                message: message.into(),
            })
        };
        assert!(printed(Ok(())).unwrap());
        assert!(!printed(failed(Some(113), "Could not find service")).unwrap());
        for code in [Some(1), Some(125), None] {
            let err = printed(failed(code, "Domain does not support it")).unwrap_err();
            let err = format!("{err:#}");
            assert!(err.contains("Domain does not support it"), "{err}");
        }
    }

    #[test]
    fn an_unreadable_launchd_leaves_the_registration_alone() {
        let l = FakeLaunchctl::default();
        l.unreadable.set(true);
        let svc = service(Status::Enabled, (Status::Enabled, false));
        let err = register_with(&svc, &l).unwrap_err();
        assert!(format!("{err:#}").contains("Could not read the domain"));
        assert!(svc.calls.take().is_empty());
    }

    #[test]
    fn an_unreadable_launchd_changes_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let s = spec();
        let l = FakeLaunchctl::default();
        install_with(&l, dir.path(), &s).unwrap();
        l.calls.take();
        l.unreadable.set(true);
        assert!(install_with(&l, dir.path(), &s).is_err());
        assert!(uninstall_plist(&l, dir.path(), &s.label, Duration::ZERO).is_err());
        assert!(plist_file(dir.path(), &s.label).exists());
        assert!(l.calls.take().is_empty());
        let svc = service(Status::NotRegistered, (Status::NotRegistered, false));
        assert!(!gone_with(&l, &svc, &s.label));
    }

    #[test]
    fn a_refused_unregister_still_registers() {
        let l = FakeLaunchctl::default();
        let mut svc = service(Status::Enabled, (Status::Enabled, false));
        svc.launchd = Some(&l);
        svc.refuses_unregister = true;
        register_with(&svc, &l).unwrap();
        assert_eq!(svc.calls.take(), ["unregister", "register"]);
    }

    #[test]
    fn a_first_registration_waits_for_its_job() {
        let l = FakeLaunchctl::default();
        let svc = service(Status::NotRegistered, (Status::Enabled, false));
        let err = register_with(&svc, &l).unwrap_err().to_string();
        assert_eq!(svc.calls.take(), ["register"]);
        assert!(err.contains("still not loaded"), "{err}");
    }

    #[test]
    fn a_register_that_fails_also_names_the_refused_unregister() {
        let l = FakeLaunchctl::default();
        let mut svc = service(Status::Enabled, (Status::Enabled, true));
        svc.refuses_unregister = true;
        let err = format!("{:#}", register_with(&svc, &l).unwrap_err());
        assert_eq!(svc.calls.take(), ["unregister", "register"]);
        assert!(err.contains("unregistering"), "{err}");
        // Both the refusal and the registration's own error.
        assert_eq!(err.matches("not permitted").count(), 2, "{err}");
    }

    #[test]
    fn a_look_that_fails_does_not_end_the_wait() {
        let l = FakeLaunchctl::default();
        l.flaky.set(3);
        let mut svc = service(Status::NotRegistered, (Status::Enabled, false));
        svc.launchd = Some(&l);
        register_with(&svc, &l).unwrap();
        assert_eq!(l.flaky.get(), 0);
    }

    #[test]
    fn a_wait_that_ends_unreadable_says_why() {
        let l = FakeLaunchctl::default();
        l.unreadable.set(true);
        let svc = service(Status::NotRegistered, (Status::Enabled, false));
        let err = format!("{:#}", register_with(&svc, &l).unwrap_err());
        assert!(err.contains("Could not read the domain"), "{err}");

        // Also when a later look worked and found no job.
        l.unreadable.set(false);
        l.flaky.set(1);
        let svc = service(Status::NotRegistered, (Status::Enabled, false));
        let err = format!("{:#}", register_with(&svc, &l).unwrap_err());
        assert!(err.contains("Could not read the domain"), "{err}");
    }
}
