//! Your Teams settings that Teams keeps for your account, not per device:
//! read receipts, the chat list's previews, the messages' density and the
//! notifications' general options (mute all, urgent ones, sound, preview,
//! during meetings).
//! They are your user's properties in the chat service, as Teams web
//! reads and writes them (docs/settings-sync.md): a change made in Teams
//! shows here and one made here shows in Teams.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

use crate::chatsvc::ChatClient;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct TeamsSettings {
    /// others see when you read their messages (and you theirs)
    pub read_receipts: bool,
    /// the chat list shows each chat's last message
    pub previews: bool,
    /// compact messages (Teams' "Compact"), else comfy
    pub compact: bool,
    /// "Mute all notifications (except calls and meetings)"
    pub mute_all: bool,
    /// urgent messages notify even so
    pub urgent: bool,
    /// the notifications make their sound
    pub sounds: bool,
    /// the message's text in the notification
    pub notify_preview: bool,
    /// notifications while you are in a call or meeting
    pub in_meetings: bool,
}

const PROPERTIES: &str = "/v1/users/ME/properties";
/// the new Teams' list options: one JSON text, written whole
const LIST: &str = "simpleCollabUserSettings";
/// the notifications' options, among others: one JSON text, written whole
const PERSONAL: &str = "userPersonalSettings";

/// Where each notification option is in that text, and its "on" value
/// (Teams writes "On"/"Off" and "All"/"Off"), as Teams web's settings page
/// changes them.
fn personal_field(key: &str) -> Option<(&'static str, &'static str, &'static str, &'static str)> {
    // (section, name, value when our key is on, when off)
    Some(match key {
        "mute_all" => ("toastSettings", "muteGenericNotifications", "On", "Off"),
        "urgent" => ("toastSettings", "allowUrgentNotifications", "On", "Off"),
        "sounds" => ("soundsSettings", "alertSound", "All", "Off"),
        "notify_preview" => ("toastSettings", "ShowPreviewInToasts", "On", "Off"),
        // Teams keeps the opposite: hide them during meetings
        "in_meetings" => ("toastSettings", "MuteNotificationsDuringMeetings", "Off", "On"),
        _ => return None,
    })
}

/// The chat service lets only 10 reads of these properties in 30 minutes
/// (HTTP 429 "10Per30Minutes"); writes are not counted. So the last read
/// serves the writes for a while, kept up to date with what we write.
static LAST: Mutex<Option<(Instant, Value)>> = Mutex::new(None);
const FRESH: Duration = Duration::from_secs(5 * 60);

fn json_text(v: &Value) -> Value {
    v.as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
}

fn parse(p: &Value) -> TeamsSettings {
    let list = json_text(&p[LIST]);
    let personal = json_text(&p[PERSONAL]);
    // never changed: Teams' default
    let notif = |key: &str, default: bool| {
        let (sec, name, on, off) = personal_field(key).expect("known key");
        match personal[sec][name].as_str() {
            Some(v) if v.eq_ignore_ascii_case(on) => true,
            Some(v) if v.eq_ignore_ascii_case(off) => false,
            _ => default,
        }
    };
    TeamsSettings {
        // Teams' default, when you never changed it, is on
        read_receipts: p["readReceiptsEnabled"].as_str() != Some("false") && p["readReceiptsEnabled"] != false,
        previews: list["hasUserEnabledMessagePreviews"].as_bool().unwrap_or(false),
        compact: p["messageDensity"].as_str().is_some_and(|d| d.eq_ignore_ascii_case("compact")),
        mute_all: notif("mute_all", false),
        urgent: notif("urgent", false),
        sounds: notif("sounds", true),
        notify_preview: notif("notify_preview", true),
        in_meetings: notif("in_meetings", true),
    }
}

impl ChatClient {
    pub async fn teams_settings(&self) -> Result<TeamsSettings> {
        Ok(parse(&self.properties(false).await?))
    }

    /// The properties as last read when `recent_ok` and that is recent, else read now.
    async fn properties(&self, recent_ok: bool) -> Result<Value> {
        if recent_ok {
            if let Some((at, p)) = LAST.lock().ok().and_then(|l| l.clone()) {
                if at.elapsed() < FRESH {
                    return Ok(p);
                }
            }
        }
        let p = self.get_json(PROPERTIES).await?;
        if let Ok(mut l) = LAST.lock() {
            *l = Some((Instant::now(), p.clone()));
        }
        Ok(p)
    }

    /// Changes one: `key` read_receipts, previews, compact, or one of the
    /// notifications' (mute_all, urgent, sounds, notify_preview, in_meetings).
    pub async fn set_teams_setting(&self, key: &str, on: bool) -> Result<()> {
        let (name, value) = match key {
            "read_receipts" => ("readReceiptsEnabled", Value::from(on.to_string())),
            "compact" => ("messageDensity", Value::from(if on { "COMPACT" } else { "COMFY" })),
            "previews" => {
                // the rest of that text stays as Teams has it
                let p = self.properties(true).await?;
                let mut list: Value = p[LIST].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| json!({}));
                list.as_object_mut().context("Teams' list options")?.insert("hasUserEnabledMessagePreviews".into(), Value::from(on));
                (LIST, Value::from(serde_json::to_string(&list)?))
            }
            _ if personal_field(key).is_some() => {
                let (sec, name, on_v, off_v) = personal_field(key).expect("known key");
                let p = self.properties(true).await?;
                let mut all = json_text(&p[PERSONAL]);
                // written whole: never a near-empty one over what Teams has
                let Some(o) = all.as_object_mut().filter(|o| !o.is_empty()) else {
                    bail!("Teams' notification settings could not be read");
                };
                let section = o.entry(sec).or_insert_with(|| json!({}));
                section.as_object_mut().context("Teams' notification settings")?.insert(name.into(), Value::from(if on { on_v } else { off_v }));
                (PERSONAL, Value::from(serde_json::to_string(&all)?))
            }
            _ => bail!("not a Teams setting we change: {key}"),
        };
        self.put_ok(&format!("{PROPERTIES}?name={name}"), &json!({ name: value }), key).await?;
        if let Ok(mut l) = LAST.lock() {
            if let Some((_, p)) = l.as_mut() {
                p[name] = value;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_teams_keeps_them() {
        let personal = json!({
            "toastSettings": { "muteGenericNotifications": "On", "allowUrgentNotifications": "Off", "ShowPreviewInToasts": "Off", "MuteNotificationsDuringMeetings": "On" },
            "soundsSettings": { "alertSound": "Off" },
        });
        let s = parse(&json!({ "readReceiptsEnabled": "false", "messageDensity": "COMPACT",
            "simpleCollabUserSettings": "{\"hasUserEnabledMessagePreviews\":true,\"id\":\"x\"}",
            "userPersonalSettings": personal.to_string() }));
        let want = TeamsSettings { read_receipts: false, previews: true, compact: true, mute_all: true, urgent: false, sounds: false, notify_preview: false, in_meetings: false };
        assert_eq!(s, want);
        // never changed: Teams' defaults
        let defaults = TeamsSettings { read_receipts: true, previews: false, compact: false, mute_all: false, urgent: false, sounds: true, notify_preview: true, in_meetings: true };
        assert_eq!(parse(&json!({})), defaults);
    }
}
