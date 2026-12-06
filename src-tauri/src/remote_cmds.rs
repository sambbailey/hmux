//! Tauri commands for Remotes. They act on this machine (tunnel, keychain),
//! so the daemon never serves them.

use std::sync::Arc;

use tauri::State;

use crate::remotes::{Connection, Remote, RemoteInput, Remotes};
use crate::ssh_tunnel::Status;

type CmdResult<T> = Result<T, String>;

#[tauri::command]
pub fn remotes_list(remotes: State<'_, Arc<Remotes>>) -> Vec<Remote> {
    remotes.list()
}

/// `token` is the daemon's token (`daemon-token` in its data dir).
#[tauri::command]
pub fn remote_add(
    remotes: State<'_, Arc<Remotes>>,
    input: RemoteInput,
    token: String,
) -> CmdResult<Remote> {
    remotes.add(&input, &token)
}

#[tauri::command]
pub fn remote_update(
    remotes: State<'_, Arc<Remotes>>,
    id: String,
    input: RemoteInput,
    token: Option<String>,
) -> CmdResult<Remote> {
    remotes.update(&id, &input, token.as_deref())
}

#[tauri::command]
pub fn remote_remove(remotes: State<'_, Arc<Remotes>>, id: String) -> CmdResult<()> {
    remotes.remove(&id)
}

/// Bring the tunnel up and return the local port and token to connect with.
#[tauri::command]
pub fn remote_connect(remotes: State<'_, Arc<Remotes>>, id: String) -> CmdResult<Connection> {
    remotes.connect(&id)
}

#[tauri::command]
pub fn remote_disconnect(remotes: State<'_, Arc<Remotes>>, id: String) {
    remotes.disconnect(&id)
}

/// The tunnel's state: `connecting`, `up`, `down`, or none when not connected.
#[tauri::command]
pub fn remote_status(remotes: State<'_, Arc<Remotes>>, id: String) -> Option<&'static str> {
    remotes.status(&id).map(|s| match s {
        Status::Connecting => "connecting",
        Status::Up => "up",
        Status::Down => "down",
        Status::Stopped => "stopped",
    })
}
