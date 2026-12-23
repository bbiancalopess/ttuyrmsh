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
    /// a chat's new messages notify (Teams' "Chat message notifications":
    /// "Show in banner" or "Off")
    pub chat: bool,
    /// @mentions of you, and likes and reactions to your messages: "banner"
    /// (a notification and the Activity), "feed" (only the Activity), "off"
    pub mentions: String,
    pub reactions: String,
    /// a chat with unread messages opens at the first of them (Teams'
    /// "Unread chats and channels land on": unread), else at the newest
    pub last_read: bool,
}

/// The kinds that are a choice of three, and the two names each is kept
/// under (in chats, then in channels: Teams' settings page sets both).
fn kind_fields(key: &str) -> Option<[&'static str; 2]> {
    Some(match key {
        "mentions" => ["MentionInChat_Person_v2", "Mention_Person"],
        "reactions" => ["LikeInChat_v2", "Like"],
        _ => return None,
    })
}

/// One kind's choice from its flags, as Teams web reads it: in the Activity
/// when `activityGenerationSettings` has it, also a banner when
/// `toastSettings` has it.
fn kind_of(personal: &Value, name: &str) -> &'static str {
    match (personal["activityGenerationSettings"][name].as_bool(), personal["toastSettings"][name].as_bool()) {
        (Some(false), _) => "off",
        (_, Some(false)) => "feed",
        _ => "banner",
    }
}

/// What Teams web writes for a choice: (toast, email, activity). Its
/// banner choice also turns on the e-mail about missed activity.
fn flags_for(choice: &str) -> Option<(bool, bool, bool)> {
    Some(match choice {
        "banner" => (true, true, true),
        "feed" => (false, false, true),
        "off" => (false, false, false),
        _ => return None,
    })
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

fn put(o: &mut serde_json::Map<String, Value>, section: &str, name: &str, v: Value) {
    if let Some(sec) = o.entry(section).or_insert_with(|| json!({})).as_object_mut() {
        sec.insert(name.into(), v);
    }
}

/// A kind's three flags, as Teams web sets them.
fn set_flags(o: &mut serde_json::Map<String, Value>, name: &str, (toast, email, activity): (bool, bool, bool)) {
    put(o, "toastSettings", name, toast.into());
    put(o, "emailSettings", name, email.into());
    put(o, "activityGenerationSettings", name, activity.into());
}

/// The chat service lets only 10 reads of these properties in 30 minutes
/// (HTTP 429 "10Per30Minutes"); writes are not counted. So the last read
/// serves the writes for a while, kept up to date with what we write.
static LAST: Mutex<Option<(Instant, Value)>> = Mutex::new(None);
const FRESH: Duration = Duration::from_secs(5 * 60);

fn most(two: [&str; 2]) -> String {
    let rank = |c: &str| ["off", "feed", "banner"].iter().position(|x| *x == c).unwrap_or(2);
    two.into_iter().max_by_key(|c| rank(c)).unwrap_or("banner").to_string()
}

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
        chat: personal["toastSettings"]["Chat"].as_bool().unwrap_or(true),
        // the two names together: the more of the two
        mentions: most(kind_fields("mentions").expect("known").map(|n| kind_of(&personal, n))),
        reactions: most(kind_fields("reactions").expect("known").map(|n| kind_of(&personal, n))),
        // Teams' default, unless the organization lands on the newest
        last_read: personal["messagingSettings"]["navigateToLastReadMessage"].as_bool().unwrap_or(true),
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
            "chat" => {
                // Teams' "Show in banner" and "Off" (it has no Activity for chats)
                return self
                    .change_personal(key, |o| {
                        set_flags(o, "Chat", (on, false, on));
                    })
                    .await;
            }
            "last_read" => {
                // Teams web's own mutation writes {"messagingSettings": {"navigateToLastReadMessage": on}}
                return self.change_personal(key, |o| put(o, "messagingSettings", "navigateToLastReadMessage", on.into())).await;
            }
            _ if personal_field(key).is_some() => {
                let (sec, name, on_v, off_v) = personal_field(key).expect("known key");
                return self
                    .change_personal(key, |o| {
                        put(o, sec, name, Value::from(if on { on_v } else { off_v }));
                    })
                    .await;
            }
            _ => bail!("not a Teams setting we change: {key}"),
        };
        self.put_property(name, value, key).await
    }

    /// One kind's notifications: `key` mentions or reactions, `choice`
    /// banner, feed or off.
    pub async fn set_teams_choice(&self, key: &str, choice: &str) -> Result<()> {
        let (Some(names), Some(flags)) = (kind_fields(key), flags_for(choice)) else {
            bail!("not a Teams choice we change: {key} {choice}");
        };
        self.change_personal(key, |o| {
            for n in names {
                set_flags(o, n, flags);
            }
        })
        .await
    }

    /// The notifications' JSON text, changed by `edit` and written whole.
    async fn change_personal(&self, what: &str, edit: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Result<()> {
        let p = self.properties(true).await?;
        let mut all = json_text(&p[PERSONAL]);
        // written whole: never a near-empty one over what Teams has
        let Some(o) = all.as_object_mut().filter(|o| !o.is_empty()) else {
            bail!("Teams' notification settings could not be read");
        };
        edit(o);
        self.put_property(PERSONAL, Value::from(serde_json::to_string(&all)?), what).await
    }

    async fn put_property(&self, name: &str, value: Value, what: &str) -> Result<()> {
        self.put_ok(&format!("{PROPERTIES}?name={name}"), &json!({ name: value }), what).await?;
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
        let want = TeamsSettings { read_receipts: false, previews: true, compact: true, mute_all: true, urgent: false, sounds: false, notify_preview: false, in_meetings: false, chat: true, mentions: "banner".into(), reactions: "banner".into(), last_read: true };
        assert_eq!(s, want);
        // never changed: Teams' defaults
        let defaults = TeamsSettings { read_receipts: true, previews: false, compact: false, mute_all: false, urgent: false, sounds: true, notify_preview: true, in_meetings: true, chat: true, mentions: "banner".into(), reactions: "banner".into(), last_read: true };
        assert_eq!(parse(&json!({})), defaults);
    }

    #[test]
    fn kinds_as_teams_web_reads_and_writes_them() {
        let mut o = json!({ "toastSettings": { "Chat": true } }).as_object().unwrap().clone();
        for n in kind_fields("reactions").unwrap() {
            set_flags(&mut o, n, flags_for("feed").unwrap());
        }
        set_flags(&mut o, "MentionInChat_Person_v2", flags_for("off").unwrap());
        set_flags(&mut o, "Mention_Person", flags_for("off").unwrap());
        set_flags(&mut o, "Chat", (false, false, false));
        let s = parse(&json!({ "userPersonalSettings": Value::Object(o.clone()).to_string() }));
        assert_eq!((s.chat, s.mentions.as_str(), s.reactions.as_str()), (false, "off", "feed"));
        assert_eq!(o["emailSettings"]["Like"], false);
        // one of the two names on: the more of them
        set_flags(&mut o, "Mention_Person", flags_for("banner").unwrap());
        let s = parse(&json!({ "userPersonalSettings": Value::Object(o).to_string() }));
        assert_eq!(s.mentions, "banner");
    }
}
