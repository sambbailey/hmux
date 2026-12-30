//! hmux on the iPhone: answers what agents ask. The page is `ui/src/phone`;
//! this side keeps the machines, their tokens and the SSH connection to each.

mod keys;
mod push;
#[cfg(debug_assertions)]
mod sim;
mod ssh;

use std::sync::Arc;

use hmux_remotes::remotes::{Connection, Remote, RemoteInput, Remotes};
use hmux_remotes::ssh_tunnel::tcp_probe;
use keys::PhoneKeychain;
use serde::Serialize;
use ssh::Ssh;
use tauri::{Manager, State};

type CmdResult<T> = Result<T, String>;
type Machines<'a> = State<'a, Arc<Remotes>>;

const SSH_PORT: u16 = 22;

struct Phone {
    ssh: Arc<Ssh>,
    public_key: String,
}

/// A saved edit, as the page is told.
#[derive(Serialize)]
struct Updated {
    #[serde(flatten)]
    remote: Remote,
    /// The connection was dropped: a link through it is dead.
    dropped: bool,
}

#[tauri::command]
fn remotes_list(remotes: Machines<'_>) -> Vec<Remote> {
    remotes.list()
}

#[tauri::command]
fn remote_add(remotes: Machines<'_>, input: RemoteInput, token: String) -> CmdResult<Remote> {
    remotes.add(&input, &token)
}

#[tauri::command]
fn remote_update(
    remotes: Machines<'_>,
    id: String,
    input: RemoteInput,
    token: Option<String>,
) -> CmdResult<Updated> {
    let e = remotes.update(&id, &input, token.as_deref())?;
    Ok(Updated {
        remote: e.remote,
        dropped: e.dropped,
    })
}

/// The machine's host key goes with it, so one set up anew can be added again.
#[tauri::command]
fn remote_remove(remotes: Machines<'_>, phone: State<'_, Phone>, id: String) -> CmdResult<()> {
    let host = find(&remotes, &id).map(|r| r.ssh_host);
    remotes.remove(&id)?;
    if let Some(h) = host.filter(|h| !remotes.list().iter().any(|r| r.ssh_host == *h)) {
        phone.ssh.forget(&h)?;
    }
    Ok(())
}

#[tauri::command]
fn remote_disconnect(remotes: Machines<'_>, id: String) {
    remotes.disconnect(&id)
}

#[tauri::command]
async fn remote_connect(
    remotes: Machines<'_>,
    phone: State<'_, Phone>,
    id: String,
) -> CmdResult<Connection> {
    let (remotes, ssh) = (remotes.inner().clone(), phone.ssh.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let r = find(&remotes, &id).ok_or("no such remote")?;
        ssh::connect(&remotes, &ssh, &id, &r.ssh_host, r.daemon_port)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Why a machine that was connected no longer is.
#[tauri::command]
fn remote_why(remotes: Machines<'_>, phone: State<'_, Phone>, id: String) -> Option<String> {
    let r = find(&remotes, &id)?;
    phone.ssh.why(&r.ssh_host, r.daemon_port)
}

fn find(remotes: &Remotes, id: &str) -> Option<Remote> {
    remotes.list().into_iter().find(|r| r.id == id)
}

/// The line that lets this phone in, as `~/.ssh/authorized_keys` wants it.
#[tauri::command]
fn phone_key(phone: State<'_, Phone>) -> String {
    phone.public_key.clone()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let key = keys::load_or_create(&PhoneKeychain)?;
            let public_key = key.public_key().to_openssh()?;
            #[cfg(debug_assertions)]
            let port = sim::ssh_port().unwrap_or(SSH_PORT);
            #[cfg(not(debug_assertions))]
            let port = SSH_PORT;
            let ssh = Ssh::new(key, dir.join("known_hosts"), port);
            let remotes = Arc::new(Remotes::load(
                dir.join("remotes.json"),
                Arc::new(PhoneKeychain),
                ssh.spawner(),
                tcp_probe(),
            ));
            #[cfg(debug_assertions)]
            sim::prepare(app, &remotes, &public_key);
            app.manage(remotes);
            app.manage(Phone { ssh, public_key });
            #[cfg(target_os = "ios")]
            push::prepare(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            remotes_list,
            remote_add,
            remote_update,
            remote_remove,
            remote_disconnect,
            remote_connect,
            remote_why,
            phone_key,
            push::alerts_info,
            push::alerts_seen
        ])
        .run(tauri::generate_context!())
        .expect("the app runs");
}
