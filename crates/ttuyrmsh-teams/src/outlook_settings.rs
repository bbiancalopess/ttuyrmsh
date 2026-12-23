//! Your Outlook settings, read as Outlook web reads them (`service.svc`):
//! automatic replies, how mail is read, categories, rules, junk lists and
//! the calendar's options. What Outlook has is shown as it is, so a change
//! made there shows here; how mail is read, the calendar's options and the
//! categories are also changed from here, in Outlook (docs/settings-sync.md).
//! Each part is read on its own: one that fails leaves the others.

use anyhow::{bail, Context, Result};
use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::owa;

/// Automatic replies ("out of office").
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct AutoReply {
    /// off, on, or scheduled (on only between `start_ms` and `end_ms`)
    pub state: &'static str,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    /// who outside your organization gets one: none, contacts or all
    pub outside: &'static str,
    /// the answer inside the organization, and outside it (HTML)
    pub inside_html: String,
    pub outside_html: String,
}

/// How mail is read, as Outlook web's options say.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct MailOptions {
    /// shown (after `mark_read_secs`), selection (when you move on) or never
    pub mark_read: &'static str,
    pub mark_read_secs: u32,
    /// read receipts asked of you: always, never or ask
    pub read_receipts: &'static str,
    pub newest_on_top: bool,
    /// after a message is moved or deleted: next, previous or list
    pub after_move: &'static str,
    pub focused_inbox: bool,
    /// seconds a sent message waits, to take it back
    pub undo_send_secs: u32,
    pub empty_deleted_on_exit: bool,
}

/// One of your categories: its name and Outlook's colour (preset 0–24,
/// none when -1).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub color: i64,
}

/// One rule of your inbox, as Outlook describes it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Rule {
    pub name: String,
    pub enabled: bool,
    /// Outlook's own words for it ("If the message: … Do the following: …")
    pub description: String,
}

/// The junk filter: on, and how many addresses each list holds.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Junk {
    pub enabled: bool,
    pub trusted_only: bool,
    pub contacts_trusted: bool,
    pub safe_senders: usize,
    pub blocked_senders: usize,
}

/// The calendar's options.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct CalendarOptions {
    pub meeting_minutes: u32,
    pub reminder_minutes: u32,
    pub reminders: bool,
    pub online_meeting_always: bool,
    /// 0 Sunday … 6 Saturday
    pub week_start: u32,
    /// minutes from midnight
    pub work_start: u32,
    pub work_end: u32,
    /// one bit a day, Sunday first
    pub work_days: u32,
    pub show_week_numbers: bool,
    pub events_from_email: bool,
}

/// All of it; a part Outlook did not give is None (its error in `errors`).
#[derive(Clone, Debug, Default, Serialize)]
pub struct OutlookSettings {
    pub auto_reply: Option<AutoReply>,
    pub mail: Option<MailOptions>,
    pub categories: Option<Vec<Category>>,
    pub rules: Option<Vec<Rule>>,
    pub junk: Option<Junk>,
    pub calendar: Option<CalendarOptions>,
    pub errors: Vec<String>,
}

/// Reads them all at once. `token`: Outlook's.
pub async fn read(http: &Client, token: &str) -> OutlookSettings {
    let (user, oof, rules, junk, cal) = tokio::join!(
        owa::ask(http, token, "GetOwaUserConfiguration", json!({})),
        owa::ask(http, token, "GetMailboxAutoReplyConfiguration", json!({ "__type": "GetMailboxAutoReplyConfigurationRequest:#Exchange" })),
        owa::ask(http, token, "GetInboxRule", json!({ "__type": "GetInboxRuleRequest:#Exchange", "UseServerRulesLoader": true })),
        owa::ask(http, token, "GetMailboxJunkEmailConfiguration", json!({ "__type": "GetMailboxJunkEmailConfigurationRequest:#Exchange" })),
        owa::ask(http, token, "GetMailboxCalendarConfiguration", json!({ "__type": "GetMailboxCalendarConfigurationRequest:#Exchange" })),
    );
    let mut out = OutlookSettings::default();
    let mut keep = |r: Result<Value>| r.map_err(|e| out.errors.push(format!("{e:#}"))).ok();
    let (user, oof, rules, junk, cal) = (keep(user), keep(oof), keep(rules), keep(junk), keep(cal));
    if let Some(u) = user {
        out.mail = Some(mail_options(&u["UserOptions"]));
        out.categories = Some(categories(&u["MasterCategoryList"]));
    }
    out.auto_reply = oof.map(|v| auto_reply(&v["Options"]));
    out.rules = rules.map(|v| inbox_rules(&v));
    out.junk = junk.map(|v| junk_lists(&v["Options"]));
    out.calendar = cal.map(|v| calendar_options(&v["Options"]));
    out
}

