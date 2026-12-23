//! Desktop notifications, as the TUI's: a message from someone else (a
//! muted chat only for an @ to you; not the chat you are looking at), a
//! call someone started, a meeting about to begin. Nothing for what
//! arrived while closed. `TTUYRMSH_GUI_NO_NOTIFY` turns them off.

use std::collections::HashSet;
use std::sync::Mutex;

use chrono::Utc;
use tauri::{AppHandle, Manager};
use ttuyrmsh_core::activity::Activity;
use ttuyrmsh_core::calendar;
use ttuyrmsh_core::chatsvc::{Conversation, ConversationKind, Message};
use ttuyrmsh_core::notify::{self, desktop_alert, desktop_notify, Mode};
use ttuyrmsh_core::profiles::Names;

use crate::App;

/// What the page shows: the open chat, and whether the window has focus.
#[derive(Default)]
pub struct Viewing {
    conv: Option<String>,
    focused: bool,
}

impl Viewing {
    /// The window has focus and shows `conv` (a chat, or "mail:<thread>").
    pub fn focused_on(&self, conv: &str) -> bool {
        self.focused && self.conv.as_deref() == Some(conv)
    }
}

pub static VIEWING: Mutex<Viewing> = Mutex::new(Viewing { conv: None, focused: false });

fn on() -> bool {
    std::env::var_os("TTUYRMSH_GUI_NO_NOTIFY").is_none()
}

/// What the settings say (the page sends them at start and on change).
pub struct Prefs {
    /// "all", "mentions" (and calls in a 1:1) or "off"
    chats: String,
    meetings: bool,
    /// the message's text in the notification
    preview: bool,
    /// your status is Do not disturb (or presenting): nothing but @ you
    dnd: bool,
    /// Teams' "Mute all notifications (except calls and meetings)", or you
    /// are in a meeting and Teams hides them then: no messages, no mail
    hush: bool,
    /// an urgent message notifies even so
    urgent: bool,
    /// Teams' banner for @mentions of you, and for reactions to your messages
    mention_banner: bool,
    reaction_banner: bool,
}

impl Prefs {
    /// New mail: (keep quiet, show its text). It follows the chats'
    /// setting: off, or only @ you (mail never is), or Do not disturb.
    pub fn quiet_for_mail(&self) -> (bool, bool) {
        (self.chats == "off" || self.chats == "mentions" || self.dnd || self.hush, self.preview)
    }

    /// Whether a message stays quiet; `at_me` an @ to you (or a call in a
    /// 1:1), `urgent` sent as urgent.
    fn quiet_for(&self, at_me: bool, urgent: bool) -> bool {
        if self.hush {
            return !(self.urgent && urgent);
        }
        if at_me {
            return self.chats == "off";
        }
        self.chats == "off" || self.chats == "mentions" || self.dnd
    }

    /// A reaction to your message: only when Teams shows those in a banner.
    fn quiet_for_reaction(&self) -> bool {
        !self.reaction_banner || self.hush || self.dnd || self.chats == "off"
    }
}

pub static PREFS: Mutex<Prefs> =
    Mutex::new(Prefs { chats: String::new(), meetings: true, preview: true, dnd: false, hush: false, urgent: false, mention_banner: true, reaction_banner: false });

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn notify_prefs(
    chats: String,
    meetings: bool,
    preview: bool,
    dnd: bool,
    style: String,
    hush: Option<bool>,
    urgent: Option<bool>,
    sounds: Option<bool>,
    mentions: Option<String>,
    reactions: Option<String>,
) {
    ttuyrmsh_core::notify::set_sound(sounds.unwrap_or(true));
    if let Ok(mut p) = PREFS.lock() {
        *p = Prefs {
            chats,
            meetings,
            preview,
            dnd,
            hush: hush.unwrap_or(false),
            urgent: urgent.unwrap_or(false),
            mention_banner: mentions.as_deref().is_none_or(|m| m == "banner"),
            reaction_banner: reactions.as_deref() == Some("banner"),
        };
    }
    notify::set_mode(Mode::parse(&style).unwrap_or_default());
}

