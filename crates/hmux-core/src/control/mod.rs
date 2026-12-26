//! A terminal tab's pane through tmux *control mode*.
//!
//! `tmux attach` redraws a screen for its client, so history and selection
//! live in tmux. In control mode tmux forwards the program's raw output
//! instead, and xterm.js keeps the history itself.

pub mod parser;
pub mod snapshot;
