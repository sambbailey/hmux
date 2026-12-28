//! The owner's iPhone: which phones to alert, and whether they are at the Mac.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{open_questions, NoArgs};
use crate::host::Host;
use crate::phone_alerts::store::NewPhone;
use crate::phone_alerts::PhoneAlertsDto;

/// After any change to what [`phone_alerts`] returns.
pub const CHANGED: &str = "phone_alerts_changed";

/// `registered: false`: the owner removed this phone.
#[derive(Debug, Serialize)]
pub struct Registered {
    pub registered: bool,
}

#[derive(Debug, Deserialize)]
pub struct PhoneAlertsSyncArgs {
    pub on: bool,
    pub removed: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneTestArgs {
    pub phone_id: String,
}

fn say<H: Host>(host: &H, changed: bool) {
    if changed {
        host.emit(CHANGED, Value::Null);
    }
}

/// The phone's own call, at each connect.
pub fn phone_register<H: Host>(host: &H, p: NewPhone) -> Result<Registered, String> {
    let open: BTreeSet<String> = open_questions(host, NoArgs {})?
        .into_iter()
        .map(|q| q.lasting)
        .collect();
    let (registered, changed) = host.state().phone_alerts.register(p, &open)?;
    say(host, changed);
    Ok(Registered { registered })
}

pub fn phone_alerts<H: Host>(host: &H, _: NoArgs) -> Result<PhoneAlertsDto, String> {
    Ok(host.state().phone_alerts.view())
}

/// The Mac's switch and the phones removed there.
pub fn phone_alerts_sync<H: Host>(host: &H, a: PhoneAlertsSyncArgs) -> Result<(), String> {
    say(host, host.state().phone_alerts.sync(a.on, a.removed));
    Ok(())
}

/// How it went shows in [`phone_alerts`].
pub fn phone_test<H: Host>(host: &H, a: PhoneTestArgs) -> Result<(), String> {
    host.state().phone_alerts.ask_test(&a.phone_id)
}

/// The owner's Mac is unlocked. Said again every few seconds.
pub fn owner_here<H: Host>(host: &H, _: NoArgs) -> Result<(), String> {
    host.state().phone_alerts.owner_here();
    Ok(())
}

/// They locked it.
pub fn owner_left<H: Host>(host: &H, _: NoArgs) -> Result<(), String> {
    host.state().phone_alerts.owner_left();
    Ok(())
}
