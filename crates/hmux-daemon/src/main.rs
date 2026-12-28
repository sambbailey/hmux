use hmux_daemon::run::{data_dir, parse_args, start};
use hmux_daemon::token::token_path;

const USAGE: &str = "usage: hmux-daemon serve [--port N] [--data-dir PATH] [--local]\n       hmux-daemon token-path [--data-dir PATH]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str);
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
