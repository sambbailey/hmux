use hmux_daemon::apns::{parse_key_args, store_key};
use hmux_daemon::run::{data_dir, parse_args, start};
use hmux_daemon::token::token_path;

const USAGE: &str = "usage: hmux-daemon serve [--port N] [--data-dir PATH] [--local]\n       hmux-daemon token-path [--data-dir PATH]\n       hmux-daemon push-key AuthKey_ID.p8 --team TEAM [--key-id ID] [--testflight] [--data-dir PATH]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str);
    if cmd == Some("push-key") {
        match push_key(&args[1..]) {
            Ok(()) => println!("Push key stored. Send test in Settings › Notifications tries it."),
            Err(e) => {
                eprintln!("hmux-daemon: {e:#}\n{USAGE}");
                std::process::exit(1);
            }
        }
        return;
    }
    if !matches!(cmd, Some("serve" | "token-path")) {
        eprintln!("{USAGE}");
        std::process::exit(2);
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let opts = match parse_args(&args[1..], &exe) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            std::process::exit(2);
        }
    };
    if cmd == Some("token-path") {
        // Where the token lives, for install scripts. The token itself is never printed.
        match data_dir(&opts, std::env::var_os("HMUX_DATA_DIR")) {
            Ok(d) => println!("{}", token_path(&d).display()),
            Err(e) => {
                eprintln!("hmux-daemon: {e:#}");
                std::process::exit(1);
            }
        }
        return;
    }
    match start(&opts) {
        Ok(running) => {
            println!("listening {}", running.handle.addr());
            println!("token file {}", running.token_file.display());
            // The server runs on its own threads.
            running.wait();
        }
        Err(e) => {
            eprintln!("hmux-daemon: {e:#}");
            std::process::exit(1);
        }
    }
}

/// For the server of the same build, running or not: it reads the key when it
/// sends.
fn push_key(args: &[String]) -> anyhow::Result<()> {
    let (key, data) = parse_key_args(args)?;
    let opts = hmux_daemon::run::Options {
        port: 0,
        data_dir: data,
        local: false,
    };
    let dir = data_dir(&opts, std::env::var_os("HMUX_DATA_DIR"))?;
    anyhow::ensure!(
        dir.is_dir(),
        "hmux has not run here yet: no {}",
        dir.display()
    );
    store_key(&dir, &key)
}
