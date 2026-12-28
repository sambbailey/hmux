//! Agents looking at and acting on a simulator.

use std::time::Duration;

use serde_json::Value;

/// The screen, as the device is held.
#[derive(Debug, Clone, PartialEq)]
pub struct SimPicture {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub orientation: u32,
    /// False: this device takes no input.
    pub input: bool,
}

/// One part of a gesture or of typing.
#[derive(Debug, Clone, PartialEq)]
pub enum SimStep {
    /// Input as a pane gives it.
    Send(Value),
    Wait(Duration),
}

/// What hmux can do with a simulator, whether or not a pane shows it.
pub trait SimDriver: Send + Sync {
    /// The screen once it has settled. Blocks for up to 5 s.
    fn look(&self, udid: &str) -> Result<SimPicture, String>;
    /// Queues them, in order, behind what is queued already. Never blocks.
    fn act(&self, udid: &str, steps: Vec<SimStep>) -> Result<(), String>;
}
