//! A workspace's link to its twin on a remote (see [`crate::link`]).

use serde::Deserialize;

use super::WorkspaceIdArgs;
use crate::host::Host;
use crate::link::identity::{Filled, Identity};
use crate::link::remote_side::Received;
use crate::link::state::{LinkState, LinkTicket};
use crate::link::{self, LinkInfo, RemoteEnd};

pub fn link_info<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<LinkInfo, String> {
    link::remote_side::info(host, &a.workspace_id)
}

/// Run by the Mac: its git name and email, for a remote that has none.
pub fn link_identity<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<Identity, String> {
    link::identity::mine(host, &a.workspace_id)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkIdentityFillArgs {
    pub workspace_id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

/// Run by the remote: set the git name and email it lacks from the Mac's, in
/// the repo's own config, and say what each one was. Nothing already set changes.
pub fn link_identity_fill<H: Host>(host: &H, a: LinkIdentityFillArgs) -> Result<Filled, String> {
    let from = Identity {
        name: a.name,
        email: a.email,
    };
    link::identity::fill_in(host, &a.workspace_id, &from)
}

/// Unlink. Nothing is deleted but the private refs. Emits `workspaces-changed`.
pub fn link_remove<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<(), String> {
    link::remove(host, &a.workspace_id)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkForgetArgs {
    pub workspace_id: String,
    pub remote_id: String,
    pub remote_workspace_id: String,
}

/// Forget a remote unlinked earlier, once its moves are finished. Emits
/// `workspaces-changed`.
pub fn link_forget<H: Host>(host: &H, a: LinkForgetArgs) -> Result<(), String> {
    link::forget(host, &a.workspace_id, &a.remote_id, &a.remote_workspace_id)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkOptionsArgs {
    pub workspace_id: String,
    #[serde(flatten)]
    pub options: link::LinkOptions,
}

/// The link's settings. Emits `workspaces-changed`.
pub fn link_options<H: Host>(host: &H, a: LinkOptionsArgs) -> Result<(), String> {
    link::set_options(host, &a.workspace_id, &a.options)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkSetArgs {
    pub workspace_id: String,
    pub end: RemoteEnd,
    pub remote_workspace_id: String,
}

pub fn link_set<H: Host>(host: &H, a: LinkSetArgs) -> Result<(), String> {
    link::set(host, &a.workspace_id, &a.end, &a.remote_workspace_id)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkEndArgs {
    pub workspace_id: String,
    pub end: RemoteEnd,
}

pub fn link_fetch<H: Host>(host: &H, a: LinkEndArgs) -> Result<String, String> {
    link::fetch(host, &a.workspace_id, &a.end)
}

#[derive(Debug, serde::Serialize)]
pub struct Sent {
    pub sha: String,
}

pub fn link_send<H: Host>(host: &H, a: LinkEndArgs) -> Result<Sent, String> {
    link::send(host, &a.workspace_id, &a.end).map(|sha| Sent { sha })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkReceiveArgs {
    pub workspace_id: String,
    pub sha: String,
}

/// Run by the remote.
pub fn link_receive<H: Host>(host: &H, a: LinkReceiveArgs) -> Result<Received, String> {
    let (repo, base) = link::base_of(host, &a.workspace_id)?;
    link::remote_side::receive(&repo, &base, &a.sha)
}

/// Run by the remote.
pub fn link_tickets<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<Vec<LinkTicket>, String> {
    link::remote_side::tickets(host, &a.workspace_id)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkStateArgs {
    pub workspace_id: String,
    #[serde(default)]
    pub tickets: Vec<LinkTicket>,
}

/// `None` when the workspace isn't linked.
pub fn link_state<H: Host>(host: &H, a: LinkStateArgs) -> Result<Option<LinkState>, String> {
    link::state::of(host, &a.workspace_id, a.tickets)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkBringInArgs {
    pub workspace_id: String,
    #[serde(default)]
    pub accept_rewritten: bool,
}

/// Returns at once; `link-changed` follows.
pub fn link_bring_in<H: Host>(host: &H, a: LinkBringInArgs) -> Result<(), String> {
    link::bring::bring_in(host, &a.workspace_id, a.accept_rewritten)
}

pub fn link_undo<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<(), String> {
    link::bring::undo(host, &a.workspace_id)
}

pub fn link_push<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<(), String> {
    link::bring::push(host, &a.workspace_id)
}

pub fn link_dismiss<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<(), String> {
    link::bring::dismiss(host, &a.workspace_id)
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fixing {
    pub ticket_id: u32,
}

pub fn link_fix<H: Host>(host: &H, a: LinkBringInArgs) -> Result<Fixing, String> {
    link::fix::fix(host, &a.workspace_id, a.accept_rewritten).map(|ticket_id| Fixing { ticket_id })
}

/// Run by the remote: the linked Mac is connected.
pub fn link_here<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<(), String> {
    link::remote_side::here(host, &a.workspace_id, crate::app_state::now_ms());
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkBaseReadyArgs {
    pub workspace_id: String,
    pub nonce: u64,
}

/// Run by the remote: the Mac answered `link-wants-base`.
pub fn link_base_ready<H: Host>(host: &H, a: LinkBaseReadyArgs) -> Result<(), String> {
    let _ = a.workspace_id;
    link::remote_side::base_ready(host, a.nonce);
    Ok(())
}

pub fn link_changes<H: Host>(
    host: &H,
    a: WorkspaceIdArgs,
) -> Result<Vec<crate::tickets::commands::FileChangeDto>, String> {
    link::state::changes(host, &a.workspace_id)
}
