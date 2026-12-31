//! The saved servers, in `servers.json`. No secrets are in it.

use std::path::PathBuf;
use std::sync::Mutex;

use hmux_remotes::ssh_tunnel;
use serde::{Deserialize, Serialize};

use crate::app_state::lock;
use crate::eventlog;

const MAX_NAME: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StayConnected {
    /// From when hmux starts.
    Always,
    /// From when the first shell is opened.
    AfterFirstUse,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub id: String,
    pub name: String,
    /// A hostname, an IP address or a name from the ssh config.
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Where a shell starts; None: the home folder there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub stay_connected: StayConnected,
}

impl Server {
    /// `user@host`, or the host alone: the one argument naming where ssh goes.
    pub fn address(&self) -> String {
        match &self.user {
            Some(u) => format!("{u}@{}", self.host),
            None => self.host.clone(),
        }
    }
}

/// What the form sends for add and edit.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInput {
    pub name: String,
    pub address: String,
    #[serde(default)]
    pub folder: Option<String>,
    pub stay_connected: StayConnected,
}

/// `user@host` or `host`. A port, a key or a jump host is for the ssh config.
pub fn parse_address(address: &str) -> Result<(String, Option<String>), String> {
    let address = address.trim();
    if address.is_empty() {
        return Err("Enter an address, like deploy@example.com.".into());
    }
    let (user, host) = match address.split_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, address),
    };
    if let Some((h, port)) = host.split_once(':') {
        if !h.is_empty() && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(
                "Set the port in your SSH config, and enter the address without it.".into(),
            );
        }
    }
    ssh_tunnel::validate_destination(host, user)
        .map_err(|_| "Enter an address like deploy@example.com, or a name from your SSH config.")?;
    Ok((host.to_string(), user.map(str::to_string)))
}

/// The input as a server with this id. Names must be free among `others`.
fn checked<'a>(
    id: String,
    i: ServerInput,
    mut others: impl Iterator<Item = &'a Server>,
) -> Result<Server, String> {
    let name = i.name.trim().to_string();
    if name.is_empty() {
        return Err("Enter a name.".into());
    }
    if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(format!("Use a name of at most {MAX_NAME} characters."));
    }
    let (host, user) = parse_address(&i.address)?;
    if others.any(|s| s.name.to_lowercase() == name.to_lowercase()) {
        return Err(format!("There is already a server named {name}."));
    }
    let folder = i.folder.map(|f| f.trim().to_string());
    let folder = folder.filter(|f| !f.is_empty());
    if folder
        .as_ref()
        .is_some_and(|f| f.chars().any(char::is_control))
    {
        return Err("The folder can't hold a line break.".into());
    }
    Ok(Server {
        id,
        name,
        host,
        user,
        folder,
        stay_connected: i.stay_connected,
    })
}

pub struct List {
    path: PathBuf,
    servers: Mutex<Vec<Server>>,
}

impl List {
    /// The list as saved. One that can't be understood is kept as `.bad`, and
    /// the list starts empty.
    pub fn load(path: PathBuf) -> List {
        let servers = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Vec<Server>>(&bytes)
                .map_err(|e| e.to_string())
                // Edited by hand: nothing in it may reach ssh as an option.
                .and_then(|l| {
                    l.iter()
                        .try_for_each(|s| {
                            // The id names the control socket.
                            if s.id.is_empty() || !s.id.bytes().all(|b| b.is_ascii_alphanumeric()) {
                                return Err(format!("not a server id: {:?}", s.id));
                            }
                            ssh_tunnel::validate_destination(&s.host, s.user.as_deref())
                        })
                        .map(|()| l)
                })
                .unwrap_or_else(|e| {
                    eventlog::log(format!("servers.json not understood, kept as .bad: {e}"));
                    let _ = std::fs::rename(&path, path.with_extension("json.bad"));
                    vec![]
                }),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eventlog::log(format!("servers.json not read: {e}"));
                }
                vec![]
            }
        };
        List {
            path,
            servers: Mutex::new(servers),
        }
    }

    pub fn all(&self) -> Vec<Server> {
        lock(&self.servers).clone()
    }

    pub fn get(&self, id: &str) -> Option<Server> {
        lock(&self.servers).iter().find(|s| s.id == id).cloned()
    }

    fn save(&self, list: &[Server]) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?;
        hmux_core::atomic::write(&self.path, bytes).map_err(|e| format!("{e:#}"))
    }

    pub fn add(&self, i: ServerInput) -> Result<Server, String> {
        let mut list = lock(&self.servers);
        let mut id = hmux_core::ids::unique_id('s');
        while list.iter().any(|s| s.id == id) {
            id = hmux_core::ids::unique_id('s');
        }
        let server = checked(id, i, list.iter())?;
        let mut next = list.clone();
        next.push(server.clone());
        self.save(&next)?;
        *list = next;
        Ok(server)
    }

    /// Second value: it is reached another way now.
    pub fn edit(&self, id: &str, i: ServerInput) -> Result<(Server, bool), String> {
        let mut list = lock(&self.servers);
        let at = position(&list, id)?;
        let server = checked(id.into(), i, list.iter().filter(|s| s.id != id))?;
        let moved = server.address() != list[at].address();
        let mut next = list.clone();
        next[at] = server.clone();
        self.save(&next)?;
        *list = next;
        Ok((server, moved))
    }

    pub fn remove(&self, id: &str) -> Result<Server, String> {
        let mut list = lock(&self.servers);
        let at = position(&list, id)?;
        let mut next = list.clone();
        let gone = next.remove(at);
        self.save(&next)?;
        *list = next;
        Ok(gone)
    }
}

