//! Linux notifier (freedesktop notifications via `notify-rust`). A "default"
//! action is attached so clicking the banner body calls `on_click` with the banner's agent and ticket
//! where the desktop supports actions.

use std::thread;

use notify_rust::{Hint, Notification};

use hmux_runtime::notify::{Banner, BannerClick, ClickFn, LogFn, Notifier};

pub struct LinuxNotifier {
    on_click: ClickFn,
    log: LogFn,
}

impl LinuxNotifier {
    pub fn new(on_click: ClickFn, log: LogFn) -> Self {
        Self { on_click, log }
    }
}

impl Notifier for LinuxNotifier {
    fn request_permission(&self) {
        // Freedesktop notifications need no permission prompt.
        (self.log)("authorization granted=true (linux: no prompt)".into());
    }

    fn notify(&self, b: Banner) {
        let on_click = self.on_click.clone();
        let log = self.log.clone();
        // `wait_for_action` blocks until the banner is closed or clicked.
        thread::spawn(move || {
            let shown = Notification::new()
                .appname("hmux")
                .summary(&b.title)
                .body(&b.body)
                .action("default", "Open")
                .hint(Hint::SuppressSound(!b.sound))
                .show();
            match shown {
                Ok(handle) => {
                    log(format!("banner posted {}-{}", b.agent_id, handle.id()));
                    let click = BannerClick {
                        agent_id: b.agent_id,
                        ticket: b.ticket,
                    };
                    handle.wait_for_action(|action| {
                        if action == "default" {
                            on_click(click.clone());
                        }
                    });
                }
                Err(e) => log(format!("banner failed {e}")),
            }
        });
    }
}