/// Changes some settings in Outlook, in one call: `part` is "mail" (the
/// fields of [`MailOptions`]) or "calendar" ([`CalendarOptions`]); `changes`
/// their new values, by the same names. Outlook takes all or none: a field
/// your organization keeps (it says "insufficient permissions") fails them all.
pub async fn set(http: &Client, token: &str, part: &str, changes: &Map<String, Value>) -> Result<()> {
    let (action, options) = match part {
        "mail" => ("SetMailboxMessageConfiguration", mail_fields(changes)?),
        "calendar" => ("SetMailboxCalendarConfiguration", calendar_fields(changes)?),
        _ => bail!("no such part of Outlook's settings: {part}"),
    };
    owa::ask(http, token, action, json!({ "Options": options })).await.map(drop)
}

fn flag(k: &str, v: &Value) -> Result<Value> {
    v.as_bool().map(Value::from).with_context(|| format!("{k}: on or off"))
}

fn count(k: &str, v: &Value, max: u64) -> Result<Value> {
    v.as_u64().filter(|n| *n <= max).map(Value::from).with_context(|| format!("{k}: 0 to {max}"))
}

fn one_of(k: &str, v: &Value, names: &[&str]) -> Result<Value> {
    v.as_str().and_then(|s| names.iter().position(|n| *n == s)).map(Value::from).with_context(|| format!("{k}: one of {}", names.join(", ")))
}

/// [`MailOptions`]' names to Outlook's (SetMailboxMessageConfiguration);
/// Outlook's choices are numbers, in the order the names are listed.
fn mail_fields(changes: &Map<String, Value>) -> Result<Value> {
    let mut o = Map::new();
    for (k, v) in changes {
        let (name, value) = match k.as_str() {
            "mark_read" => ("PreviewMarkAsReadBehavior", one_of(k, v, &["shown", "selection", "never"])?),
            "mark_read_secs" => ("PreviewMarkAsReadDelaytime", count(k, v, 3600)?),
            "read_receipts" => ("ReadReceiptResponse", one_of(k, v, &["ask", "always", "never"])?),
            // chronological, newest on top (4) or at the bottom (8)
            "newest_on_top" => ("ConversationSortOrder", Value::from(if flag(k, v)? == true { 5 } else { 9 })),
            "after_move" => ("AfterMoveOrDeleteBehavior", one_of(k, v, &["previous", "next", "list"])?),
            "focused_inbox" => ("IsFocusedInboxEnabled", flag(k, v)?),
            "undo_send_secs" => ("MailSendUndoInterval", count(k, v, 10)?),
            "empty_deleted_on_exit" => ("EmptyDeletedItemsOnLogoff", flag(k, v)?),
            _ => bail!("not a mail setting Outlook changes: {k}"),
        };
        o.insert(name.into(), value);
    }
    Ok(Value::Object(o))
}