/// The page tells what it shows (on opening a chat, on focus and blur).
#[tauri::command]
pub fn viewing(conv: Option<String>, focused: bool) {
    if let Ok(mut v) = VIEWING.lock() {
        *v = Viewing { conv, focused };
    }
}

/// Someone is calling us (the push ring): a notification (unless they are
/// all off, or Do not disturb), and the page offers to answer in Teams web.
pub fn ringing(h: &AppHandle, call: &ttuyrmsh_core::trouter::IncomingCall) {
    use tauri::Emitter;
    let app = h.state::<App>();
    let name = app.names.read().ok().and_then(|n| n.get(&call.from).map(str::to_string)).filter(|n| !n.is_empty()).unwrap_or_else(|| call.name.clone());
    let kind = if call.video { "video call" } else { "call" };
    let quiet = PREFS.lock().map(|p| p.chats == "off" || p.dnd).unwrap_or(false);
    if on() && !quiet {
        desktop_alert(&format!("📞 {name} is calling you"), &format!("{kind} · answer in Teams"));
    }
    let conv = (!call.group).then(|| ttuyrmsh_core::chatsvc::one_on_one_id(&app.me, &call.from));
    let _ = h.emit("ring", serde_json::json!({ "name": name, "video": call.video, "conv": conv }));
}

/// A new message came: notify when it is news.
pub fn message(app: &App, c: &Conversation, m: &Message) {
    if !on() {
        return;
    }
    let looking = VIEWING.lock().is_ok_and(|v| v.focused && v.conv.as_deref() == Some(c.id.as_str()));
    let Ok(names) = app.names.read() else { return };
    if let Some((title, who, text)) = news(&app.me, &names, c, m, looking, crate::started_ms()) {
        let Ok(p) = PREFS.lock() else { return };
        let mention = title.starts_with("@ ");
        let at_me = mention || title.starts_with("📞");
        // an @ to you, when Teams keeps those to the Activity: as any message
        let at_me = at_me && !(mention && !p.mention_banner);
        if p.quiet_for(at_me, m.importance() == Some(ttuyrmsh_core::activity::Importance::Urgent)) {
            return;
        }
        desktop_notify(&c.id, &title, &who, if p.preview { &text } else { "…" });
    }
}

/// Whether the Activity's entries are worth reading for notifications.
pub fn wants_feed() -> bool {
    on() && PREFS.lock().is_ok_and(|p| !p.quiet_for_reaction())
}

/// Newest entry of Teams' Activity already looked at (ms).
static FEED_SEEN: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// Teams' Activity changed: a reaction to a message of yours notifies when
/// Teams shows those in a banner (mentions come with the chat's message).
pub fn feed(items: &[ttuyrmsh_core::feed::Item]) {
    use std::sync::atomic::Ordering;
    use ttuyrmsh_core::feed::Kind;
    if !on() {
        return;
    }
    let seen = FEED_SEEN.load(Ordering::Relaxed).max(crate::started_ms() as i64);
    let newest = items.iter().map(|i| i.at_ms).max().unwrap_or(seen);
    FEED_SEEN.store(newest.max(seen), Ordering::Relaxed);
    let Ok(p) = PREFS.lock() else { return };
    if p.quiet_for_reaction() {
        return;
    }
    for item in items.iter().filter(|i| i.kind == Kind::Reaction && !i.read && i.at_ms > seen) {
        let who = if item.count > 1 { format!("{} (+{})", item.name, item.count - 1) } else { item.name.clone() };
        let text = if p.preview { item.preview.clone() } else { "…".into() };
        let emoji = ttuyrmsh_core::reactions::emoji_for(&item.sub);
        desktop_notify(ttuyrmsh_core::feed::FEED_ID, &format!("{emoji} {who} reacted to your message"), "", &text);
    }
}

