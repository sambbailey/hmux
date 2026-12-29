//! iOS simulators through Apple's `simctl`: which there are, starting and
//! stopping them, screenshots and the clipboard. The picture and the input
//! are `hmux-sim`'s (see tools/hmux-sim).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use hmux_core::tmux::output_with_input;
use serde::Serialize;
use serde_json::Value;

const QUICK: Duration = Duration::from_secs(10);
/// The first boot of a new simulator can take minutes on a busy Mac.
const BOOT: Duration = Duration::from_secs(180);
const LOG: Duration = Duration::from_secs(30);
const BACKBOARD: &str = "user/foreground/com.apple.backboardd";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SimState {
    Off,
    Starting,
    On,
    Stopping,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimDevice {
    pub udid: String,
    pub name: String,
    /// "iOS 26.5".
    pub os: String,
    /// An iPad.
    pub tablet: bool,
    pub state: SimState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Touch {
    Works,
    /// It takes no taps until `backboardd` is started anew.
    Dead,
}

#[derive(Debug, Clone)]
pub struct Simctl {
    path: PathBuf,
}

impl Simctl {
    /// Err says why there are no simulators, in words for the owner.
    pub fn find() -> Result<Simctl, String> {
        if !cfg!(target_os = "macos") {
            return Err("Simulators need a Mac with Xcode".into());
        }
        // Not through xcrun: without developer tools that opens an install window.
        let dir = Command::new("/usr/bin/xcode-select")
            .arg("-p")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()));
        Simctl::in_developer_dir(dir.as_deref())
    }

    fn in_developer_dir(dir: Option<&Path>) -> Result<Simctl, String> {
        let Some(dir) = dir else {
            return Err("Install Xcode to use simulators".into());
        };
        let path = dir.join("usr/bin/simctl");
        if !path.exists() {
            return Err(
                "Simulators need Xcode. Only the Command Line Tools are selected: \
                 choose Xcode in its Settings, under Locations"
                    .into(),
            );
        }
        Ok(Simctl { path })
    }

    pub fn at(path: PathBuf) -> Simctl {
        Simctl { path }
    }

    fn run(&self, args: &[&str], input: Option<&str>, timeout: Duration) -> Result<String, String> {
        let mut c = Command::new(&self.path);
        // Without it `pbcopy` takes the text for Mac Roman; a server started by
        // launchd has no language set.
        c.args(args).env("LC_ALL", "en_US.UTF-8");
        // Set when hmux was itself started in a tab, which did not ask for this.
        c.env_remove(crate::machine::SIM_ENV);
        let what = format!("simctl {}", args.first().unwrap_or(&""));
        let input = input.map(|s| s.as_bytes().to_vec());
        let o = output_with_input(c, input, timeout, &what).map_err(|e| format!("{e:#}"))?;
        if o.status.success() {
            return Ok(String::from_utf8_lossy(&o.stdout).into_owned());
        }
        let said = String::from_utf8_lossy(&o.stderr);
        Err(match said.trim() {
            "" => format!("{what} failed ({})", o.status),
            s => s.to_string(),
        })
    }

    /// Running ones first, then by last use, then by name.
    pub fn list(&self) -> Result<Vec<SimDevice>, String> {
        parse_devices(&self.run(&["list", "devices", "-j"], None, QUICK)?)
    }

    /// Returns once it can be used, also when it was running already. Touch
    /// that came up dead is repaired: nothing is open yet.
    pub fn boot(&self, udid: &str) -> Result<(), String> {
        match self.run(&["boot", udid], None, BOOT) {
            Err(e) if !e.contains("current state: Boot") => return Err(e),
            Err(_) => return self.booted(udid),
            Ok(_) => self.booted(udid)?,
        }
        if self.touch(udid) == Ok(Touch::Dead) {
            self.repair_touch(udid)?;
        }
        Ok(())
    }

    /// Returns once a device that is starting can be used.
    pub fn booted(&self, udid: &str) -> Result<(), String> {
        self.run(&["bootstatus", udid], None, BOOT).map(drop)
    }

    /// Device Hub sometimes attaches just after a simulator has added its
    /// touch service. The service is then dropped, and can't be added again
    /// for as long as this backboardd runs.
    pub fn touch(&self, udid: &str) -> Result<Touch, String> {
        let job = self.run(
            &["spawn", udid, "launchctl", "print", BACKBOARD],
            None,
            QUICK,
        )?;
        let pid = job
            .lines()
            .find_map(|l| l.trim().strip_prefix("pid = "))
            .ok_or("backboardd is not running")?;
        let log = self.run(
            &[
                "spawn",
                udid,
                "log",
                "show",
                "--last",
                &format!("{}s", seconds_running(pid) + 10),
                "--style",
                "compact",
                "--predicate",
                "process == \"backboardd\" AND eventMessage BEGINSWITH \"Disconnecting service\"",
            ],
            None,
            LOG,
        )?;
        let same = format!("backboardd[{pid}:");
        let dropped = |l: &str| l.contains(&same) && l.contains("ScreenTouchService");
        Ok(match log.lines().any(dropped) {
            true => Touch::Dead,
            false => Touch::Works,
        })
    }

    /// Closes the apps that are open on it.
    pub fn repair_touch(&self, udid: &str) -> Result<(), String> {
        self.run(
            &["spawn", udid, "launchctl", "kickstart", "-k", BACKBOARD],
            None,
            QUICK,
        )?;
        self.booted(udid)
    }

    pub fn shutdown(&self, udid: &str) -> Result<(), String> {
        self.run(&["shutdown", udid], None, Duration::from_secs(60))
            .map(drop)
    }

    /// Saves the screen as a PNG in `dir`, named as macOS names its own.
    pub fn screenshot(&self, udid: &str, name: &str, dir: &Path) -> Result<PathBuf, String> {
        self.screenshot_at(udid, name, dir, &local_time())
    }

    fn screenshot_at(
        &self,
        udid: &str,
        name: &str,
        dir: &Path,
        at: &str,
    ) -> Result<PathBuf, String> {
        let base = format!("{} {at}", name.replace(['/', ':'], "-"));
        let mut to = dir.join(format!("{base}.png"));
        let mut n = 2;
        while to.exists() {
            to = dir.join(format!("{base} {n}.png"));
            n += 1;
        }
        let path = to.to_string_lossy();
        self.run(&["io", udid, "screenshot", &path], None, QUICK)?;
        if !to.exists() {
            return Err(format!("the picture was not saved to {}", dir.display()));
        }
        Ok(to)
    }

    /// Puts `text` on its clipboard. No error ever holds the text.
    pub fn paste(&self, udid: &str, text: &str) -> Result<(), String> {
        self.run(&["pbcopy", udid], Some(text), QUICK).map(drop)
    }
}

