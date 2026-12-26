//! Where a terminal tab's output goes. The desktop app wraps a Tauri
//! `Channel`; the daemon wraps a WebSocket stream.

/// A sink for one attached pane's bytes. `send` may be called from the
/// pane's reader thread.
pub trait PtyOut: Send + Sync + 'static {
    fn send(&self, bytes: &[u8]);

    /// Bytes sent but still queued for the viewer. A terminal that prints
    /// faster than its viewer reads is held back by this.
    fn backlog(&self) -> usize {
        0
    }
}
