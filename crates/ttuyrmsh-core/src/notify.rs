//! Desktop notifications (both front-ends): on Linux through `notify-send`
//! (or, in the grouped-with-recent-messages mode, through the notification
//! service's D-Bus interface directly, falling back to `notify-send` when
//! there is no session bus, over SSH for one), toasts on Windows.
//!
//! Messages can be grouped: while they keep coming, one notification is
//! *replaced* with "N new messages" and the latest ones, instead of
//! stacking one card per message in the notification list; one such
//! card per conversation, as Teams has one per chat. How they are shown
//! is configurable ([`Mode`]): grouped with the latest messages (through
//! D-Bus on Linux), grouped with only the newest message, or one card per
//! message. The last two avoid D-Bus and its memory.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How messages are shown in the desktop's notification list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    /// One card per conversation, replaced as messages arrive, listing the
    /// latest ones (on Linux, through the notification service's D-Bus
    /// interface: it can expand the card and hears when it is dismissed).
    #[default]
    Grouped = 0,
    /// One card per conversation, replaced with only its newest message.
    Latest = 1,
    /// A separate notification for every message.
    Separate = 2,
}

impl Mode {
    /// The setting name used by the front-ends ("grouped", "latest",
    /// "separate").
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "grouped" => Some(Mode::Grouped),
            "latest" => Some(Mode::Latest),
            "separate" => Some(Mode::Separate),
            _ => None,
        }
    }
}

static MODE: AtomicU8 = AtomicU8::new(Mode::Grouped as u8);

/// The notification style in use.
pub fn mode() -> Mode {
    match MODE.load(Ordering::Relaxed) {
        1 => Mode::Latest,
        2 => Mode::Separate,
        _ => Mode::Grouped,
    }
}

/// Changes the notification style. Groups from the previous style are
/// dropped, so a card is never replaced through another service.
pub fn set_mode(new: Mode) {
    if MODE.swap(new as u8, Ordering::Relaxed) != new as u8 {
        groups().clear();
    }
}

/// Whether the cards make their sound (Teams' "Play sounds with
/// notifications"): off asks the notification service for silence.
static SOUND: AtomicBool = AtomicBool::new(true);

pub fn set_sound(on: bool) {
    SOUND.store(on, Ordering::Relaxed);
}

/// How long after the last message a new one still joins the same group.
const GROUP_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Lines of the latest messages kept in the grouped body.
const GROUP_LINES: usize = 4;
/// Longest a message may be inside the grouped body, so one long message
/// does not push the others out of sight.
const ITEM_CHARS: usize = 60;
/// Between the messages of the grouped body: a break. A plain "\n" does not
/// work in GNOME's shell, which turns it into a space (and shows "&#10;"
/// literally, and U+2028 as a white box). U+2029, the Unicode PARAGRAPH
/// SEPARATOR, goes through and is drawn as a break (the card collapsed shows
/// the first message, expanded all of them). Everywhere else "\n" is what
/// servers honour; Windows toasts take it too.
fn sep() -> &'static str {
    static SEP: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    SEP.get_or_init(|| {
        let gnome = cfg!(not(windows)) && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case("gnome")));
        if gnome { "\u{2029}" } else { "\n" }
    })
}

/// One message ("who: text") of the group on one line: whitespace (and line breaks) made
/// single spaces, cut with "…" when long.
fn item(who: &str, text: &str) -> String {
    let line = if who.is_empty() { text.to_string() } else { format!("{who}: {text}") };
    let flat = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= ITEM_CHARS {
        flat
    } else {
        format!("{}…", flat.chars().take(ITEM_CHARS - 1).collect::<String>().trim_end())
    }
}

struct Group {
    count: usize,
    lines: Vec<String>,
    last: Instant,
    /// The notification service's id of the card showing the group (0: none
    /// known yet), to replace it by.
    id: u32,
}

