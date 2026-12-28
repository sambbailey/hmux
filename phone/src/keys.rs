//! This phone's own SSH key, and the daemons' tokens: both in the Keychain.

use russh::keys::ssh_key::{private::Ed25519Keypair, LineEnding, PrivateKey};

use hmux_remotes::remotes::SecretStore;

pub fn generate() -> PrivateKey {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).expect("random numbers");
    let mut key = PrivateKey::from(Ed25519Keypair::from_seed(&seed));
    key.set_comment("hmux-iphone");
    key
}

const KEY: &str = "ssh-key";

/// Where the key is kept. Unlike a [`SecretStore`] it tells "none yet" from
/// "cannot be read now": a new key would lock the phone out everywhere.
pub trait KeyStore {
    fn read(&self) -> Result<Option<String>, String>;
    fn write(&self, pem: &str) -> Result<(), String>;
}

pub fn load_or_create(store: &dyn KeyStore) -> Result<PrivateKey, String> {
    if let Some(pem) = store.read()? {
        return PrivateKey::from_openssh(pem).map_err(|e| e.to_string());
    }
    let key = generate();
    let pem = key.to_openssh(LineEnding::LF).map_err(|e| e.to_string())?;
    store.write(&pem)?;
    Ok(key)
}

pub struct PhoneKeychain;

fn entry(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new("hmux-phone", id).map_err(|e| e.to_string())
}

impl KeyStore for PhoneKeychain {
    fn read(&self) -> Result<Option<String>, String> {
        match entry(KEY)?.get_password() {
            Ok(pem) => Ok(Some(pem)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(format!("this phone's key cannot be read: {e}")),
        }
    }
    fn write(&self, pem: &str) -> Result<(), String> {
        entry(KEY)?.set_password(pem).map_err(|e| e.to_string())
    }
}

impl SecretStore for PhoneKeychain {
    fn get(&self, id: &str) -> Option<String> {
        entry(id).ok()?.get_password().ok()
    }
    fn set(&self, id: &str, secret: &str) -> Result<(), String> {
        entry(id)?.set_password(secret).map_err(|e| e.to_string())
    }
    fn delete(&self, id: &str) {
        if let Ok(e) = entry(id) {
            let _ = e.delete_credential();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Mem {
        pem: RefCell<Option<String>>,
        locked: bool,
    }
    impl KeyStore for Mem {
        fn read(&self) -> Result<Option<String>, String> {
            if self.locked {
                return Err("locked".into());
            }
            Ok(self.pem.borrow().clone())
        }
        fn write(&self, pem: &str) -> Result<(), String> {
            *self.pem.borrow_mut() = Some(pem.into());
            Ok(())
        }
    }

    #[test]
    fn the_phone_keeps_one_key() {
        let m = Mem::default();
        let a = load_or_create(&m).unwrap();
        let b = load_or_create(&m).unwrap();
        assert_eq!(a.public_key(), b.public_key());
        let line = a.public_key().to_openssh().unwrap();
        assert!(line.starts_with("ssh-ed25519 "));
        assert_ne!(generate().public_key(), a.public_key());
    }

    #[test]
    fn a_key_that_cannot_be_read_is_not_replaced() {
        let m = Mem {
            locked: true,
            ..Mem::default()
        };
        assert!(load_or_create(&m).is_err());
        assert!(m.pem.borrow().is_none());
    }
}
