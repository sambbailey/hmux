use hmux_daemon::run::{parse_args, start};

const USAGE: &str = "usage: hmux-daemon serve [--port N] [--data-dir PATH]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("serve") {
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
