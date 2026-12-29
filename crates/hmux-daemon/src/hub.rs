//! Fan-out of runtime events to connected clients, with a bounded queue per
//! client: a client that stops reading is dropped, never waited for.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::protocol::ServerFrame;
use crate::wake::Waker;

/// Something to write to one client's socket.
#[derive(Debug)]
pub enum Out {
    Frame(ServerFrame),
    /// A binary frame (terminal bytes).
    Binary(Vec<u8>),
    Close,
}

/// The sending half of one client's bounded queue.
#[derive(Clone)]
pub struct ClientOut {
    tx: SyncSender<Out>,
    lagged: Arc<AtomicBool>,
    /// Terminal bytes in the queue.
    queued: Arc<AtomicUsize>,
    /// Tells the connection that something was queued.
    waker: Option<Waker>,
}

impl ClientOut {
    pub fn channel(cap: usize) -> (ClientOut, Receiver<Out>) {
        let (tx, rx) = sync_channel(cap);
        (
            ClientOut {
                tx,
                lagged: Arc::new(AtomicBool::new(false)),
                queued: Arc::default(),
                waker: None,
            },
            rx,
        )
    }

    /// Every push from now on wakes `waker`.
    pub fn with_waker(mut self, waker: Waker) -> ClientOut {
        self.waker = Some(waker);
        self
    }

    /// Queue `o` without waiting. A full queue marks the client lagged (the
    /// connection then closes it); a closed one just reports false.
    pub fn push(&self, o: Out) -> bool {
        let bytes = match &o {
            Out::Binary(b) => b.len(),
            _ => 0,
        };
        // Counted first: the other side may take it at once.
        self.queued.fetch_add(bytes, Ordering::SeqCst);
        let sent = self.tx.try_send(o);
        if sent.is_err() {
            self.sent(bytes);
        }
        let queued = match sent {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                self.lagged.store(true, Ordering::SeqCst);
                false
            }
            Err(TrySendError::Disconnected(_)) => false,
        };
        if let Some(w) = &self.waker {
            w.wake();
        }
        queued
    }

    /// Terminal bytes queued and not yet sent.
    pub fn backlog(&self) -> usize {
        self.queued.load(Ordering::SeqCst)
    }

    /// `bytes` taken from the queue have gone out.
    pub fn sent(&self, bytes: usize) {
        self.queued.fetch_sub(bytes, Ordering::SeqCst);
    }

    pub fn lagged(&self) -> bool {
        self.lagged.load(Ordering::SeqCst)
    }
}

/// Every client that asked for events.
#[derive(Default)]
pub struct Hub {
    /// With the connection each is of.
    subs: Mutex<Vec<(u64, ClientOut)>>,
}

impl Hub {
    pub fn subscribe(&self, conn: u64, c: ClientOut) {
        let mut subs = self.subs.lock().unwrap_or_else(|p| p.into_inner());
        subs.push((conn, c));
    }

    pub fn publish(&self, event: &str, data: Value) {
        self.publish_to(event, data, |_| true);
    }

    /// To the connections `wanted` says yes to.
    pub fn publish_to(&self, event: &str, data: Value, wanted: impl Fn(u64) -> bool) {
        let mut subs = self.subs.lock().unwrap_or_else(|p| p.into_inner());
        subs.retain(|(conn, c)| {
            if !wanted(*conn) {
                return true;
            }
            c.push(Out::Frame(ServerFrame::Event {
                event: event.to_string(),
                data: data.clone(),
            }))
        });
    }

    pub fn subscriber_count(&self) -> usize {
        self.subs.lock().unwrap_or_else(|p| p.into_inner()).len()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    fn drain(rx: &Receiver<Out>) -> Vec<String> {
        let mut v = Vec::new();
        while let Ok(o) = rx.recv_timeout(Duration::from_millis(20)) {
            if let Out::Frame(ServerFrame::Event { event, .. }) = o {
                v.push(event);
            }
        }
        v
    }

    #[test]
    fn publish_reaches_every_subscriber() {
        let hub = Hub::default();
        let (a, rx_a) = ClientOut::channel(8);
        let (b, rx_b) = ClientOut::channel(8);
        hub.subscribe(1, a);
        hub.subscribe(2, b);
        hub.publish("workspaces-changed", json!({}));
        assert_eq!(drain(&rx_a), ["workspaces-changed"]);
        assert_eq!(drain(&rx_b), ["workspaces-changed"]);
    }

    #[test]
    fn a_slow_subscriber_is_marked_lagged_and_the_others_keep_up() {
        let hub = Hub::default();
        let (slow, _never_read) = ClientOut::channel(2);
        let (fast, rx_fast) = ClientOut::channel(64);
        hub.subscribe(3, slow.clone());
        hub.subscribe(4, fast);
        for i in 0..5 {
            hub.publish(&format!("e{i}"), json!({}));
        }
        assert!(slow.lagged(), "overflow marks the client lagged");
        assert_eq!(drain(&rx_fast), ["e0", "e1", "e2", "e3", "e4"]);
        assert_eq!(hub.subscriber_count(), 1, "the lagged one is dropped");
    }

    #[test]
    fn a_closed_subscriber_is_dropped() {
        let hub = Hub::default();
        let (a, rx) = ClientOut::channel(8);
        hub.subscribe(5, a);
        drop(rx);
        hub.publish("x", json!({}));
        assert_eq!(hub.subscriber_count(), 0);
    }

    #[test]
    fn push_reports_whether_it_was_queued() {
        let (c, _rx) = ClientOut::channel(1);
        assert!(c.push(Out::Binary(vec![1])));
        assert!(!c.push(Out::Binary(vec![2])), "full");
        assert!(c.lagged());
    }

    #[test]
    fn backlog_counts_queued_bytes_and_falls_as_they_are_sent() {
        let (c, rx) = ClientOut::channel(2);
        assert_eq!(c.backlog(), 0);
        c.push(Out::Binary(vec![0; 10]));
        c.push(Out::Binary(vec![0; 5]));
        assert_eq!(c.backlog(), 15);
        // Refused: never queued, so never sent either.
        c.push(Out::Binary(vec![0; 99]));
        assert_eq!(c.backlog(), 15);
        let Ok(Out::Binary(b)) = rx.recv() else {
            panic!()
        };
        c.sent(b.len());
        assert_eq!(c.backlog(), 5);
    }
}