/// [`CalendarOptions`]' names to Outlook's (SetMailboxCalendarConfiguration).
fn calendar_fields(changes: &Map<String, Value>) -> Result<Value> {
    let mut o = Map::new();
    for (k, v) in changes {
        let (name, value) = match k.as_str() {
            "meeting_minutes" => ("DefaultMeetingDuration", count(k, v, 1440)?),
            "reminder_minutes" => ("DefaultReminderTime", count(k, v, 20160)?),
            "reminders" => ("RemindersEnabled", flag(k, v)?),
            "online_meeting_always" => ("AddOnlineMeetingToAllEvents", flag(k, v)?),
            "week_start" => ("WeekStartDay", count(k, v, 6)?),
            "work_start" => ("WorkingHoursStartTime", count(k, v, 1439)?),
            "work_end" => ("WorkingHoursEndTime", count(k, v, 1440)?),
            "work_days" => ("WorkDays", count(k, v, 127)?),
            "show_week_numbers" => ("ShowWeekNumbers", flag(k, v)?),
            "events_from_email" => ("EventsFromEmailEnabled", flag(k, v)?),
            _ => bail!("not a calendar setting Outlook changes: {k}"),
        };
        o.insert(name.into(), value);
    }
    Ok(Value::Object(o))
}

/// Categories go through Outlook's REST API: `service.svc` has no door
/// for them that answers. A category's name stays as it was made (Outlook
/// takes a new one and keeps the old).
const CATEGORIES: &str = "https://outlook.office.com/api/v2.0/me/MasterCategories";

fn preset(color: i64) -> String {
    if (0..25).contains(&color) {
        format!("Preset{color}")
    } else {
        "None".into()
    }
}

async fn rest(req: reqwest::RequestBuilder, what: &str) -> Result<Value> {
    let resp = req.send().await.with_context(|| what.to_string())?;
    let status = resp.status();
    let text = resp.text().await.with_context(|| what.to_string())?;
    if !status.is_success() {
        let said: Value = serde_json::from_str(&text).unwrap_or_default();
        match said["error"]["message"].as_str() {
            Some(m) => bail!("{what}: {m}"),
            None => bail!("{what}: {status} {}", text.chars().take(300).collect::<String>()),
        }
    }
    Ok(serde_json::from_str(&text).unwrap_or_default())
}

/// A new category; its id.
pub async fn add_category(http: &Client, token: &str, name: &str, color: i64) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        bail!("a category needs a name");
    }
    let v = rest(http.post(CATEGORIES).bearer_auth(token).json(&json!({ "DisplayName": name, "Color": preset(color) })), "new category").await?;
    v["Id"].as_str().map(str::to_string).context("new category: no id")
}

pub async fn color_category(http: &Client, token: &str, id: &str, color: i64) -> Result<()> {
    rest(http.patch(format!("{CATEGORIES}('{id}')")).bearer_auth(token).json(&json!({ "Color": preset(color) })), "category colour").await.map(drop)
}

/// Out of your list; mail that has it keeps it.
pub async fn delete_category(http: &Client, token: &str, id: &str) -> Result<()> {
    rest(http.delete(format!("{CATEGORIES}('{id}')")).bearer_auth(token), "delete category").await.map(drop)
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn num(v: &Value) -> u32 {
    v.as_u64().unwrap_or(0) as u32
}

fn ms(v: &Value) -> Option<i64> {
    v.as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|t| t.timestamp_millis())
}

fn auto_reply(o: &Value) -> AutoReply {
    AutoReply {
        state: match o["AutoReplyState"].as_i64() {
            Some(1) => "on",
            Some(2) => "scheduled",
            _ => "off",
        },
        start_ms: ms(&o["StartTime"]),
        end_ms: ms(&o["EndTime"]),
        outside: match o["ExternalAudience"].as_i64() {
            Some(1) => "contacts",
            Some(2) => "all",
            _ => "none",
        },
        inside_html: text(&o["InternalMessage"]),
        outside_html: text(&o["ExternalMessage"]),
    }
}

