use hmux_daemon::run::{data_dir, parse_args, start};
use hmux_daemon::token::token_path;

const USAGE: &str = "usage: hmux-daemon serve [--port N] [--data-dir PATH]\n       hmux-daemon token-path [--data-dir PATH]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str);
    if !matches!(cmd, Some("serve" | "token-path")) {
        eprintln!("{USAGE}");
        std::process::exit(2);
    }
    let opts = match parse_args(&args[1..]) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            std::process::exit(2);
        }
    };
    if cmd == Some("token-path") {
        // Where the token lives, for install scripts. The token itself is never printed.
        match data_dir(&opts) {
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
            // The server runs on its own threads; park this one.
            loop {
                std::thread::park();
            }
        }
        Err(e) => {
            eprintln!("hmux-daemon: {e:#}");
            std::process::exit(1);
        }
    }
}
