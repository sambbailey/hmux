//! What the remote runs for a linked Mac.

use super::{base_of, folder, LinkInfo};
use crate::host::Host;

/// What this machine knows about the workspace. No git runs until it is
/// trusted.
pub fn info<H: Host>(host: &H, workspace_id: &str) -> Result<LinkInfo, String> {
    let (path, trusted) = folder(host, workspace_id)?;
    let is_repo = crate::dto::is_repo(&path);
    let base = (trusted && is_repo)
        .then(|| base_of(host, workspace_id).ok().map(|(_, b)| b))
        .flatten();
    Ok(LinkInfo {
        path: path.to_string_lossy().into_owned(),
        base,
        is_repo,
        trusted,
    })
}
