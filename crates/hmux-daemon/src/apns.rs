//! Sends alerts to the owner's iPhone through Apple's push service (APNs),
//! signed with the owner's own key.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use hmux_runtime::app_state::now_ms;
use hmux_runtime::eventlog;
use hmux_runtime::phone_alerts::store::write_private;
use hmux_runtime::phone_alerts::{Message, Push, PushError, Target};
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The iPhone app's id.
const TOPIC: &str = "com.hmux.phone";
/// Apple wants a signature between 20 and 60 minutes old at most.
const REUSE_S: u64 = 50 * 60;
/// How long Apple keeps an alert for a phone that is off.
const KEEP_S: u64 = 24 * 60 * 60;
const TIMEOUT: Duration = Duration::from_secs(15);

/// `hmux-daemon push-key …`
#[derive(Debug, Clone)]
pub struct KeyArgs {
    pub file: PathBuf,
    pub team: String,
    /// Read from the file's name when not given.
    pub key_id: Option<String>,
    /// For the app from TestFlight; else for one installed from a Mac.
    pub testflight: bool,
}

pub fn parse_key_args(args: &[String]) -> Result<(KeyArgs, Option<PathBuf>)> {
    let (mut file, mut team, mut key_id, mut testflight, mut dir) = (None, None, None, false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .with_context(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--team" => team = Some(value()?),
            "--key-id" => key_id = Some(value()?),
            "--data-dir" => dir = Some(value()?.into()),
            "--testflight" => testflight = true,
            f if !f.starts_with('-') && file.is_none() => file = Some(f.into()),
            other => bail!("unknown argument {other:?}"),
        }
    }
    let k = KeyArgs {
        file: file.context("which key file?")?,
        team: team.context("--team is missing")?,
        key_id,
        testflight,
    };
    Ok((k, dir))
}

/// The key as hmux keeps it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Key {
    key_id: String,
    team: String,
    /// Base64 of the private key.
    key: String,
}

fn key_file(data_dir: &Path, sandbox: bool) -> PathBuf {
    data_dir.join(if sandbox {
        "push-key.json"
    } else {
        "push-key-testflight.json"
    })
}

fn is_apple_id(s: &str) -> bool {
    s.len() == 10 && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Keep the owner's key in `data_dir`, readable by this account only.
pub fn store_key(data_dir: &Path, a: &KeyArgs) -> Result<()> {
    let pem = std::fs::read_to_string(&a.file)
        .with_context(|| format!("cannot read {}", a.file.display()))?;
    let name = a.file.file_stem().unwrap_or_default().to_string_lossy();
    let key_id = match &a.key_id {
        Some(id) => id.clone(),
        None => name
            .strip_prefix("AuthKey_")
            .context("the file is not named AuthKey_<key id>.p8: give the id with --key-id")?
            .into(),
    };
    ensure!(
        is_apple_id(&key_id),
        "the key id is not 10 letters and digits"
    );
    ensure!(
        is_apple_id(&a.team),
        "the team id is not 10 letters and digits"
    );
    let key = Key {
        key_id,
        team: a.team.clone(),
        key: pem.lines().filter(|l| !l.starts_with("-----")).collect(),
    };
    sign(&key, 0).context("not a push key from Apple")?;
    write_private(
        &key_file(data_dir, !a.testflight),
        &serde_json::to_vec(&key)?,
    )?;
    Ok(())
}

/// The signed statement that comes with every request.
fn sign(k: &Key, now_s: u64) -> Result<String> {
    let rng = SystemRandom::new();
    let der = STANDARD.decode(k.key.trim())?;
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &rng)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let part = |v: Value| URL_SAFE_NO_PAD.encode(v.to_string());
    let text = format!(
        "{}.{}",
        part(json!({"alg": "ES256", "kid": k.key_id})),
        part(json!({"iss": k.team, "iat": now_s}))
    );
    let sig = pair
        .sign(&rng, text.as_bytes())
        .map_err(|_| anyhow::anyhow!("signing failed"))?;
    Ok(format!("{text}.{}", URL_SAFE_NO_PAD.encode(sig)))
}

/// No question, ticket, workspace, agent or machine: Apple can read this.
fn payload(m: Message) -> String {
    let aps = match m {
        Message::Test => json!({"alert": {"body": "Test alert from hmux"}, "sound": "default"}),
        Message::Waiting(n) => {
            let body = match n {
                0 | 1 => "An agent needs you".to_string(),
                n => format!("An agent needs you · {n} waiting"),
            };
            json!({"alert": {"body": body}, "badge": n, "sound": "default"})
        }
    };
    json!({ "aps": aps }).to_string()
}

/// Holds the phone's address and a signature: not to be logged.
#[derive(Clone)]
pub struct Request {
    url: String,
    bearer: String,
    collapse_id: String,
    expires_s: u64,
    body: String,
}

/// `None`: Apple was not reached. Else the status and the body.
pub trait Http: Send + Sync {
    fn post(&self, r: &Request) -> Option<(u16, String)>;
}

pub struct Net;

