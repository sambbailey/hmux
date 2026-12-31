//! What is said to ssh, and what its failures mean.
//!
//! One background ssh per server (the master) holds the connection behind a
//! control socket. A shell is an ssh with the same socket: it joins the
//! master, or without one signs in itself and leaves a master behind.

use std::path::{Path, PathBuf};

use hmux_remotes::ssh_tunnel::KEYCHAIN;

use super::list::Server;

/// macOS takes 103 bytes and a NUL. ssh first makes the socket under a name
/// 17 bytes longer (`.` and 16 characters).
const MAX_SOCKET: usize = 103 - 17;

/// A server's control socket in `dir`. Named after the address too: a master
/// for another one, left by an earlier address, can never serve this one.
pub fn socket_path(dir: &Path, s: &Server) -> Result<PathBuf, String> {
    // FNV-1a: the same in every version of hmux, so masters are found again.
    let text = format!("{} {}", s.id, s.address());
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let path = dir.join(format!("{:012x}", hash >> 16));
    let text = path.to_string_lossy();
    if text.len() > MAX_SOCKET {
        return Err(format!(
            "hmux's data folder has too long a path for SSH: {text}"
        ));
    }
    if text.contains(['"', '\\']) || text.chars().any(char::is_control) {
        return Err(format!("SSH can't use hmux's data folder: {text}"));
    }
    Ok(path)
}

/// `-o` with a `ControlPath` ssh reads as this one path.
fn control_path(socket: &Path) -> String {
    let path = socket.to_string_lossy().replace('%', "%%");
    format!("ControlPath=\"{path}\"")
}

fn options(socket: &Path, more: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    let path = control_path(socket);
    let common = [
        path.as_str(),
        "ControlPersist=yes",
        "ClearAllForwardings=yes",
        "RemoteCommand=none",
        "ServerAliveInterval=5",
        "ServerAliveCountMax=3",
    ];
    for o in more.iter().chain(&common) {
        v.extend(["-o".to_string(), o.to_string()]);
    }
    v.extend(KEYCHAIN.map(String::from));
    v
}

fn to(mut args: Vec<String>, address: &str) -> Vec<String> {
    args.extend(["--".to_string(), address.to_string()]);
    args
}

/// The ssh that holds the connection. It never asks for anything, and goes to
/// the background once it is signed in.
pub fn master_argv(s: &Server, socket: &Path) -> Vec<String> {
    let mut v: Vec<String> = ["-f", "-N", "-T"].map(String::from).into();
    v.extend(options(
        socket,
        &[
            "ControlMaster=yes",
            "BatchMode=yes",
            "ConnectTimeout=10",
            // A quieter one in the owner's config would hide why it failed.
            "LogLevel=ERROR",
        ],
    ));
    to(v, &s.address())
}

/// The ssh a terminal runs.
pub fn shell_argv(s: &Server, socket: &Path) -> Vec<String> {
    let mut v = vec!["-t".to_string()];
    v.extend(options(socket, &["ControlMaster=auto"]));
    let mut v = to(v, &s.address());
    v.extend(s.folder.as_deref().map(folder_command));
    v
}

/// `check` or `exit`, said to the master behind the socket. ssh wants an
/// address, but does not compare it with the master's.
pub fn control_argv(address: &str, socket: &Path, op: &str) -> Vec<String> {
    let mut v: Vec<String> = ["-O", op].map(String::from).into();
    let path = control_path(socket);
    // A `ControlMaster yes` in the owner's config would make ssh connect instead.
    for o in [path.as_str(), "ControlMaster=no", "BatchMode=yes"] {
        v.extend(["-o".to_string(), o.to_string()]);
    }
    to(v, address)
}

/// Run there by the login shell: go to the folder if it is there, then a shell.
fn folder_command(folder: &str) -> String {
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let folder = match folder {
        "~" => "~".to_string(),
        f => match f.strip_prefix("~/") {
            Some("") => "~/".to_string(),
            Some(rest) => format!("~/{}", quote(rest)),
            // Never an option of `cd`.
            None if f.starts_with('-') => quote(&format!("./{f}")),
            None => quote(f),
        },
    };
    format!("cd {folder} 2>/dev/null; exec \"$SHELL\" -l")
}

/// Why a master did not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// It needs the owner: a password, a code, or whether to trust the host.
    SignIn,
    HostKeyChanged(String),
    Offline(String),
}

/// Said for an ssh that was given up after the keeper's limit.
pub const NO_END: &str = "hmux gave up waiting for the sign-in.";