/// How long a process has run; a simulator's processes are the Mac's too.
fn seconds_running(pid: &str) -> u64 {
    let out = Command::new("/bin/ps")
        .args(["-o", "etime=", "-p", pid])
        .output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    // [[days-]hours:]minutes:seconds
    let text = text.unwrap_or_default();
    let (days, rest) = text.split_once('-').unwrap_or(("0", &text));
    let time = rest
        .split(':')
        .fold(0, |t, n| t * 60 + n.parse::<u64>().unwrap_or(0));
    days.parse::<u64>().unwrap_or(0) * 86_400 + time
}

fn local_time() -> String {
    // SAFETY: `tm` is plain data and both calls only write the one they are given.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let t = libc::time(std::ptr::null_mut());
        libc::localtime_r(&t, &mut tm);
        tm
    };
    format!(
        "{:04}-{:02}-{:02} at {:02}.{:02}.{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

fn parse_devices(json: &str) -> Result<Vec<SimDevice>, String> {
    let bad = || "simctl gave no list of devices".to_string();
    let v: Value = serde_json::from_str(json).map_err(|_| bad())?;
    let mut all = Vec::new();
    for (runtime, devices) in v["devices"].as_object().ok_or_else(bad)? {
        // com.apple.CoreSimulator.SimRuntime.iOS-26-5
        let Some((_, version)) = runtime.split_once(".iOS-") else {
            continue;
        };
        for d in devices.as_array().into_iter().flatten() {
            let kind = d["deviceTypeIdentifier"].as_str().unwrap_or_default();
            let tablet = kind.contains(".iPad");
            let (Some(udid), Some(name)) = (d["udid"].as_str(), d["name"].as_str()) else {
                continue;
            };
            if d["isAvailable"] != true || !(tablet || kind.contains(".iPhone")) {
                continue;
            }
            let device = SimDevice {
                udid: udid.into(),
                name: name.into(),
                os: format!("iOS {}", version.replace('-', ".")),
                tablet,
                state: match d["state"].as_str() {
                    Some("Booted") => SimState::On,
                    Some("Booting") => SimState::Starting,
                    Some("Shutting Down") => SimState::Stopping,
                    _ => SimState::Off,
                },
            };
            let used = d["lastUsedAt"].as_str().unwrap_or_default().to_string();
            all.push((
                device.state != SimState::On,
                std::cmp::Reverse(used),
                device,
            ));
        }
    }
    all.sort_by(|a, b| (a.0, &a.1, &a.2.name).cmp(&(b.0, &b.1, &b.2.name)));
    Ok(all.into_iter().map(|(_, _, d)| d).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const LIST: &str = include_str!("../tests/fixtures/simctl-devices.json");
    const U: &str = "00000000-0000-0000-0000-000000000002";

    struct Fake {
        dir: tempfile::TempDir,
        ctl: Simctl,
    }

    /// `body` is the fake simctl; each call's arguments go to a log first.
    fn fake(body: &str) -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("simctl");
        let d = dir.path().display();
        std::fs::write(
            &p,
            format!("#!/bin/sh\nD='{d}'\necho \"$*\" >> \"$D/log\"\n{body}\n"),
        )
        .unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        Fake {
            ctl: Simctl::at(p),
            dir,
        }
    }

    impl Fake {
        fn log(&self) -> String {
            std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default()
        }
    }

    #[test]
    fn lists_iphones_and_ipads_running_first_then_last_used() {
        let all = parse_devices(LIST).unwrap();
        let names: Vec<&str> = all.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            ["Work phone", "iPad Pro", "iPhone 17", "Air", "iPhone 16"]
        );
        assert_eq!(all[0].state, SimState::On);
        assert_eq!((all[1].tablet, all[1].os.as_str()), (true, "iOS 26.5"));
        assert_eq!((all[4].tablet, all[4].os.as_str()), (false, "iOS 18.6"));
    }

    #[test]
    fn output_that_is_no_list_is_an_error() {
        assert!(parse_devices("no").is_err());
        assert!(parse_devices("{}").is_err());
    }

    #[test]
    fn a_failure_gives_simctls_own_reason() {
        let f = fake("echo 'Unable to locate device set' >&2; exit 3");
        let e = f.ctl.list().unwrap_err();
        assert!(e.contains("Unable to locate device set"), "{e}");
    }

    #[test]
    fn one_that_hangs_is_ended_and_said() {
        let f = fake("exec sleep 30");
        let e = f
            .ctl
            .run(&["list"], None, Duration::from_millis(200))
            .unwrap_err();
        assert!(e.contains("timed out"), "{e}");
    }

    #[test]
    fn booting_one_that_runs_is_fine() {
        let f = fake(
            "case \"$1\" in boot) echo 'Unable to boot device in current state: Booted' >&2; exit 149;; esac",
        );
        f.ctl.boot(U).unwrap();
        assert!(f.log().contains(&format!("bootstatus {U}")));
        let f = fake("case \"$1\" in boot) echo 'Invalid device' >&2; exit 1;; esac");
        assert!(f.ctl.boot(U).unwrap_err().contains("Invalid device"));
    }

    const DROPPED: &str = r#"
case "$*" in
  *"launchctl print"*) printf 'x = {\n\tpid = %s\n}\n' "$(cat "$D/pid")";;
  *"log show"*) printf 'Timestamp Ty Process[PID:TID]\n2026-12-28 18:03:16.179 Df backboardd[111:6f] Disconnecting service <x: ScreenTouchService>\n2026-12-28 18:03:17.179 Df backboardd[222:6f] Disconnecting service <x: Other>\n';;
  *kickstart*) echo 222 > "$D/pid";;
