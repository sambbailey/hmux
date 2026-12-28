use std::collections::VecDeque;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use hmux_runtime::phone_alerts::{Message, Push, PushError, Target};
use ring::rand::SystemRandom;
use ring::signature::{
    EcdsaKeyPair, KeyPair, UnparsedPublicKey, ECDSA_P256_SHA256_FIXED,
    ECDSA_P256_SHA256_FIXED_SIGNING,
};
use serde_json::{json, Value};

use super::*;

/// A key as Apple gives it out, and its public half.
fn p8() -> (String, Vec<u8>) {
    let rng = SystemRandom::new();
    let der = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let pair =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, der.as_ref(), &rng).unwrap();
    let body = STANDARD.encode(der.as_ref());
    let lines: Vec<&str> = body
        .as_bytes()
        .chunks(64)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect();
    let pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        lines.join("\n")
    );
    (pem, pair.public_key().as_ref().to_vec())
}

#[derive(Default)]
struct Wire {
    seen: Mutex<Vec<Request>>,
    answers: Mutex<VecDeque<Option<(u16, String)>>>,
}

impl Http for Arc<Wire> {
    fn post(&self, r: &Request) -> Option<(u16, String)> {
        self.seen.lock().unwrap().push(r.clone());
        let next = self.answers.lock().unwrap().pop_front();
        next.unwrap_or(Some((200, String::new())))
    }
}

struct Set {
    dir: tempfile::TempDir,
    wire: Arc<Wire>,
    apns: Apns<Arc<Wire>>,
    public: Vec<u8>,
}

fn set() -> Set {
    let dir = tempfile::tempdir().unwrap();
    let (pem, public) = p8();
    let file = dir.path().join("AuthKey_ABC123DEFG.p8");
    std::fs::write(&file, pem).unwrap();
    store_key(dir.path(), &args(&file, false)).unwrap();
    let wire = Arc::new(Wire::default());
    Set {
        apns: Apns::with(dir.path().into(), wire.clone()),
        dir,
        wire,
        public,
    }
}

fn args(file: &std::path::Path, testflight: bool) -> KeyArgs {
    KeyArgs {
        file: file.into(),
        team: "DEF123GHIJ".into(),
        key_id: None,
        testflight,
    }
}

fn to(sandbox: bool) -> Target {
    Target {
        token: "0aff".into(),
        sandbox,
    }
}

fn reason(code: u16, r: &str) -> Option<(u16, String)> {
    Some((code, json!({ "reason": r }).to_string()))
}

#[test]
fn the_payload_is_exactly() {
    let p = |m| serde_json::from_str::<Value>(&payload(m)).unwrap();
    assert_eq!(
        p(Message::Waiting(1)),
        json!({"aps": {"alert": {"body": "An agent needs you"}, "badge": 1, "sound": "default"}})
    );
    assert_eq!(
        p(Message::Waiting(3)),
        json!({"aps": {"alert": {"body": "An agent needs you · 3 waiting"}, "badge": 3, "sound": "default"}})
    );
    assert_eq!(
        p(Message::Test),
        json!({"aps": {"alert": {"body": "Test alert from hmux"}, "sound": "default"}})
    );
}

#[test]
fn a_request_goes_to_the_server_that_knows_the_phone() {
    let s = set();
    s.apns.send(&to(true), Message::Waiting(1)).unwrap();
    s.apns.send(&to(true), Message::Test).unwrap();
    let seen = s.wire.seen.lock().unwrap();
    assert_eq!(
        seen[0].url,
        "https://api.sandbox.push.apple.com/3/device/0aff"
    );
    assert_ne!(seen[0].collapse_id, seen[1].collapse_id);
    assert!(seen[0].collapse_id.len() <= 64);
}

#[test]
fn the_signing_token_verifies_and_is_reused_for_50_minutes() {
    let s = set();
    s.apns.send_at(&to(true), Message::Test, 1_000_000).unwrap();
    s.apns.send_at(&to(true), Message::Test, 1_002_999).unwrap();
    s.apns.send_at(&to(true), Message::Test, 1_003_000).unwrap();
    let seen = s.wire.seen.lock().unwrap();
    assert_eq!(seen[0].bearer, seen[1].bearer);
    assert_ne!(seen[0].bearer, seen[2].bearer);

    let parts: Vec<&str> = seen[0].bearer.split('.').collect();
    let part = |i: usize| -> Value {
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[i]).unwrap()).unwrap()
    };
    assert_eq!(part(0), json!({"alg": "ES256", "kid": "ABC123DEFG"}));
    assert_eq!(part(1), json!({"iss": "DEF123GHIJ", "iat": 1_000_000}));
    let sig = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &s.public)
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
        .unwrap();
}