pub fn failure(stderr: &str) -> Failure {
    let text = stderr.trim();
    // Connecting has a limit of its own, so this waited for the owner: a key
    // to touch, or an agent that asks. Asking again and again helps nobody.
    if text == NO_END {
        return Failure::SignIn;
    }
    if text.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        return Failure::HostKeyChanged(text.chars().take(4000).collect());
    }
    // With the bracket: "connect to host x: Permission denied" is a network's.
    let refused = [
        "Permission denied (",
        "Permission denied, please try again",
        "Host key verification failed",
        "Too many authentication failures",
    ];
    if refused.iter().any(|r| text.contains(r)) {
        return Failure::SignIn;
    }
    let last = text.lines().map(str::trim).rfind(|l| !l.is_empty());
    let last = last.map(|l| l.strip_prefix("ssh: ").unwrap_or(l));
    Failure::Offline(last.unwrap_or("The server did not answer.").to_string())
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::super::list::StayConnected;
    use super::*;

    fn server() -> Server {
        Server {
            id: "s1".into(),
            name: "web-1".into(),
            host: "web.invalid".into(),
            user: Some("deploy".into()),
            folder: None,
            stay_connected: StayConnected::Always,
        }
    }

    /// The lines of `ssh -G`: what ssh would do, without connecting.
    fn resolved(config: &Path, args: Vec<String>) -> Vec<String> {
        let out = Command::new("ssh")
            .arg("-G")
            .arg("-F")
            .arg(config)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn a_socket_path_with_a_space_is_one_path() {
        for args in [master_argv, shell_argv] {
            let lines = resolved(
                Path::new("/dev/null"),
                args(&server(), Path::new("/tmp/a b/s1")),
            );
            assert!(
                lines.contains(&"controlpath /tmp/a b/s1".to_string()),
                "{lines:?}"
            );
        }
    }

    #[test]
    fn our_options_beat_the_owners_config() {
        let d = tempfile::tempdir().unwrap();
        let config = d.path().join("config");
        std::fs::write(
            &config,
            "Host web.invalid\n ControlPath none\n LocalForward 8080 localhost:80\n LogLevel QUIET\n",
        )
        .unwrap();
        let lines = resolved(&config, master_argv(&server(), Path::new("/tmp/s1")));
        assert!(lines.contains(&"controlpath /tmp/s1".to_string()));
        assert!(lines.contains(&"loglevel ERROR".to_string()));
        assert!(!lines.iter().any(|l| l.starts_with("localforward")));
    }

    #[test]
    fn a_long_data_folder_is_refused() {
        // "/" + dir + "/" + 12 characters
        let dir = |total: usize| PathBuf::from(format!("/{}", "x".repeat(total - 14)));
        let s = server();
        let fits = socket_path(&dir(86), &s).unwrap();
        assert_eq!(fits.to_string_lossy().len(), 86);
        assert!(socket_path(&dir(87), &s).is_err());
        assert!(socket_path(Path::new("/a\"b"), &s).is_err());
    }

    #[test]
    fn another_address_has_another_socket() {
        let path = |s: &Server| socket_path(Path::new("/d"), s).unwrap();
        let (a, mut b) = (server(), server());
        assert_eq!(path(&a), path(&b));
        b.user = None;
        assert_ne!(path(&a), path(&b));
        b = server();
        b.id = "s2".into();
        assert_ne!(path(&a), path(&b));
    }

    #[test]
    fn only_the_master_is_in_batch_mode() {
        let batch = "BatchMode=yes".to_string();
        assert!(master_argv(&server(), Path::new("/tmp/s1")).contains(&batch));
        assert!(!shell_argv(&server(), Path::new("/tmp/s1")).contains(&batch));
    }

    #[test]
    fn the_folder_is_quoted() {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        for sub in ["a b", "it's", "home/x", "home/-d"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        let shell = root.join("sh");
        std::fs::write(&shell, "#!/bin/sh\npwd\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        let home = root.join("home");
        let lands = |folder: &str| {
            let out = Command::new("/bin/sh")
                .arg("-c")
                .arg(folder_command(folder))
                .env("SHELL", &shell)
                .env("HOME", &home)
                .current_dir(&home)
                .output()
                .unwrap();
            PathBuf::from(String::from_utf8_lossy(&out.stdout).trim())
        };
        for sub in ["a b", "it's"] {
            assert_eq!(lands(&root.join(sub).to_string_lossy()), root.join(sub));
        }
        assert_eq!(lands("~/x"), home.join("x"));
        assert_eq!(lands("-d"), home.join("-d"));
        for gone in ["~", "~/", "/nope", "~/nope"] {
            assert_eq!(lands(gone), home, "{gone}");
        }
    }

    #[test]
    fn no_folder_no_command() {
        let args = shell_argv(&server(), Path::new("/tmp/s1"));
        assert_eq!(args.last().unwrap(), "deploy@web.invalid");
    }

    #[test]
    fn failures_are_told_apart() {
        for text in [
            "deploy@web: Permission denied (publickey,password).",
            "Host key verification failed.",
            "Received disconnect from 1.2.3.4: Too many authentication failures",
            NO_END,
        ] {
            assert_eq!(failure(text), Failure::SignIn, "{text}");
        }
        let changed = "@@@\nWARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\nHost key verification failed.\n";
        assert_eq!(
            failure(changed),
            Failure::HostKeyChanged(changed.trim().into())
        );
        assert_eq!(
            failure("ssh: connect to host web port 22: Operation timed out\n"),
            Failure::Offline("connect to host web port 22: Operation timed out".into())
        );
        assert!(matches!(
            failure("ssh: connect to host web port 22: Permission denied"),
            Failure::Offline(_)
        ));
        assert_eq!(
            failure(" "),
            Failure::Offline("The server did not answer.".into())
        );
    }
}