impl Http for Net {
    /// A connection of its own each time: alerts are rare, and Apple ties a
    /// connection to the key first used on it.
    fn post(&self, r: &Request) -> Option<(u16, String)> {
        let send = || -> reqwest::Result<(u16, String)> {
            let answer = reqwest::blocking::Client::builder()
                .timeout(TIMEOUT)
                .http2_prior_knowledge()
                .build()?
                .post(&r.url)
                .header("authorization", format!("bearer {}", r.bearer))
                .header("apns-topic", TOPIC)
                .header("apns-push-type", "alert")
                .header("apns-priority", "10")
                .header("apns-expiration", r.expires_s.to_string())
                .header("apns-collapse-id", &r.collapse_id)
                .body(r.body.clone())
                .send()?;
            Ok((answer.status().as_u16(), answer.text()?))
        };
        send()
            // The address in it is the phone's.
            .map_err(|e| eventlog::log(format!("phone alert: {}", e.without_url())))
            .ok()
    }
}

struct Signed {
    key: Key,
    at_s: u64,
    bearer: String,
}

pub struct Apns<H = Net> {
    data_dir: PathBuf,
    http: H,
    /// An alert replaces this server's last one, not another server's.
    collapse_id: String,
    /// By `Target::sandbox`.
    signed: Mutex<HashMap<bool, Signed>>,
}

impl Apns {
    pub fn new(data_dir: PathBuf) -> Apns {
        // Fails when there is one already, which is as good.
        let _ = rustls::crypto::ring::default_provider().install_default();
        Apns::with(data_dir, Net)
    }
}

impl<H: Http> Apns<H> {
    fn with(data_dir: PathBuf, http: H) -> Apns<H> {
        let mut id = [0u8; 8];
        let _ = getrandom::fill(&mut id);
        Apns {
            data_dir,
            http,
            collapse_id: format!("hmux-{:016x}", u64::from_ne_bytes(id)),
            signed: Mutex::default(),
        }
    }

    /// Signed with the key as it is now: the owner may have stored another.
    fn bearer(&self, sandbox: bool, now_s: u64, anew: bool) -> Result<String, PushError> {
        let refused = |t: &str| PushError::Refused(t.into());
        let text = match std::fs::read(key_file(&self.data_dir, sandbox)) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(refused("No push key on this machine."));
            }
            Err(_) => return Err(refused("The push key on this machine cannot be read.")),
        };
        let key: Key = serde_json::from_slice(&text)
            .map_err(|_| refused("The push key on this machine cannot be read."))?;
        let mut signed = self.signed.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(s) = signed.get(&sandbox).filter(|s| s.key == key && !anew) {
            if now_s.checked_sub(s.at_s).is_some_and(|age| age < REUSE_S) {
                return Ok(s.bearer.clone());
            }
        }
        let bearer = sign(&key, now_s)
            .map_err(|_| refused("The push key on this machine cannot be read."))?;
        let s = Signed {
            key,
            at_s: now_s,
            bearer: bearer.clone(),
        };
        signed.insert(sandbox, s);
        Ok(bearer)
    }

    fn send_at(&self, to: &Target, m: Message, now_s: u64) -> Result<(), PushError> {
        let host = if to.sandbox {
            "api.sandbox.push.apple.com"
        } else {
            "api.push.apple.com"
        };
        let mut r = Request {
            url: format!("https://{host}/3/device/{}", to.token),
            bearer: self.bearer(to.sandbox, now_s, false)?,
            collapse_id: match m {
                Message::Test => "hmux-test".into(),
                Message::Waiting(_) => self.collapse_id.clone(),
            },
            expires_s: now_s + KEEP_S,
            body: payload(m),
        };
        let mut answer = self.http.post(&r);
        if answer
            .as_ref()
            .is_some_and(|a| reason(a) == "ExpiredProviderToken")
        {
            r.bearer = self.bearer(to.sandbox, now_s, true)?;
            answer = self.http.post(&r);
        }
        let result = verdict(answer);
        if let Err(e) = &result {
            eventlog::log(format!("phone alert not sent: {e:?}"));
        }
        result
    }
}

impl<H: Http> Push for Apns<H> {
    fn send(&self, to: &Target, msg: Message) -> Result<(), PushError> {
        self.send_at(to, msg, now_ms() / 1000)
    }
}

fn reason((code, body): &(u16, String)) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["reason"].as_str().map(String::from))
        .unwrap_or_else(|| format!("error {code}"))
}

fn verdict(answer: Option<(u16, String)>) -> Result<(), PushError> {
    let retry = || Err(PushError::Retry("Could not reach Apple.".into()));
    let Some(a) = answer else { return retry() };
    let why = match (a.0, reason(&a).as_str()) {
        (200, _) => return Ok(()),
        (410, _) => return Err(PushError::Gone),
        (429 | 500..=599, _) => return retry(),
        (403, "InvalidProviderToken") => "the push key was revoked or does not match".into(),
        (403, "BadEnvironmentKeyIdInToken") => {
            "the push key is for the other kind of hmux (development or TestFlight)".into()
        }
        (400, "BadDeviceToken" | "DeviceTokenNotForTopic") => {
            "this iPhone's hmux was signed by another account".into()
        }
        (_, other) => other.to_string(),
    };
    Err(PushError::Refused(format!(
        "Apple refused the last alert: {why}."
    )))
}

#[cfg(test)]
#[path = "apns_tests.rs"]
mod tests;