fn position(list: &[Server], id: &str) -> Result<usize, String> {
    list.iter()
        .position(|s| s.id == id)
        .ok_or_else(|| "This server is not saved any more.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, address: &str) -> ServerInput {
        ServerInput {
            name: name.into(),
            address: address.into(),
            folder: None,
            stay_connected: StayConnected::Always,
        }
    }

    fn fx() -> (tempfile::TempDir, List) {
        let d = tempfile::tempdir().unwrap();
        let l = List::load(d.path().join("servers.json"));
        (d, l)
    }

    #[test]
    fn address_splits_into_user_and_host() {
        let (h, u) = parse_address("deploy@web-1.example.com").unwrap();
        assert_eq!(
            (h.as_str(), u.as_deref()),
            ("web-1.example.com", Some("deploy"))
        );
        assert_eq!(parse_address("build").unwrap(), ("build".into(), None));
    }

    #[test]
    fn bad_addresses_are_refused() {
        for a in [
            "-oProxyCommand=x",
            "a b",
            "a@b@c",
            "",
            "@web",
            "x@",
            "-l@web",
        ] {
            assert!(parse_address(a).is_err(), "{a:?}");
        }
        let e = parse_address("web-1:2222").unwrap_err();
        assert!(e.contains("port in your SSH config"), "{e}");
    }

    #[test]
    fn names_are_trimmed_and_unique() {
        let (_d, l) = fx();
        let a = l.add(input(" web-1 ", "web")).unwrap();
        assert_eq!(a.name, "web-1");
        assert!(l.add(input("Web-1", "other")).is_err());
        assert!(l.add(input("  ", "other")).is_err());
        assert!(l.edit(&a.id, input("web-1", "web")).is_ok());
    }

    #[test]
    fn folder_with_a_newline_is_refused() {
        let (_d, l) = fx();
        let mut i = input("a", "a");
        i.folder = Some("/srv\n/x".into());
        assert!(l.add(i).is_err());
    }

    #[test]
    fn list_survives_a_reload() {
        let (d, l) = fx();
        l.add(input("b", "u@b")).unwrap();
        l.add(input("a", "a")).unwrap();
        let again = List::load(d.path().join("servers.json"));
        assert_eq!(again.all(), l.all());
        assert_eq!(again.all()[0].name, "b");
    }

    #[test]
    fn a_broken_file_is_kept_aside() {
        for text in [
            "nonsense",
            r#"[{"id":"s1","name":"x","host":"-oProxyCommand=x","stayConnected":"always"}]"#,
        ] {
            let d = tempfile::tempdir().unwrap();
            let path = d.path().join("servers.json");
            std::fs::write(&path, text).unwrap();
            assert!(List::load(path).all().is_empty());
            let kept = std::fs::read_to_string(d.path().join("servers.json.bad")).unwrap();
            assert_eq!(kept, text);
        }
    }

    #[test]
    fn edit_tells_a_new_address_from_a_new_name() {
        let (_d, l) = fx();
        let a = l.add(input("a", "u@h")).unwrap();
        assert!(!l.edit(&a.id, input("b", "u@h")).unwrap().1);
        assert!(l.edit(&a.id, input("b", "v@h")).unwrap().1);
        assert!(l.edit(&a.id, input("b", "v@i")).unwrap().1);
    }

    #[test]
    fn remove_takes_it_out() {
        let (_d, l) = fx();
        let a = l.add(input("a", "a")).unwrap();
        assert_eq!(l.remove(&a.id).unwrap(), a);
        assert!(l.all().is_empty());
        assert!(l.remove(&a.id).is_err());
    }
}
