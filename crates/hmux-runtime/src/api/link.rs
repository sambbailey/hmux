//! A workspace's link to its twin on a remote (see [`crate::link`]).

use serde::Deserialize;

use super::WorkspaceIdArgs;
use crate::host::Host;
use crate::link::remote_side::Received;
use crate::link::state::{LinkState, LinkTicket};
use crate::link::{self, LinkInfo, RemoteEnd};

pub fn link_info<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<LinkInfo, String> {
    link::remote_side::info(host, &a.workspace_id)
}

/// Unlink. Nothing is deleted but the private refs. Emits `workspaces-changed`.
pub fn link_remove<H: Host>(host: &H, a: WorkspaceIdArgs) -> Result<(), String> {
    link::remove(host, &a.workspace_id)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkOptionsArgs {
    pub workspace_id: String,
    pub auto_bring_in: bool,
    pub push_after: bool,
}

/// The link's two settings. Emits `workspaces-changed`.
pub fn link_options<H: Host>(host: &H, a: LinkOptionsArgs) -> Result<(), String> {
    link::set_options(host, &a.workspace_id, a.auto_bring_in, a.push_after)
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
