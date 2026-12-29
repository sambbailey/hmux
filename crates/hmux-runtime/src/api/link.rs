//! A workspace's link to its twin on a remote (see [`crate::link`]).

use serde::Deserialize;

use super::WorkspaceIdArgs;
use crate::host::Host;
use crate::link::{self, LinkInfo};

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
