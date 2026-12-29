//! Which machine alerts for a tab. Two Macs may have the same tab: this one, whose
//! server this is, and one that uses it as a remote. Only the one the tab is
//! used from alerts for it.

use std::collections::{HashMap, HashSet};

/// The app on another Mac, by its install id. None is this machine.
pub type Side = Option<String>;

/// The clients that get an alert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum To {
    Everyone,
    Only(Side),
}

/// What is known of a tab when an alert for it is raised.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tab {
    pub parent: Option<String>,
    /// The app that runs its Claude.
    pub run_on: Option<String>,
}

#[derive(Default)]
pub struct AlertRoute {
    /// The connections that said which app they are. A window of this machine
    /// says none, and neither does a phone.
    apps: HashMap<u64, String>,
    /// This machine's own app is there to show alerts.
    links: HashSet<u64>,
    /// Where each tab was last opened, written to or answered.
    used: HashMap<String, Side>,
    /// Where hmux was last in front, for a tab nobody has used yet.
    front: Side,
    /// The connections whose app says its window is in front.
    active: HashSet<u64>,
    /// The tab a connection opened before it said whose it is, and where that
    /// tab was used until then.
    early: HashMap<u64, (String, Option<Side>)>,
    tabs: HashMap<String, Tab>,
}

impl AlertRoute {
    pub fn side(&self, conn: u64) -> Side {
        self.apps.get(&conn).cloned()
    }

    /// Whether that is news.
    pub fn is_app(&mut self, conn: u64, app_id: &str) -> bool {
        if self.apps.insert(conn, app_id.to_string()).is_some() {
            return false;
        }
        // What it did before counted as done on this machine.
        if self.active.contains(&conn) {
            self.in_front(conn);
        }
        if let Some((agent_id, before)) = self.early.remove(&conn) {
            match before {
                Some(side) => self.used.insert(agent_id.clone(), side),
                None => self.used.remove(&agent_id),
            };
            self.opened(conn, &agent_id);
        }
        true
    }

    pub fn link_up(&mut self, conn: u64) {
        self.links.insert(conn);
    }

    /// Whether `conn` was another Mac's.
    pub fn ended(&mut self, conn: u64) -> bool {
        self.links.remove(&conn);
        self.active.remove(&conn);
        self.early.remove(&conn);
        let was_app = self.apps.remove(&conn).is_some();
        if self.front.as_ref().is_some_and(|app| !self.is_here(app)) {
            self.front = None;
        }
        was_app
    }

    /// The machine the owner was last at.
    pub fn front(&self) -> &Side {
        &self.front
    }

    /// Whether `app_id` still has a connection.
    pub fn is_here(&self, app_id: &str) -> bool {
        self.apps.values().any(|a| a == app_id)
    }

    /// The app of `conn` says whether its window is in front.
    pub fn active(&mut self, conn: u64, active: bool) {
        if active {
            self.active.insert(conn);
            self.in_front(conn);
        } else {
            self.active.remove(&conn);
        }
    }

    fn in_front(&mut self, conn: u64) {
        self.front = self.side(conn);
    }

    /// Whether the tab was another machine's until now.
    pub fn used(&mut self, conn: u64, agent_id: &str) -> bool {
        self.in_front(conn);
        let side = self.side(conn);
        let before = self.used.insert(agent_id.to_string(), side.clone());
        !self.apps.is_empty() && before != Some(side)
    }

    /// The tab is on screen over `conn`. That is using it only where hmux is
    /// in front: a window also says it by itself, when it loads or reconnects.
    /// Then: whether the tab was another machine's.
    pub fn opened(&mut self, conn: u64, agent_id: &str) -> Option<bool> {
        let side = self.side(conn);
        if side.is_none() {
            let before = self.used.get(agent_id).cloned();
            self.early.insert(conn, (agent_id.to_string(), before));
        }
        let in_front = self.active.iter().any(|c| self.side(*c) == side);
        in_front.then(|| self.used(conn, agent_id))
    }

    /// Typed into a terminal. A terminal also answers its program by itself,
    /// which does not count: only the Mac in front is typed on.
    pub fn typed(&mut self, conn: u64, agent_id: &str) {
        let side = self.side(conn);
        if side == self.front && self.used.get(agent_id) != Some(&side) {
            self.used.insert(agent_id.to_string(), side);
        }
    }

    /// The tabs there are now.
    pub fn set_tabs(&mut self, tabs: HashMap<String, Tab>) {
        self.used.retain(|id, _| tabs.contains_key(id));
        self.tabs = tabs;
    }