fn mail_options(u: &Value) -> MailOptions {
    MailOptions {
        mark_read: match u["PreviewMarkAsRead"].as_str() {
            Some("OnSelectionChange") => "selection",
            Some("Never") => "never",
            _ => "shown",
        },
        mark_read_secs: num(&u["MarkAsReadDelaytime"]),
        read_receipts: match u["ReadReceipt"].as_str() {
            Some("AlwaysSend") => "always",
            Some("NeverSend") => "never",
            _ => "ask",
        },
        newest_on_top: u["ConversationSortOrder"].as_str().is_none_or(|s| s.contains("NewestOnTop")),
        after_move: match u["NextSelection"].as_str() {
            Some("Previous") => "previous",
            Some("ReturnToView") => "list",
            _ => "next",
        },
        focused_inbox: u["IsFocusedInboxEnabled"].as_bool().unwrap_or(false),
        undo_send_secs: num(&u["MailSendUndoInterval"]),
        empty_deleted_on_exit: u["EmptyDeletedItemsOnLogoff"].as_bool().unwrap_or(false),
    }
}

fn categories(m: &Value) -> Vec<Category> {
    m["MasterList"].as_array().into_iter().flatten().map(|c| Category { id: text(&c["Id"]).trim_matches(['{', '}']).to_string(), name: text(&c["Name"]), color: c["Color"].as_i64().unwrap_or(-1) }).filter(|c| !c.name.is_empty()).collect()
}

fn inbox_rules(v: &Value) -> Vec<Rule> {
    let all = &v["InboxRuleCollection"];
    let list = all["InboxRules"].as_array().or(all.as_array());
    let mut rules: Vec<(i64, Rule)> = list
        .into_iter()
        .flatten()
        .map(|r| (r["Priority"].as_i64().unwrap_or(i64::MAX), Rule { name: text(&r["Name"]), enabled: r["Enabled"].as_bool().unwrap_or(false), description: text(&r["Description"]).trim().to_string() }))
        .collect();
    rules.sort_by_key(|(p, _)| *p);
    rules.into_iter().map(|(_, r)| r).collect()
}

fn junk_lists(o: &Value) -> Junk {
    let n = |k: &str| o[k].as_array().map_or(0, |a| a.iter().filter(|s| s.as_str().is_some_and(|s| !s.trim().is_empty())).count());
    Junk {
        enabled: o["Enabled"].as_bool().unwrap_or(false),
        trusted_only: o["TrustedListsOnly"].as_bool().unwrap_or(false),
        contacts_trusted: o["ContactsTrusted"].as_bool().unwrap_or(false),
        safe_senders: n("TrustedSendersAndDomains"),
        blocked_senders: n("BlockedSendersAndDomains"),
    }
}

