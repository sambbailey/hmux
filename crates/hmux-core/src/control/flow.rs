//! When a pane prints faster than the window can show it: pause tmux, show
//! only the visible screen, then catch up with one snapshot.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    /// Stop tmux sending this pane's output.
    Pause,
    /// Show the captured screen.
    Repaint,
    /// Start output again, from a full snapshot.
    Resume,
}

/// More than this within [`WINDOW`] is a flood.
const FLOOD: usize = 256 * 1024;
const WINDOW: Duration = Duration::from_millis(50);
/// A viewer this far behind is too slow; below [`CAUGHT_UP`] it may go on.
const BEHIND: usize = 256 * 1024;
const CAUGHT_UP: usize = 32 * 1024;
/// Equal captures in a row that mean the output has calmed.
const CALM: u32 = 2;

#[derive(Debug, Default)]
pub struct Flow {
    window: Option<Instant>,
    in_window: usize,
    paused: bool,
    equal: u32,
    /// A changed screen was not shown because the viewer was behind.
    owed: bool,
}

impl Flow {
    /// `bytes` of output arrived; `backlog` bytes are still waiting to be sent on.
    pub fn on_output(&mut self, bytes: usize, backlog: usize, now: Instant) -> Action {
        if self.paused {
            return Action::None;
        }
        match self.window {
            Some(t) if now.duration_since(t) < WINDOW => self.in_window += bytes,
            _ => {
                self.window = Some(now);
                self.in_window = bytes;
            }
        }
        if self.in_window <= FLOOD && backlog <= BEHIND {
            return Action::None;
        }
        *self = Flow {
            paused: true,
            ..Flow::default()
        };
        Action::Pause
    }

    /// While paused: the screen was captured again.
    pub fn on_tick(&mut self, screen_changed: bool, backlog: usize) -> Action {
        self.owed |= screen_changed;
        if !self.paused || backlog > CAUGHT_UP {
            return Action::None;
        }
        if std::mem::take(&mut self.owed) {
            self.equal = 0;
            return Action::Repaint;
        }
        self.equal += 1;
        if self.equal < CALM {
            return Action::None;
        }
        *self = Flow::default();
        Action::Resume
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KB: usize = 1024;

    fn paused(now: Instant) -> Flow {
        let mut f = Flow::default();
        assert_eq!(f.on_output(300 * KB, 0, now), Action::Pause);
        f
    }

    #[test]
    fn keystrokes_never_pause() {
        let (mut f, t) = (Flow::default(), Instant::now());
        for i in 0..100_000 {
            assert_eq!(
                f.on_output(40, 0, t + Duration::from_millis(i)),
                Action::None
            );
        }
    }

    #[test]
    fn steady_output_below_the_limit_never_pauses() {
        let (mut f, t) = (Flow::default(), Instant::now());
        for i in 0..100 {
            assert_eq!(
                f.on_output(200 * KB, 0, t + Duration::from_millis(60 * i)),
                Action::None
            );
        }
    }

    #[test]
    fn a_flood_pauses_once() {
        let (mut f, t) = (Flow::default(), Instant::now());
        assert_eq!(f.on_output(200 * KB, 0, t), Action::None);
        assert_eq!(
            f.on_output(100 * KB, 0, t + Duration::from_millis(20)),
            Action::Pause
        );
        assert_eq!(
            f.on_output(900 * KB, 0, t + Duration::from_millis(30)),
            Action::None
        );
    }

    #[test]
    fn a_slow_client_pauses() {
        let (mut f, t) = (Flow::default(), Instant::now());
        assert_eq!(f.on_output(100, 200 * KB, t), Action::None);
        assert_eq!(f.on_output(100, 300 * KB, t), Action::Pause);
    }

    #[test]
    fn resumes_after_two_equal_screens() {
        let t = Instant::now();
        let mut f = paused(t);
        assert_eq!(f.on_tick(true, 0), Action::Repaint);
        assert_eq!(f.on_tick(false, 0), Action::None);
        assert_eq!(f.on_tick(true, 0), Action::Repaint);
        assert_eq!(f.on_tick(false, 0), Action::None);
        assert_eq!(f.on_tick(false, 0), Action::Resume);
        // Live again: the next flood pauses again.
        assert_eq!(f.on_output(300 * KB, 0, t), Action::Pause);
    }

    #[test]
    fn stays_paused_while_backlogged() {
        let t = Instant::now();
        let mut f = paused(t);
        // A repaint would only add to the backlog.
        assert_eq!(f.on_tick(true, 100 * KB), Action::None);
        for _ in 0..5 {
            assert_eq!(f.on_tick(false, 100 * KB), Action::None);
        }
        // The skipped repaint is still owed.
        assert_eq!(f.on_tick(false, 0), Action::Repaint);
        assert_eq!(f.on_tick(false, 0), Action::None);
        assert_eq!(f.on_tick(false, 0), Action::Resume);
    }
}