/// (title, who, text) when message `m` of chat `c` is news: not yours,
/// not from before `since_ms`, not in the chat you are `looking` at, and
/// in a muted chat only an @ to you (or a call in a 1:1).
fn news(me: &str, names: &Names, c: &Conversation, m: &Message, looking: bool, since_ms: u64) -> Option<(String, String, String)> {
    if m.sort_key().0 < since_ms {
        return None;
    }
    let title = c.title(me, names);
    let name_of = |mri: &str| names.get(mri).map(str::to_string).or_else(|| m.imdisplayname.clone()).unwrap_or_else(|| "Someone".into());
    if let Some(Activity::CallStarted { by }) = m.activity() {
        let quiet = c.is_muted() && c.kind() != ConversationKind::OneOnOne;
        return (by != me && !quiet).then(|| (format!("📞 {title}"), name_of(&by), "started a call".to_string()));
    }
    let sender = m.sender_mri()?;
    if sender == me || !m.is_chat() || looking {
        return None;
    }
    let at_me = m.mentions(me);
    if c.is_muted() && !at_me {
        return None;
    }
    // in a 1:1 chat the title is the person: no name to repeat
    let who = if c.kind() == ConversationKind::OneOnOne { String::new() } else { name_of(sender) };
    Some((if at_me { format!("@ {title}") } else { title }, who, m.preview()))
}