fn calendar_options(o: &Value) -> CalendarOptions {
    CalendarOptions {
        meeting_minutes: num(&o["DefaultMeetingDuration"]),
        reminder_minutes: num(&o["DefaultReminderTime"]),
        reminders: o["RemindersEnabled"].as_bool().unwrap_or(true),
        online_meeting_always: o["AddOnlineMeetingToAllEvents"].as_bool().unwrap_or(false),
        week_start: num(&o["WeekStartDay"]),
        work_start: num(&o["WorkingHoursStartTime"]),
        work_end: num(&o["WorkingHoursEndTime"]),
        work_days: num(&o["WorkDays"]),
        show_week_numbers: o["ShowWeekNumbers"].as_bool().unwrap_or(false),
        events_from_email: o["EventsFromEmailEnabled"].as_bool().unwrap_or(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_reply_scheduled_for_contacts() {
        let a = auto_reply(&json!({ "AutoReplyState": 2, "StartTime": "2027-01-04T11:00:00Z", "EndTime": "2027-01-08T21:00:00Z", "ExternalAudience": 1, "InternalMessage": "<p>Fora</p>", "ExternalMessage": "" }));
        assert_eq!(a.state, "scheduled");
        assert_eq!(a.outside, "contacts");
        assert_eq!(a.start_ms, Some(1_799_060_400_000));
        assert_eq!(a.inside_html, "<p>Fora</p>");
        assert_eq!(auto_reply(&json!({ "AutoReplyState": 0, "ExternalAudience": 2 })).state, "off");
    }

    #[test]
    fn mail_options_as_outlook_names_them() {
        let m = mail_options(&json!({ "PreviewMarkAsRead": "Delayed", "MarkAsReadDelaytime": 5, "ReadReceipt": "DoNotAutomaticallySend", "ConversationSortOrder": "ChronologicalOldestOnTop", "NextSelection": "ReturnToView", "IsFocusedInboxEnabled": true, "MailSendUndoInterval": 10 }));
        assert_eq!((m.mark_read, m.mark_read_secs, m.read_receipts, m.newest_on_top, m.after_move, m.focused_inbox, m.undo_send_secs), ("shown", 5, "ask", false, "list", true, 10));
        let n = mail_options(&json!({ "PreviewMarkAsRead": "OnSelectionChange", "ReadReceipt": "NeverSend" }));
        assert_eq!((n.mark_read, n.read_receipts, n.newest_on_top, n.after_move), ("selection", "never", true, "next"));
    }

    #[test]
    fn rules_in_outlooks_order() {
        let v = json!({ "InboxRuleCollection": { "InboxRules": [
            { "Name": "Avisos", "Enabled": false, "Priority": 2, "Description": "Se a mensagem: de ana@example.com\r\n" },
            { "Name": "Projeto", "Enabled": true, "Priority": 1, "Description": "" }
        ] } });
        let r = inbox_rules(&v);
        assert_eq!(r.iter().map(|r| (r.name.as_str(), r.enabled)).collect::<Vec<_>>(), [("Projeto", true), ("Avisos", false)]);
        assert_eq!(r[1].description, "Se a mensagem: de ana@example.com");
    }

    #[test]
    fn categories_and_junk_counts() {
        let c = categories(&json!({ "MasterList": [{ "Name": "Lume", "Color": 7, "Id": "{a1}" }, { "Name": "", "Color": 1 }, { "Name": "Sem cor", "Color": -1, "Id": "b2" }] }));
        assert_eq!(c, [Category { id: "a1".into(), name: "Lume".into(), color: 7 }, Category { id: "b2".into(), name: "Sem cor".into(), color: -1 }]);
        let j = junk_lists(&json!({ "Enabled": true, "TrustedSendersAndDomains": ["example.com", "bia@example.com", ""], "BlockedSendersAndDomains": [] }));
        assert_eq!((j.enabled, j.safe_senders, j.blocked_senders), (true, 2, 0));
    }

    #[test]
    fn changes_in_outlooks_names() {
        let m = |v: Value| v.as_object().unwrap().clone();
        let mail = mail_fields(&m(json!({ "mark_read": "selection", "read_receipts": "never", "newest_on_top": false, "after_move": "list", "undo_send_secs": 10 }))).unwrap();
        assert_eq!(mail, json!({ "PreviewMarkAsReadBehavior": 1, "ReadReceiptResponse": 2, "ConversationSortOrder": 9, "AfterMoveOrDeleteBehavior": 2, "MailSendUndoInterval": 10 }));
        assert!(mail_fields(&m(json!({ "undo_send_secs": 30 }))).is_err());
        assert!(mail_fields(&m(json!({ "mark_read": "sometimes" }))).is_err());
        assert!(mail_fields(&m(json!({ "signature": "x" }))).is_err());
        let cal = calendar_fields(&m(json!({ "work_start": 540, "work_days": 62, "show_week_numbers": true }))).unwrap();
        assert_eq!(cal, json!({ "WorkingHoursStartTime": 540, "WorkDays": 62, "ShowWeekNumbers": true }));
        assert!(calendar_fields(&m(json!({ "week_start": 7 }))).is_err());
        assert_eq!((preset(7), preset(-1)), ("Preset7".to_string(), "None".to_string()));
    }

    #[test]
    fn calendar_hours_and_days() {
        let c = calendar_options(&json!({ "DefaultMeetingDuration": 30, "DefaultReminderTime": 15, "WorkingHoursStartTime": 480, "WorkingHoursEndTime": 1080, "WorkDays": 62, "WeekStartDay": 1 }));
        assert_eq!((c.meeting_minutes, c.reminder_minutes, c.work_start, c.work_end, c.work_days, c.week_start, c.reminders), (30, 15, 480, 1080, 62, 1, true));
    }
}