fn groups() -> std::sync::MutexGuard<'static, Vec<(String, Group)>> {
    GROUPS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What to do when the user clicks a notification of a conversation (or its
/// "Open" button): e.g. bring the window forward. Linux only; set it once,
/// early.
pub fn set_on_activate(f: impl Fn() + Send + Sync + 'static) {
    let _ = ON_ACTIVATE.set(Box::new(f));
}

static ON_ACTIVATE: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

/// One group per conversation, as Teams has one card per chat. Few at a
/// time: they leave when their window passes.
static GROUPS: Mutex<Vec<(String, Group)>> = Mutex::new(Vec::new());
/// Most conversations kept at once (the quietest goes first).
const MAX_GROUPS: usize = 20;

/// Adds a message to its conversation's group at `now`: how many there are
/// now and the body listing the latest.
fn add(groups: &mut Vec<(String, Group)>, chat: &str, who: &str, text: &str, now: Instant) -> (usize, String) {
    groups.retain(|(_, g)| now.saturating_duration_since(g.last) <= GROUP_WINDOW);
    let at = match groups.iter().position(|(k, _)| k == chat) {
        Some(i) => i,
        None => {
            if groups.len() >= MAX_GROUPS {
                if let Some(old) = (0..groups.len()).min_by_key(|&i| groups[i].1.last) {
                    groups.remove(old);
                }
            }
            groups.push((chat.to_string(), Group { count: 0, lines: Vec::new(), last: now, id: 0 }));
            groups.len() - 1
        }
    };
    let g = &mut groups[at].1;
    g.last = now;
    g.count += 1;
    g.lines.push(item(who, text));
    if g.lines.len() > GROUP_LINES {
        g.lines.remove(0);
    }
    let more = g.count.saturating_sub(GROUP_LINES);
    // the newest first: a collapsed card shows only the start of the body
    let mut lines: Vec<&str> = g.lines.iter().rev().map(String::as_str).collect();
    if more > 0 {
        let rest = format!("… +{more}");
        lines.push(&rest);
        return (g.count, lines.join(sep()));
    }
    (g.count, lines.join(sep()))
}

/// A message of the conversation `chat` (its id), titled `title`, from
/// `who`; never waits for it. Several from one conversation in a row
/// collapse into one notification, updated in place; each conversation
/// has its own. With [`Mode::Separate`], every message gets its own card.
pub fn desktop_notify(chat: &str, title: &str, who: &str, text: &str) {
    let mode = mode();
    let summary = if who == title || who.is_empty() { title.to_string() } else { format!("{who} — {title}") };
    if mode == Mode::Separate {
        show(summary, text.to_string(), Card::Alone, false);
        return;
    }
    let (count, grouped) = add(&mut groups(), chat, who, text, Instant::now());
    if count == 1 {
        show(summary, text.to_string(), Card::Group { chat: chat.to_string(), replace: false }, mode == Mode::Grouped);
    } else {
        let body = if mode == Mode::Grouped { grouped } else { item(who, text) };
        show(format!("{count} new messages — {title}"), body, Card::Group { chat: chat.to_string(), replace: true }, mode == Mode::Grouped);
    }
}

/// For what must not be folded into the group (an incoming call).
pub fn desktop_alert(title: &str, text: &str) {
    show(title.to_string(), text.to_string(), Card::Alone, mode() == Mode::Grouped);
}

/// Which card a notification is for.
enum Card {
    /// Its own card.
    Alone,
    /// The conversation's group card: `replace` it when one is showing,
    /// else start it.
    Group { chat: String, replace: bool },
}

#[cfg(target_os = "linux")]
fn show(summary: String, text: String, card: Card, rich: bool) {
    if rich {
        dbus::send(summary, text, card);
    } else {
        send::send(summary, text, card);
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn show(summary: String, text: String, card: Card, _rich: bool) {
    send::send(summary, text, card);
}

/// `notify-send` run one at a time on a worker thread, started at the first
/// notification (the caller never waits, and an app that never notifies pays
/// nothing). A group's card is replaced by the id `notify-send --print-id`
/// gave for it: the shell's own replace-by-id, which GNOME honours (the
/// `x-canonical-private-synchronous` hint, which it does not).
#[cfg(not(windows))]
mod send {
    use super::{groups, Card};
    use std::process::{Command, Stdio};
    use std::sync::{mpsc, OnceLock};

    struct Job {
        summary: String,
        text: String,
        card: Card,
    }

    static TX: OnceLock<mpsc::Sender<Job>> = OnceLock::new();

    pub fn send(summary: String, text: String, card: Card) {
        let tx = TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || worker(rx));
            tx
        });
        let _ = tx.send(Job { summary, text, card });
    }

    fn worker(rx: mpsc::Receiver<Job>) {
        for job in rx {
            let replaces = match &job.card {
                Card::Group { chat, replace: true } => groups().iter().find(|(k, _)| k == chat).map_or(0, |(_, g)| g.id),
                _ => 0,
            };
            let id = run(&job.summary, &job.text, replaces);
            if let (Some(id), Card::Group { chat, .. }) = (id, &job.card) {
                if let Some((_, g)) = groups().iter_mut().find(|(k, _)| k == chat) {
                    g.id = id;
                }
            }
        }
    }

    /// The card's id, when this `notify-send` can tell it (libnotify 0.8+);
    /// older ones get a plain notification, one card each.
    pub fn run(summary: &str, text: &str, replaces: u32) -> Option<u32> {
        let mut cmd = Command::new("notify-send");
        cmd.args(["--app-name=ttuyrmsh", "--icon=mail-message-new", "--print-id"]);
        if !super::SOUND.load(super::Ordering::Relaxed) {
            cmd.arg("--hint=boolean:suppress-sound:true");
        }
        if replaces > 0 {
            cmd.arg(format!("--replace-id={replaces}"));
        }
        let out = cmd.arg(summary).arg(text).stdin(Stdio::null()).stderr(Stdio::null()).output();
        match out {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().parse().ok(),
            _ => {
                let _ = Command::new("notify-send")
                    .args(["--app-name=ttuyrmsh", "--icon=mail-message-new"])
                    .arg(summary)
                    .arg(text)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                None
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod dbus {
    use super::{groups, Card, ON_ACTIVATE};
    use std::collections::HashMap;
    use std::sync::{mpsc, OnceLock};
    use zbus::blocking::{Connection, MessageIterator};
    use zbus::zvariant::Value;
    use zbus::MatchRule;

    const SERVICE: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";

    struct Job {
        summary: String,
        text: String,
        card: Card,
    }

    static TX: OnceLock<mpsc::Sender<Job>> = OnceLock::new();

    /// Hands the notification to a worker thread, started on first use: the
    /// caller (a UI loop) never waits for the bus, and an app that never
    /// notifies pays nothing.
    pub fn send(summary: String, text: String, card: Card) {
        let tx = TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || worker(rx));
            tx
        });
        let _ = tx.send(Job { summary, text, card });
    }

    fn worker(rx: mpsc::Receiver<Job>) {
        // no session bus (SSH, a container): notify-send, as before
        let conn = Connection::session().ok();
        if let Some(c) = &conn {
            let c = c.clone();
            std::thread::spawn(move || listen(c));
        }
        for job in rx {
            let replaces = match &job.card {
                Card::Group { chat, replace: true } => groups().iter().find(|(k, _)| k == chat).map_or(0, |(_, g)| g.id),
                _ => 0,
            };
            let id = conn
                .as_ref()
                .and_then(|c| notify(c, &job, replaces).ok())
                .or_else(|| super::send::run(&job.summary, &job.text, replaces));
            if let (Some(id), Card::Group { chat, .. }) = (id, &job.card) {
                if let Some((_, g)) = groups().iter_mut().find(|(k, _)| k == chat) {
                    g.id = id;
                }
            }
        }
    }

    fn notify(c: &Connection, job: &Job, replaces: u32) -> zbus::Result<u32> {
        let mut hints: HashMap<&str, Value> = HashMap::from([("category", Value::from("im.received"))]);
        if !super::SOUND.load(super::Ordering::Relaxed) {
            hints.insert("suppress-sound", Value::from(true));
        }
        // "default" is the click on the card; "open" is a button, which also
        // makes GNOME show the expand arrow on a group whose messages are
        // short (it shows one only when the text is cut or there is a button)
        let mut actions = vec!["default", "Open"];
        if matches!(job.card, Card::Group { replace: true, .. }) {
            actions.extend(["open", "Open"]);
        }
        let reply = c.call_method(
            Some(SERVICE),
            PATH,
            Some(SERVICE),
            "Notify",
            &("ttuyrmsh", replaces, "mail-message-new", &job.summary, &job.text, actions, hints, -1i32),
        )?;
        Ok(reply.body().deserialize::<u32>()?)
    }

    /// The service's signals about the cards: dismissed by the user (reason
    /// 2) or closed by a call (3) ends that conversation's group; a click
    /// (or the "Open" button) runs the hook. A banner that merely timed out
    /// (1) stays in the list, and the group goes on replacing it.
    fn listen(c: Connection) {
        let Ok(rule) = MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(SERVICE).and_then(|b| b.path(PATH)).map(|b| b.build()) else {
            return;
        };
        let Ok(signals) = MessageIterator::for_match_rule(rule, &c, None) else { return };
        for msg in signals.flatten() {
            let header = msg.header();
            match header.member().map(|m| m.as_str()) {
                Some("NotificationClosed") => {
                    if let Ok((id, reason)) = msg.body().deserialize::<(u32, u32)>() {
                        if id != 0 && (reason == 2 || reason == 3) {
                            groups().retain(|(_, g)| g.id != id);
                        }
                    }
                }
                Some("ActionInvoked") => {
                    if let Ok((id, action)) = msg.body().deserialize::<(u32, String)>() {
                        if matches!(action.as_str(), "default" | "open") && id != 0 && groups().iter().any(|(_, g)| g.id == id) {
                            if let Some(f) = ON_ACTIVATE.get() {
                                f();
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// Windows shows toasts only of apps it knows (a Start menu shortcut with
/// an id): until there is an installer, they go out as PowerShell's.
#[cfg(windows)]
fn show(summary: String, text: String, _card: Card, _rich: bool) {
    use tauri_winrt_notification::Toast;
    std::thread::spawn(move || {
        let _ = Toast::new(Toast::POWERSHELL_APP_ID).title(&summary).text1(&text).show();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_names_parse() {
        assert_eq!(Mode::parse("grouped"), Some(Mode::Grouped));
        assert_eq!(Mode::parse("latest"), Some(Mode::Latest));
        assert_eq!(Mode::parse("separate"), Some(Mode::Separate));
        assert_eq!(Mode::parse("dbus"), None);
    }

    #[test]
    fn a_message_is_one_line_and_short() {
        assert_eq!(item("Ana", "oi\n\n  tudo   bem?"), "Ana: oi tudo bem?");
        assert_eq!(item("", "só o texto"), "só o texto");
        // a break inside a message must not be mistaken for the separator between messages
        assert_eq!(item("Ana", "a\u{2029}b\rc"), "Ana: a b c");
        let long = item("Bia", &"palavra ".repeat(30));
        assert!(long.chars().count() <= ITEM_CHARS && long.ends_with('…') && !long.contains('\n'));
    }

    #[test]
    fn each_conversation_has_its_own_group() {
        let (mut g, t) = (Vec::new(), Instant::now());
        assert_eq!(add(&mut g, "19:a", "Ana", "primeira", t), (1, "Ana: primeira".into()));
        assert_eq!(add(&mut g, "19:b", "Caio", "outra conversa", t), (1, "Caio: outra conversa".into()));
        assert_eq!(add(&mut g, "19:a", "Bia", "segunda", t), (2, format!("Bia: segunda{}Ana: primeira", sep())));
    }

    #[test]
    fn a_group_keeps_the_latest_and_counts_the_rest() {
        let (mut g, t) = (Vec::new(), Instant::now());
        let mut last = (0, String::new());
        for i in 1..=6 {
            last = add(&mut g, "19:a", "Ana", &format!("m{i}"), t);
        }
        assert_eq!(last, (6, ["Ana: m6", "Ana: m5", "Ana: m4", "Ana: m3", "… +2"].join(sep())));
    }

    #[test]
    fn a_quiet_conversation_starts_over() {
        let (mut g, t) = (Vec::new(), Instant::now());
        add(&mut g, "19:a", "Ana", "velha", t);
        let (n, body) = add(&mut g, "19:a", "Ana", "nova", t + GROUP_WINDOW + Duration::from_secs(1));
        assert_eq!((n, body.as_str()), (1, "Ana: nova"));
    }

    #[test]
    fn the_quietest_goes_when_there_are_too_many() {
        let (mut g, t) = (Vec::new(), Instant::now());
        for i in 0..=MAX_GROUPS {
            add(&mut g, &format!("19:{i}"), "Ana", "x", t + Duration::from_secs(i as u64));
        }
        assert_eq!(g.len(), MAX_GROUPS);
        assert!(g.iter().all(|(k, _)| k != "19:0"));
    }
}
