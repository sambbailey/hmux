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
/// Captures in a row without a flood that mean the same while the screen still
/// changes (a spinner, a slow log).
const SLOW: u32 = 4;
/// Most captures to wait for that, once it has been wrong several times.
const SLOW_MAX: u32 = 64;
/// A flood this soon after going on means it was too early.
const TOO_EARLY: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub struct Flow {
    window: Option<Instant>,
    in_window: usize,
    paused: bool,
    equal: u32,
    slow: u32,
    /// Slow captures to wait for; doubles each time a flood comes straight back.
    patience: u32,
    resumed: Option<Instant>,
    /// Bytes of the last snapshot that may still be queued. They are no sign
    /// of a slow viewer, or a snapshot would be followed by a pause at once.
    snapshot: usize,
    /// A changed screen was not shown because the viewer was behind.
    owed: bool,
}

impl Default for Flow {
    fn default() -> Self {
        Flow {
            window: None,
            in_window: 0,
            paused: false,
            equal: 0,
            slow: 0,
            patience: SLOW,
            resumed: None,
            snapshot: 0,
            owed: false,
        }
    }
}

impl Flow {
    /// Output goes on, from a new snapshot.
    pub fn restart(&mut self) {
        *self = Flow {
            patience: self.patience,
            resumed: self.resumed,
            ..Flow::default()
        };
    }

    /// A snapshot of `bytes` was queued.
    pub fn snapshot_sent(&mut self, bytes: usize) {
        self.snapshot = bytes;
    }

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
        self.snapshot = self.snapshot.min(backlog);
        if self.in_window <= FLOOD && backlog - self.snapshot <= BEHIND {
            return Action::None;
        }
        let early = self
            .resumed
            .is_some_and(|t| now.duration_since(t) < TOO_EARLY);
        *self = Flow {
            paused: true,
            patience: if early {
                (self.patience * 2).min(SLOW_MAX)
            } else {
                SLOW
            },
            ..Flow::default()
        };
        Action::Pause
    }

    /// While paused: the screen was captured again. `flooding`: much more than a
    /// screen went by since the last capture.
    pub fn on_tick(
        &mut self,
        screen_changed: bool,
        flooding: bool,
        backlog: usize,
        now: Instant,
    ) -> Action {
        self.owed |= screen_changed;
        self.slow = if flooding { 0 } else { self.slow + 1 };
        if !self.paused || backlog > CAUGHT_UP {
            return Action::None;
        }
        let changed = std::mem::take(&mut self.owed);
        self.equal = if changed { 0 } else { self.equal + 1 };
        if self.equal >= CALM || self.slow >= self.patience {
            self.restart();
            self.resumed = Some(now);
            return Action::Resume;
        }
        if changed {
            Action::Repaint
        } else {
            Action::None
        }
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
    fn a_snapshot_still_queued_is_not_a_slow_client() {
        let (mut f, t) = (Flow::default(), Instant::now());
        f.snapshot_sent(650 * KB);
        assert_eq!(f.on_output(100, 650 * KB, t), Action::None);
        assert_eq!(f.on_output(100, 100 * KB, t), Action::None);
        // It has gone out by now, so this is all new.
        assert_eq!(f.on_output(100, 400 * KB, t), Action::Pause);
    }

    #[test]
    fn resumes_after_two_equal_screens() {
        let t = Instant::now();
        let mut f = paused(t);
        assert_eq!(f.on_tick(true, true, 0, t), Action::Repaint);
        assert_eq!(f.on_tick(false, true, 0, t), Action::None);
        assert_eq!(f.on_tick(true, true, 0, t), Action::Repaint);
        assert_eq!(f.on_tick(false, true, 0, t), Action::None);
        assert_eq!(f.on_tick(false, true, 0, t), Action::Resume);
        // Live again: the next flood pauses again.
        assert_eq!(f.on_output(300 * KB, 0, t), Action::Pause);
    }

    #[test]
    fn stays_paused_while_backlogged() {
        let t = Instant::now();
        let mut f = paused(t);
        // A repaint would only add to the backlog.
        assert_eq!(f.on_tick(true, true, 100 * KB, t), Action::None);
        for _ in 0..5 {
            assert_eq!(f.on_tick(false, true, 100 * KB, t), Action::None);
        }
        // The skipped repaint is still owed.
        assert_eq!(f.on_tick(false, true, 0, t), Action::Repaint);
        assert_eq!(f.on_tick(false, true, 0, t), Action::None);
        assert_eq!(f.on_tick(false, true, 0, t), Action::Resume);
    }

    #[test]
    fn a_changing_screen_resumes_once_the_flood_is_over() {
        let t = Instant::now();
        let mut f = paused(t);
        assert_eq!(f.on_tick(true, true, 0, t), Action::Repaint);
        for _ in 0..3 {
            assert_eq!(f.on_tick(true, false, 0, t), Action::Repaint);
        }
        assert_eq!(f.on_tick(true, false, 0, t), Action::Resume);
    }

    #[test]
    fn a_flood_that_comes_straight_back_waits_longer_each_time() {
        // A full-screen program that redraws nonstop never scrolls.
        let mut t = Instant::now();
        let mut f = paused(t);
        let mut waits = Vec::new();
        for _ in 0..7 {
            let mut n = 1;
            while f.on_tick(true, false, 0, t) != Action::Resume {
                n += 1;
            }
            waits.push(n);
            f.restart();
            t += Duration::from_millis(100);
            assert_eq!(f.on_output(300 * KB, 0, t), Action::Pause);
        }
        assert_eq!(waits, [4, 8, 16, 32, 64, 64, 64]);
        // A flood much later starts over.
        while f.on_tick(true, false, 0, t) != Action::Resume {}
        t += Duration::from_secs(5);
        assert_eq!(f.on_output(300 * KB, 0, t), Action::Pause);
        for _ in 0..3 {
            assert_eq!(f.on_tick(true, false, 0, t), Action::Repaint);
        }
        assert_eq!(f.on_tick(true, false, 0, t), Action::Resume);
    }
}