    pub fn to(&self, agent_id: &str) -> To {
        let tab = self.tabs.get(agent_id);
        // A subagent's alert is for whoever uses its lead.
        let lead = tab.and_then(|t| t.parent.as_deref());
        let used = self
            .used
            .get(agent_id)
            .or_else(|| self.used.get(lead?))
            .unwrap_or(&self.front);
        let side = match tab {
            Some(t) if t.run_on.is_some() => &t.run_on,
            // Not known: this machine's app may leave it out as another's.
            None if !agent_id.is_empty() => return To::Everyone,
            _ => used,
        };
        match side {
            Some(app) if self.is_here(app) => To::Only(side.clone()),
            // That Mac is away, or it is this one, which may have no app.
            _ if !self.links.is_empty() => To::Only(None),
            _ => To::Everyone,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: u64 = 1;
    const FAR: u64 = 2;
    const LINK: u64 = 3;

    fn far() -> To {
        To::Only(Some("far".into()))
    }

    fn tab(parent: Option<&str>, run_on: Option<&str>) -> Tab {
        Tab {
            parent: parent.map(String::from),
            run_on: run_on.map(String::from),
        }
    }

    /// This Mac's app and window, another Mac's, and four tabs.
    fn both() -> AlertRoute {
        let mut r = AlertRoute::default();
        r.link_up(LINK);
        r.is_app(FAR, "far");
        r.set_tabs(HashMap::from([
            ("a".into(), tab(None, None)),
            ("b".into(), tab(None, None)),
            ("sub".into(), tab(Some("a"), None)),
            ("there".into(), tab(None, Some("far"))),
        ]));
        r
    }

    #[test]
    fn the_mac_a_tab_is_used_from_alerts_for_it_and_its_subagents() {
        let mut r = both();
        r.used(FAR, "a");
        r.used(HERE, "b");
        assert_eq!((r.to("a"), r.to("sub")), (far(), far()));
        assert_eq!(r.to("b"), To::Only(None));
        r.used(HERE, "a");
        assert_eq!(r.to("a"), To::Only(None));
    }

    #[test]
    fn a_tab_nobody_used_goes_to_the_mac_last_in_front() {
        let mut r = both();
        assert_eq!(r.to("b"), To::Only(None));
        r.active(FAR, true);
        assert_eq!((r.to("b"), r.to("")), (far(), far()));
    }

    #[test]
    fn a_tab_run_on_another_mac_is_always_that_ones() {
        let mut r = both();
        r.used(HERE, "there");
        assert_eq!(r.to("there"), far());
    }

    #[test]
    fn an_alert_is_not_lost_when_its_mac_is_away() {
        let mut r = both();
        r.used(FAR, "a");
        assert!(r.ended(FAR));
        assert_eq!(r.to("a"), To::Only(None));
        // It is that Mac's again once it is back.
        r.is_app(9, "far");
        assert_eq!(r.to("a"), far());
        // A server with no app of its own, and a tab it does not know.
        let mut r = both();
        assert!(!r.ended(LINK));
        assert_eq!(r.to("b"), To::Everyone);
        assert_eq!(both().to("new"), To::Everyone);
    }

    #[test]
    fn only_typing_on_the_mac_in_front_counts() {
        let mut r = both();
        r.used(FAR, "a");
        r.typed(HERE, "a");
        assert_eq!(r.to("a"), far());
        r.active(LINK, true);
        r.typed(HERE, "a");
        assert_eq!(r.to("a"), To::Only(None));
    }

    #[test]
    fn opening_a_tab_counts_only_where_hmux_is_in_front() {
        let mut r = both();
        r.used(HERE, "a");
        assert_eq!(r.opened(FAR, "a"), None);
        assert_eq!(r.to("a"), To::Only(None));
        r.active(FAR, true);
        assert_eq!(r.opened(FAR, "a"), Some(true));
        assert_eq!(r.opened(FAR, "a"), Some(false));
        assert_eq!(r.to("a"), far());
        // The window here is not the connection that says it is in front.
        r.active(LINK, true);
        assert_eq!(r.opened(HERE, "a"), Some(true));
        assert_eq!(r.to("a"), To::Only(None));
    }

    #[test]
    fn what_a_mac_did_before_it_said_who_it_is_counts_as_its_own() {
        let mut r = both();
        r.active(LINK, true);
        r.used(HERE, "b");
        // Back in the background: the tab stays where it was used.
        r.used(FAR, "a");
        r.opened(9, "a");
        r.is_app(9, "far");
        assert_eq!(r.to("a"), far());
        // Back in front: the tab on its screen is its own.
        r.active(10, true);
        r.opened(10, "b");
        assert!(r.is_app(10, "far"));
        assert!(!r.is_app(10, "far"));
        assert_eq!((r.to("b"), r.to("")), (far(), far()));
    }
}
