//! Moving a ticket between the two machines of a linked workspace (see
//! [`crate::tickets::moves`]). The page calls these on each side.

use serde::Deserialize;

use super::tickets::{engine, msg};
use crate::host::Host;
use crate::tickets::db::MoveRow;
use crate::tickets::moves::{self, MoveEnd, MoveFile, MovePackage};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveOutArgs {
    pub workspace_id: String,
    pub id: u32,
    pub machine: String,
}

pub fn ticket_move_out<H: Host>(host: &H, a: MoveOutArgs) -> Result<MovePackage, String> {
    moves::move_out(engine(host)?, &a.workspace_id, a.id, &a.machine).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveFileArgs {
    pub workspace_id: String,
    pub key: String,
    pub n: u32,
}

pub fn ticket_move_file<H: Host>(host: &H, a: MoveFileArgs) -> Result<MoveFile, String> {
    moves::move_file(engine(host)?, &a.workspace_id, &a.key, a.n).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovePutArgs {
    pub workspace_id: String,
    pub key: String,
    pub n: u32,
    pub file: MoveFile,
}

pub fn ticket_move_put<H: Host>(host: &H, a: MovePutArgs) -> Result<(), String> {
    moves::move_put(engine(host)?, &a.workspace_id, &a.key, a.n, &a.file).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveInArgs {
    pub workspace_id: String,
    pub machine: String,
    pub package: MovePackage,
}

pub fn ticket_move_in<H: Host>(host: &H, a: MoveInArgs) -> Result<u32, String> {
    moves::move_in(engine(host)?, &a.workspace_id, &a.machine, &a.package).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveEndArgs {
    pub workspace_id: String,
    pub key: String,
    pub end: MoveEnd,
}

pub fn ticket_move_end<H: Host>(host: &H, a: MoveEndArgs) -> Result<MoveRow, String> {
    moves::move_end(engine(host)?, &a.workspace_id, &a.key, a.end).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovesArgs {
    pub workspace_id: String,
}

pub fn ticket_moves<H: Host>(host: &H, a: MovesArgs) -> Result<Vec<MoveRow>, String> {
    moves::moves(engine(host)?, &a.workspace_id).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardNumbersArgs {
    pub workspace_id: String,
    #[serde(default)]
    pub at_least: Option<u32>,
}

/// The id the board's next ticket gets, after raising it when asked.
pub fn board_numbers<H: Host>(host: &H, a: BoardNumbersArgs) -> Result<u32, String> {
    engine(host)?
        .with_db(|db| match a.at_least {
            Some(n) => db.raise_next_id(&a.workspace_id, n),
            None => db.next_id(&a.workspace_id),
        })
        .map_err(msg)
}
