use std::collections::HashSet;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

use super::*;

/// An ssh whose master is a plain file at the control socket's path.
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<FakeState>>);

#[derive(Default)]
struct FakeState {
    /// Hosts that refuse the sign-in.
    refused: HashSet<String>,
    /// Hosts that never answer.
    hanging: HashSet<String>,
    /// Hosts asked for a master, in order.
    masters: Vec<String>,
    /// Hosts whose master was told to exit.
    exits: Vec<String>,
}

fn socket_in(args: &[String]) -> PathBuf {
    let path = args.iter().find_map(|a| a.strip_prefix("ControlPath="));
    PathBuf::from(path.unwrap().trim_matches('"').replace("%%", "%"))
}

fn host_in(args: &[String]) -> String {
    args[args.iter().position(|a| a == "--").unwrap() + 1].clone()
}

impl Fake {
    fn with(f: impl FnOnce(&mut FakeState)) -> Fake {
        let fake = Fake::default();
        f(&mut lock(&fake.0));
        fake
    }

    fn ssh(&self) -> Ssh {
        let state = self.0.clone();
        Ssh {
            program: "ssh".into(),
            run: Arc::new(move |args, cancel| {
                let (socket, host) = (socket_in(args), host_in(args));
                if args[0] == "-O" {
                    if args[1] == "exit" {
                        lock(&state).exits.push(host);
                        let _ = std::fs::remove_file(&socket);
                    }
                    return Ok((if socket.exists() { 0 } else { 255 }, String::new()));
                }
                let (hangs, refuses) = {
                    let mut s = lock(&state);
                    s.masters.push(host.clone());
                    (s.hanging.contains(&host), s.refused.contains(&host))
                };
                loop {
                    if !hangs {
                        break;
                    }
                    if cancel.load(Ordering::SeqCst) {
                        return Ok((-1, String::new()));
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                if refuses {
                    return Ok((255, "x: Permission denied (password).".into()));
                }
                std::fs::write(&socket, "").unwrap();
                Ok((0, String::new()))
            }),
        }
    }

    fn masters(&self) -> Vec<String> {
        lock(&self.0).masters.clone()
    }

    fn exits(&self) -> Vec<String> {
        lock(&self.0).exits.clone()
    }
}

const QUICK: Timing = Timing {
    check: 5,
    soon: 5,
    soon_for: 100,
    hold: 100,
    first_retry: 10,
    max_retry: 40,
    slept: 60_000,
};

fn input(name: &str, stay_connected: StayConnected) -> ServerInput {
    ServerInput {
        name: name.into(),
        address: name.into(),
        folder: None,
        stay_connected,
    }
}

fn start(dir: &Path, fake: &Fake) -> Servers {
    Servers::start(dir, fake.ssh(), QUICK, false, || {})
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < until, "never: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn wait_state(s: &Servers, id: &str, state: State) {
    wait_for(&format!("{state:?}"), || s.state(id) == state);
}

fn socket_of(d: &tempfile::TempDir, list: &List, id: &str) -> PathBuf {
    ssh::socket_path(&d.path().join("ssh"), &list.get(id).unwrap()).unwrap()
}

/// Long enough for many looks at [`QUICK`].
fn a_while() {
    std::thread::sleep(Duration::from_millis(150));
}

#[test]
fn always_connects_at_start_and_after_first_use_waits() {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let list = List::load(d.path().join("servers.json"));
    let a = list.add(input("a", StayConnected::Always)).unwrap().id;
    let b = list
        .add(input("b", StayConnected::AfterFirstUse))
        .unwrap()
        .id;
    let s = start(d.path(), &fake);
    wait_state(&s, &a, State::Connected);
    a_while();
    assert_eq!(s.state(&b), State::Idle);
    assert_eq!(fake.masters(), ["a"]);
    s.used(&b);
    wait_state(&s, &b, State::Connected);
}

#[test]
fn a_refused_sign_in_is_tried_once() {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::with(|f| assert!(f.refused.insert("a".into())));
    let s = start(d.path(), &fake);
    let a = s.add(input("a", StayConnected::Always)).unwrap().id;
    wait_state(&s, &a, State::SignIn);
    s.used(&a);
    a_while();
    assert_eq!(
        fake.masters(),
        ["a"],
        "an opened shell is no second attempt"
    );
    s.try_again(&a);
    wait_for("the owner's try", || fake.masters().len() == 2);
    wait_state(&s, &a, State::SignIn);
}

#[test]
fn a_sign_in_made_in_a_terminal_is_found() {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::with(|f| assert!(f.refused.insert("a".into())));
    let s = start(d.path(), &fake);
    let a = s.add(input("a", StayConnected::Always)).unwrap().id;
    wait_state(&s, &a, State::SignIn);
    std::fs::write(socket_of(&d, s.list(), &a), "").unwrap();
    wait_state(&s, &a, State::Connected);
    assert_eq!(fake.masters(), ["a"]);
}

#[test]
fn a_restart_finds_the_running_master() {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let s = start(d.path(), &fake);
    let a = s.add(input("a", StayConnected::Always)).unwrap().id;
    wait_state(&s, &a, State::Connected);
    drop(s);
    let s = start(d.path(), &fake);
    wait_state(&s, &a, State::Connected);
    assert_eq!(fake.masters(), ["a"]);
    assert!(fake.exits().is_empty());
}

#[test]
fn a_lost_master_is_replaced() {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let news = Arc::new(AtomicUsize::new(0));
    let n = news.clone();
    let s = Servers::start(d.path(), fake.ssh(), QUICK, false, move || {
        n.fetch_add(1, Ordering::SeqCst);
    });
    let a = s.add(input("a", StayConnected::Always)).unwrap().id;
    wait_state(&s, &a, State::Connected);
    let before = news.load(Ordering::SeqCst);
    std::fs::remove_file(socket_of(&d, s.list(), &a)).unwrap();
    wait_for("a second master", || fake.masters().len() == 2);
    wait_state(&s, &a, State::Connected);
    wait_for("both changes told", || {
        news.load(Ordering::SeqCst) >= before + 2
    });
}

#[test]
fn one_hanging_server_does_not_hold_up_another() {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::with(|f| assert!(f.hanging.insert("a".into())));
    let s = start(d.path(), &fake);
    let a = s.add(input("a", StayConnected::Always)).unwrap().id;
    wait_for("the hanging attempt", || fake.masters() == ["a"]);
    let b = s.add(input("b", StayConnected::Always)).unwrap().id;
    wait_state(&s, &b, State::Connected);
    assert_eq!(s.state(&a), State::Connecting);
}

#[test]
fn a_shell_opened_while_connecting_takes_over() {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::with(|f| assert!(f.hanging.insert("a".into())));
    let held = Timing {
        hold: 60_000,
        ..QUICK
    };
    let s = Servers::start(d.path(), fake.ssh(), held, false, || {});
    let a = s.add(input("a", StayConnected::Always)).unwrap().id;
    wait_for("the attempt", || fake.masters().len() == 1);
    s.used(&a);
    a_while();
    assert_eq!(fake.masters().len(), 1, "no attempt beside the shell's own");
    // The shell signed in and left its master.
    std::fs::write(socket_of(&d, s.list(), &a), "").unwrap();
    wait_state(&s, &a, State::Connected);
}

#[test]
fn stop_all_and_remove_exit_the_master() {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let s = start(d.path(), &fake);
    let a = s.add(input("a", StayConnected::Always)).unwrap().id;
    let b = s.add(input("b", StayConnected::Always)).unwrap().id;
    wait_state(&s, &a, State::Connected);
    wait_state(&s, &b, State::Connected);
    s.remove(&a).unwrap();
    assert_eq!(fake.exits(), ["a"]);
    s.stop_all();
    assert_eq!(fake.exits(), ["a", "b"]);
    a_while();
    assert_eq!(s.state(&b), State::Idle, "nothing connects while stopped");
    s.resume();
    wait_state(&s, &b, State::Connected);
}

#[test]
fn a_new_address_drops_the_old_connection() {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let s = start(d.path(), &fake);
    let a = s.add(input("a", StayConnected::Always)).unwrap().id;
    wait_state(&s, &a, State::Connected);
    let mut i = input("a", StayConnected::Always);
    i.address = "other".into();
    assert!(s.edit(&a, i.clone()).unwrap().1);
    assert_eq!(fake.exits(), ["a"]);
    wait_for("the new address", || fake.masters() == ["a", "other"]);
    wait_state(&s, &a, State::Connected);
    i.name = "b".into();
    assert!(!s.edit(&a, i).unwrap().1, "a new name keeps the connection");
    assert_eq!(fake.exits(), ["a"]);
}

#[test]
fn an_address_changed_while_hmux_was_closed_is_not_served_by_the_old_master() {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let s = start(d.path(), &fake);
    let a = s.add(input("a", StayConnected::Always)).unwrap().id;
    wait_state(&s, &a, State::Connected);
    let old = socket_of(&d, s.list(), &a);
    drop(s);
    let mut i = input("a", StayConnected::Always);
    i.address = "other".into();
    let list = List::load(d.path().join("servers.json"));
    list.edit(&a, i).unwrap();
    let s = start(d.path(), &fake);
    wait_state(&s, &a, State::Connected);
    assert_eq!(fake.masters(), ["a", "other"]);
    wait_for("the old master's end", || !old.exists());
    assert_eq!(fake.exits(), ["stray"]);
}

#[test]
fn a_shell_that_lost_its_connection_is_told_before_the_next_look() {
    let d = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let slow = Timing {
        check: 60_000,
        soon: 60_000,
        ..QUICK
    };
    let s = Servers::start(d.path(), fake.ssh(), slow, false, || {});
    let a = s.add(input("a", StayConnected::Always)).unwrap().id;
    wait_state(&s, &a, State::Connected);
    std::fs::remove_file(socket_of(&d, s.list(), &a)).unwrap();
    s.lost(&a);
    wait_for("a new master", || fake.masters().len() == 2);
    wait_state(&s, &a, State::Connected);
    // The connection is there: the shell ended with 255 by itself.
    s.lost(&a);
    wait_state(&s, &a, State::Connected);
    assert_eq!(fake.masters().len(), 2);
}

#[test]
fn a_stale_socket_is_cleared_before_connecting() {
    let d = tempfile::tempdir().unwrap();
    let list = List::load(d.path().join("servers.json"));
    let a = list.add(input("a", StayConnected::Always)).unwrap().id;
    make_private(&d.path().join("ssh")).unwrap();
    let socket = socket_of(&d, &list, &a);
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    let seen = Arc::new(Mutex::new(None));
    let (told, path) = (seen.clone(), socket.clone());
    let run: RunSsh = Arc::new(move |args, _| {
        if args[0] != "-O" {
            lock(&told).get_or_insert(path.exists());
        }
        Ok((255, String::new()))
    });
    let ssh = Ssh {
        program: "ssh".into(),
        run,
    };
    let _s = Servers::start(d.path(), ssh, QUICK, false, || {});
    wait_for("an attempt", || lock(&seen).is_some());
    assert_eq!(*lock(&seen), Some(false));
}

#[test]
fn the_real_runner_reads_stderr_and_can_be_given_up() {
    let d = tempfile::tempdir().unwrap();
    let run = run_ssh("/bin/sh".into(), d.path().into());
    let sh = |line: &str| vec!["-c".to_string(), line.to_string()];
    let out = run(&sh("echo no >&2; exit 3"), &AtomicBool::new(false)).unwrap();
    assert_eq!(out, (3, "no\n".to_string()));
    let started = Instant::now();
    let out = run(&sh("sleep 15 & wait"), &AtomicBool::new(true)).unwrap();
    assert_eq!(out.0, -1);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
}

#[test]
fn the_socket_folder_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let _s = start(d.path(), &Fake::default());
    let mode = std::fs::metadata(d.path().join("ssh"))
        .unwrap()
        .permissions();
    assert_eq!(mode.mode() & 0o777, 0o700);
}
