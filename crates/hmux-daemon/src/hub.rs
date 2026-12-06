//! Fan-out of runtime events to connected clients, with a bounded queue per
//! client: a client that stops reading is dropped, never waited for.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::protocol::ServerFrame;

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
}

impl ClientOut {
    pub fn channel(cap: usize) -> (ClientOut, Receiver<Out>) {
        let (tx, rx) = sync_channel(cap);
        (
            ClientOut {
                tx,
                lagged: Arc::new(AtomicBool::new(false)),
            },
            rx,
        )
    }

    /// Queue `o` without waiting. A full queue marks the client lagged (the
    /// connection then closes it); a closed one just reports false.
    pub fn push(&self, o: Out) -> bool {
        match self.tx.try_send(o) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                self.lagged.store(true, Ordering::SeqCst);
                false
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    pub fn lagged(&self) -> bool {
        self.lagged.load(Ordering::SeqCst)
    }
}

/// Every client that asked for events.
#[derive(Default)]
pub struct Hub {
    subs: Mutex<Vec<ClientOut>>,
}

impl Hub {
    pub fn subscribe(&self, c: ClientOut) {
        self.subs.lock().unwrap_or_else(|p| p.into_inner()).push(c);
    }

    pub fn publish(&self, event: &str, data: Value) {
        let mut subs = self.subs.lock().unwrap_or_else(|p| p.into_inner());
        subs.retain(|c| {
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
        hub.subscribe(a);
        hub.subscribe(b);
        hub.publish("workspaces-changed", json!({}));
        assert_eq!(drain(&rx_a), ["workspaces-changed"]);
        assert_eq!(drain(&rx_b), ["workspaces-changed"]);
    }

    #[test]
    fn a_slow_subscriber_is_marked_lagged_and_the_others_keep_up() {
        let hub = Hub::default();
        let (slow, _never_read) = ClientOut::channel(2);
        let (fast, rx_fast) = ClientOut::channel(64);
        hub.subscribe(slow.clone());
        hub.subscribe(fast);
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
        hub.subscribe(a);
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
}