esac"#;

    #[test]
    fn touch_is_dead_while_the_same_backboardd_runs() {
        let f = fake(DROPPED);
        std::fs::write(f.dir.path().join("pid"), "111").unwrap();
        assert_eq!(f.ctl.touch(U), Ok(Touch::Dead));
        f.ctl.repair_touch(U).unwrap();
        assert!(f
            .log()
            .contains(&format!("spawn {U} launchctl kickstart -k {BACKBOARD}")));
        assert_eq!(f.ctl.touch(U), Ok(Touch::Works));
    }

    #[test]
    fn a_screenshot_is_named_after_the_device_and_the_time() {
        let f = fake("for p; do :; done; echo png > \"$p\"");
        let to = tempfile::tempdir().unwrap();
        let at = "2026-12-28 at 14.03.12";
        let p = f.ctl.screenshot_at(U, "iPhone 17", to.path(), at).unwrap();
        assert_eq!(p, to.path().join("iPhone 17 2026-12-28 at 14.03.12.png"));
        assert!(p.exists());
        let p = f.ctl.screenshot_at(U, "iPhone 17", to.path(), at).unwrap();
        assert_eq!(p, to.path().join("iPhone 17 2026-12-28 at 14.03.12 2.png"));
        let p = f.ctl.screenshot_at(U, "a/b:c", to.path(), at).unwrap();
        assert_eq!(p, to.path().join("a-b-c 2026-12-28 at 14.03.12.png"));
    }

    #[test]
    fn a_folder_that_takes_no_files_is_said() {
        // simctl may say it worked; what counts is the file.
        let f = fake("exit 0");
        let to = tempfile::tempdir().unwrap();
        let e = f.ctl.screenshot(U, "x", to.path()).unwrap_err();
        assert!(e.contains("not saved"), "{e}");
        let f = fake("echo 'Operation not permitted' >&2; exit 1");
        let e = f.ctl.screenshot(U, "x", to.path()).unwrap_err();
        assert!(e.contains("Operation not permitted"), "{e}");
    }

    #[test]
    fn the_time_reads_like_the_finders() {
        let t = local_time();
        assert_eq!(t.len(), "2026-12-28 at 14.03.12".len(), "{t}");
        assert!(t.starts_with("20") && t.contains(" at "));
    }

    #[test]
    fn pasted_text_goes_on_stdin_only() {
        let f = fake(
            "cat > \"$D/clip\"; echo \"$LC_ALL\" > \"$D/lang\"; echo oops >&2; exit \"$(cat \"$D/code\" 2>/dev/null || echo 0)\"",
        );
        f.ctl.paste(U, "gehéim 🙂").unwrap();
        let clip = std::fs::read_to_string(f.dir.path().join("clip")).unwrap();
        assert_eq!(clip, "gehéim 🙂");
        let lang = std::fs::read_to_string(f.dir.path().join("lang")).unwrap();
        assert!(lang.contains("UTF-8"), "{lang}");
        std::fs::write(f.dir.path().join("code"), "1").unwrap();
        let e = f.ctl.paste(U, "gehéim").unwrap_err();
        assert!(!e.contains("gehéim") && !f.log().contains("geh"), "{e}");
    }

    #[test]
    fn why_there_are_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Simctl::in_developer_dir(None)
            .unwrap_err()
            .contains("Install Xcode"));
        let e = Simctl::in_developer_dir(Some(dir.path())).unwrap_err();
        assert!(e.contains("Command Line Tools"), "{e}");
        std::fs::create_dir_all(dir.path().join("usr/bin")).unwrap();
        std::fs::write(dir.path().join("usr/bin/simctl"), "").unwrap();
        let ctl = Simctl::in_developer_dir(Some(dir.path())).unwrap();
        assert_eq!(ctl.path, dir.path().join("usr/bin/simctl"));
    }
}