/// Meetings about to begin, at their reminder: the next day's events from
/// Outlook every 15 minutes, checked every 30 s.
pub async fn meetings(h: AppHandle) {
    if !on() {
        return;
    }
    let mut events: Vec<calendar::Event> = Vec::new();
    let mut fetched: Option<std::time::Instant> = None;
    let mut reminded: HashSet<String> = HashSet::new();
    loop {
        if fetched.is_none_or(|t| t.elapsed().as_secs() >= 15 * 60) {
            if let Some(b) = h.state::<App>().live.get().cloned() {
                let token = {
                    let mut s = b.session.lock().await;
                    match s.ensure_fresh(&b.http).await {
                        Ok(_) => s.token_for(&b.http, calendar::RESOURCE).await.ok(),
                        Err(_) => None,
                    }
                };
                if let Some(token) = token {
                    let now = Utc::now();
                    if let Ok(found) = calendar::events(&b.http, &token, now - chrono::Duration::hours(1), now + chrono::Duration::days(1)).await {
                        events = found.into_iter().map(|(e, _)| e).collect();
                        fetched = Some(std::time::Instant::now());
                    }
                }
            }
        }
        let now = Utc::now();
        for e in &events {
            let Some(min) = e.reminder else { continue };
            if !PREFS.lock().is_ok_and(|p| p.meetings && !p.dnd) || !e.counts() || e.all_day || now < e.start - chrono::Duration::minutes(min) || now >= e.start || !reminded.insert(e.id.clone()) {
                continue;
            }
            let left = (e.start - now).num_minutes().max(0) + 1;
            desktop_alert(&format!("📅 {}", e.subject), &format!("in {left} min"));
        }
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ME: &str = "8:orgid:me";

    fn chat(muted: bool) -> Conversation {
        serde_json::from_value(json!({
            "id": "19:g@thread.v2",
            "threadProperties": { "topic": "Projeto", "threadType": "chat" },
            "properties": { "alerts": if muted { "false" } else { "true" } },
        }))
        .unwrap()
    }

    fn msg(id: u64, from: &str, html: &str) -> Message {
        serde_json::from_value(json!({
            "id": id.to_string(), "messagetype": "RichText/Html", "content": html, "imdisplayname": "Ana",
            "from": format!("https://x/v1/users/ME/contacts/{from}"), "properties": {},
        }))
        .unwrap()
    }

    #[test]
    fn muted_as_in_teams_but_urgent_when_allowed() {
        let p = |chats: &str, dnd, hush, urgent| Prefs { chats: chats.into(), meetings: true, preview: true, dnd, hush, urgent, mention_banner: true, reaction_banner: true };
        assert!(!p("all", false, false, false).quiet_for(false, false));
        assert!(p("mentions", false, false, false).quiet_for(false, false));
        assert!(!p("mentions", false, false, false).quiet_for(true, false));
        assert!(p("all", true, false, false).quiet_for(false, false));
        // muted: even an @ to you, unless urgent ones may come through
        assert!(p("all", false, true, false).quiet_for(true, true));
        assert!(!p("all", false, true, true).quiet_for(false, true));
        assert!(p("all", false, true, true).quiet_for(true, false));
        assert!(p("all", false, true, false).quiet_for_mail().0);
        assert!(!p("all", false, false, false).quiet_for_reaction());
        assert!(p("all", true, false, false).quiet_for_reaction());
    }

    #[test]
    fn news_is_from_others_after_start_and_not_where_you_look() {
        let names = Names::default();
        let from_ana = msg(200, "8:orgid:ana", "<p>oi</p>");
        let got = news(ME, &names, &chat(false), &from_ana, false, 100).unwrap();
        assert_eq!((got.0.as_str(), got.1.as_str(), got.2.as_str()), ("Projeto", "Ana", "oi"));
        // catch-up, yours, the chat you look at, a muted chat
        assert!(news(ME, &names, &chat(false), &from_ana, false, 300).is_none());
        assert!(news(ME, &names, &chat(false), &msg(200, ME, "<p>eu</p>"), false, 100).is_none());
        assert!(news(ME, &names, &chat(false), &from_ana, true, 100).is_none());
        assert!(news(ME, &names, &chat(true), &from_ana, false, 100).is_none());
        // ...but an @ to you comes through a mute
        let at_me = msg(200, "8:orgid:ana", &format!(r#"<p><span itemtype="http://schema.skype.com/Mention" itemid="0">Você</span></p>"#));
        let mut at_me = at_me;
        at_me.properties = json!({ "mentions": json!([{ "mri": ME, "itemid": "0" }]).to_string() });
        assert_eq!(news(ME, &names, &chat(true), &at_me, false, 100).map(|n| n.0), Some("@ Projeto".to_string()));
    }

    #[test]
    fn a_one_to_one_chat_shows_no_sender_name_but_a_group_does() {
        let names = Names::default();
        let from_ana = msg(200, "8:orgid:ana", "<p>oi</p>");
        let one_to_one: Conversation = serde_json::from_value(json!({ "id": "19:ana-bia@unq.gbl.spaces", "threadProperties": { "threadType": "chat" } })).unwrap();
        assert_eq!(news(ME, &names, &one_to_one, &from_ana, false, 100).map(|n| n.1), Some(String::new()));
        assert_eq!(news(ME, &names, &chat(false), &from_ana, false, 100).map(|n| n.1), Some("Ana".to_string()));
    }
}

// ---- "Meeting started": the bar across the top, as Teams' ---------------------------

/// How long a meeting's call counts as on without its end coming.
const CALL_ON_MS: u64 = 4 * 3600 * 1000;
/// When the app opens: only a call started this recently shows its bar
/// (its end doesn't always come, and an old one would hang there).
const CALL_ON_AT_START_MS: u64 = 3600 * 1000;

#[derive(serde::Serialize, Clone)]
pub struct MeetingOn {
    conv: String,
    title: String,
    /// when its call started (ms)
    at: u64,
    on: bool,
}

/// A meeting chat's call started (true) or ended (false), by someone else.
fn meeting_call(me: &str, c: &Conversation, m: &Message) -> Option<bool> {
    if c.kind() != ConversationKind::Meeting {
        return None;
    }
    match m.activity()? {
        Activity::CallStarted { by } => (by != me).then_some(true),
        Activity::CallEnded { .. } => Some(false),
        _ => None,
    }
}

/// Whether a call is on from these messages: its newest start is newer
/// than its newest end, by when each was sent (a start can come late,
/// after its call ended, or come again changed).
fn call_on<'a>(me: &str, c: &Conversation, recent: impl IntoIterator<Item = &'a Message>) -> Option<u64> {
    let (mut start, mut end) = (None::<u64>, 0u64);
    for m in recent {
        let at = m.sort_key().0;
        match meeting_call(me, c, m) {
            Some(true) => start = Some(start.map_or(at, |s| s.max(at))),
            Some(false) => end = end.max(at),
            None => {}
        }
    }
    start.filter(|&s| s > end)
}

/// A new message came: tells the page when it starts or ends a meeting's call.
pub fn meeting_bar(h: &AppHandle, app: &App, c: &Conversation, m: &Message) {
    use tauri::Emitter;
    let Some(on) = meeting_call(&app.me, c, m) else { return };
    // a start that came after its call's end: not on
    if on {
        let recent = app.cache.messages_before(&c.id, None, 40).unwrap_or_default();
        if call_on(&app.me, c, recent.iter().chain([m])) != Some(m.sort_key().0) {
            return;
        }
    }
    let Ok(names) = app.names.read() else { return };
    let _ = h.emit("meeting_call", MeetingOn { conv: c.id.clone(), title: c.title(&app.me, &names), at: m.sort_key().0, on });
}

/// The meetings whose call is on now, from the cache (newest first): for
/// the bar when the app opens during one.
#[tauri::command]
pub fn meetings_on(h: AppHandle) -> Vec<MeetingOn> {
    let app = h.state::<App>();
    let now = Utc::now().timestamp_millis().max(0) as u64;
    let Ok(convs) = app.cache.conversations(crate::CHATS) else { return Vec::new() };
    let Ok(names) = app.names.read() else { return Vec::new() };
    let mut on: Vec<MeetingOn> = convs
        .iter()
        .filter(|c| c.kind() == ConversationKind::Meeting && now.saturating_sub(c.last_message_ms()) < CALL_ON_MS)
        .filter_map(|c| {
            let recent = app.cache.messages_before(&c.id, None, 40).ok()?;
            let at = call_on(&app.me, c, &recent)?;
            (now.saturating_sub(at) < CALL_ON_AT_START_MS).then(|| MeetingOn { conv: c.id.clone(), title: c.title(&app.me, &names), at, on: true })
        })
        .collect();
    on.sort_by(|a, b| b.at.cmp(&a.at));
    on
}

#[cfg(test)]
mod meeting_tests {
    use super::*;
    use serde_json::json;

    fn conv(id: &str) -> Conversation {
        serde_json::from_value(json!({ "id": id, "threadProperties": { "threadType": "meeting" } })).unwrap()
    }
    fn event(content: &str, from: &str) -> Message {
        event_at("1", content, from)
    }
    fn event_at(id: &str, content: &str, from: &str) -> Message {
        serde_json::from_value(json!({ "id": id, "messagetype": "Event/Call", "content": content, "from": format!("https://x/v1/users/ME/contacts/{from}") })).unwrap()
    }

    #[test]
    fn a_meetings_call() {
        let started = event(r#"<partlist type="started" alt=""><part identity="8:orgid:a"></part></partlist>"#, "8:orgid:a");
        let ended = event(r#"<partlist type="ended" alt=""><part identity="8:orgid:a"><duration>60</duration></part></partlist><ended/>"#, "8:orgid:a");
        let meeting = conv("19:meeting_x@thread.v2");
        assert_eq!(meeting_call("8:orgid:me", &meeting, &started), Some(true));
        assert_eq!(meeting_call("8:orgid:me", &meeting, &ended), Some(false));
        // one you started yourself: you are in it
        assert_eq!(meeting_call("8:orgid:a", &meeting, &started), None);
    }

    #[test]
    fn a_start_that_comes_after_its_end_is_not_on() {
        let start = |id| event_at(id, r#"<partlist type="started" alt=""><part identity="8:orgid:a"></part></partlist>"#, "8:orgid:a");
        let end = |id| event_at(id, r#"<partlist type="ended" alt=""><part identity="8:orgid:a"><duration>60</duration></part></partlist><ended/>"#, "8:orgid:a");
        let (me, c) = ("8:orgid:me", conv("19:meeting_x@thread.v2"));
        // two starts, then the end; the second start arrives last
        assert_eq!(call_on(me, &c, &[start("100"), end("300"), start("200")]), None);
        // a start after the end: on again, from it
        assert_eq!(call_on(me, &c, &[start("100"), end("300"), start("400")]), Some(400));
        assert_eq!(call_on(me, &c, &[start("100")]), Some(100));
    }
}