#[test]
fn reasons_map_to_errors() {
    let refused = |t: &str| Err(PushError::Refused(t.into()));
    let retry = Err(PushError::Retry("Could not reach Apple.".into()));
    let revoked =
        refused("Apple refused the last alert: the push key was revoked or does not match.");
    let other =
        refused("Apple refused the last alert: this iPhone's hmux was signed by another account.");
    let kind = refused("Apple refused the last alert: the push key is for the other kind of hmux (development or TestFlight).");
    for (answer, want) in [
        (reason(410, "Unregistered"), Err(PushError::Gone)),
        (reason(403, "InvalidProviderToken"), revoked),
        (reason(403, "BadEnvironmentKeyIdInToken"), kind),
        (reason(400, "BadDeviceToken"), other.clone()),
        (reason(400, "DeviceTokenNotForTopic"), other),
        (reason(429, "TooManyRequests"), retry.clone()),
        (reason(500, "InternalServerError"), retry.clone()),
        (reason(503, "Shutdown"), retry.clone()),
        (None, retry),
        (
            reason(400, "BadTopic"),
            refused("Apple refused the last alert: BadTopic."),
        ),
        (
            Some((400, "<html>".into())),
            refused("Apple refused the last alert: error 400."),
        ),
    ] {
        let s = set();
        s.wire.answers.lock().unwrap().push_back(answer.clone());
        let got = s.apns.send(&to(true), Message::Test);
        assert_eq!(got, want, "{answer:?}");
        assert!(!format!("{got:?}").contains("0aff"));
        assert_eq!(s.wire.seen.lock().unwrap().len(), 1);
    }
}

#[test]
fn an_expired_token_is_signed_anew_once() {
    let s = set();
    let old = reason(403, "ExpiredProviderToken");
    s.wire.answers.lock().unwrap().push_back(old.clone());
    assert_eq!(s.apns.send(&to(true), Message::Test), Ok(()));
    assert_eq!(s.wire.seen.lock().unwrap().len(), 2);
    s.wire.answers.lock().unwrap().extend([old.clone(), old]);
    assert!(matches!(
        s.apns.send(&to(true), Message::Test),
        Err(PushError::Refused(_))
    ));
    assert_eq!(s.wire.seen.lock().unwrap().len(), 4);
}

/// Apple's keys are for development or for TestFlight, not for both.
#[test]
fn each_kind_of_app_has_its_own_key() {
    let s = set();
    let none = Err(PushError::Refused("No push key on this machine.".into()));
    assert_eq!(s.apns.send(&to(false), Message::Test), none);
    let file = s.dir.path().join("AuthKey_XYZ9876543.p8");
    std::fs::write(&file, p8().0).unwrap();
    store_key(s.dir.path(), &args(&file, true)).unwrap();
    s.apns.send(&to(false), Message::Test).unwrap();
    s.apns.send(&to(true), Message::Test).unwrap();
    let seen = s.wire.seen.lock().unwrap();
    assert_eq!(seen[0].url, "https://api.push.apple.com/3/device/0aff");
    assert_ne!(seen[0].bearer, seen[1].bearer);
}

/// The server runs on while the owner stores another key.
#[test]
fn a_new_key_is_used_at_once() {
    let s = set();
    s.apns.send_at(&to(true), Message::Test, 1000).unwrap();
    let file = s.dir.path().join("AuthKey_XYZ9876543.p8");
    std::fs::write(&file, p8().0).unwrap();
    store_key(s.dir.path(), &args(&file, false)).unwrap();
    s.apns.send_at(&to(true), Message::Test, 1001).unwrap();
    let seen = s.wire.seen.lock().unwrap();
    assert_ne!(seen[0].bearer, seen[1].bearer);
}

#[test]
fn push_key_stores_a_private_file() {
    let s = set();
    let f = s.dir.path().join("push-key.json");
    let mode = std::fs::metadata(&f).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn push_key_refuses_what_is_not_a_key() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("AuthKey_ABC123DEFG.p8");
    let stored = || d.path().join("push-key.json").exists();
    std::fs::write(&file, "hello").unwrap();
    assert!(store_key(d.path(), &args(&file, false)).is_err());
    let (pem, _) = p8();
    std::fs::write(&file, &pem).unwrap();
    let mut a = args(&file, false);
    a.team = "team".into();
    assert!(store_key(d.path(), &a).is_err());
    let renamed = d.path().join("key.p8");
    std::fs::write(&renamed, &pem).unwrap();
    let e = store_key(d.path(), &args(&renamed, false)).unwrap_err();
    assert!(e.to_string().contains("--key-id"), "{e}");
    assert!(!stored());
}

#[test]
fn push_key_reads_its_arguments() {
    let a = |s: &str| parse_key_args(&s.split(' ').map(String::from).collect::<Vec<_>>());
    let (k, d) = a("k.p8 --team T --key-id K --testflight --data-dir /x").unwrap();
    assert_eq!(k.file, std::path::Path::new("k.p8"));
    assert_eq!((k.team.as_str(), k.key_id.as_deref()), ("T", Some("K")));
    assert!(k.testflight);
    assert_eq!(d.as_deref(), Some(std::path::Path::new("/x")));
    for bad in [
        "k.p8",
        "--team T",
        "a.p8 b.p8 --team T",
        "k.p8 --team T --what",
    ] {
        assert!(a(bad).is_err(), "{bad}");
    }
}

/// Over the network, with a key Apple does not know: it refuses in its own
/// words. `cargo test -p hmux-daemon --lib apple_answers -- --ignored`
#[test]
#[ignore = "talks to Apple"]
fn apple_answers() {
    let s = set();
    let apns = Apns::new(s.dir.path().into());
    let got = apns.send(&to(true), Message::Test);
    let Err(PushError::Refused(why)) = got else {
        panic!("{got:?}");
    };
    assert!(why.contains("push key was revoked"), "{why}");
}
