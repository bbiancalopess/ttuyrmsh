//! Desktop notifications (both front-ends): through `notify-send`, toasts
//! on Windows.
//!
//! Messages are grouped: while they keep coming, one notification is
//! *replaced* with "N new messages" and the newest message, instead of
//! stacking one card per message in the notification list; one such
//! card per conversation, as Teams has one per chat.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long after the last message a new one still joins the same group.
const GROUP_WINDOW: Duration = Duration::from_secs(10 * 60);

/// A message as one line of a card's body: "who: text", with whitespace
/// (and any line break) made single spaces. The shell cuts what does not fit.
fn line(who: &str, text: &str) -> String {
    let line = if who.is_empty() { text.to_string() } else { format!("{who}: {text}") };
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct Group {
    count: usize,
    last: Instant,
    /// The notification service's id of the card showing the group (0: none
    /// known yet), to replace it by.
    id: u32,
}

fn groups() -> std::sync::MutexGuard<'static, Vec<(String, Group)>> {
    GROUPS.lock().unwrap_or_else(|e| e.into_inner())
}

/// One group per conversation, as Teams has one card per chat. Few at a
/// time: they leave when their window passes.
static GROUPS: Mutex<Vec<(String, Group)>> = Mutex::new(Vec::new());
/// Most conversations kept at once (the quietest goes first).
const MAX_GROUPS: usize = 20;

/// Adds a message to its conversation's group at `now`: how many there are
/// now, and the body, which is the newest.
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
            groups.push((chat.to_string(), Group { count: 0, last: now, id: 0 }));
            groups.len() - 1
        }
    };
    let g = &mut groups[at].1;
    g.last = now;
    g.count += 1;
    (g.count, line(who, text))
}

/// A message of the conversation `chat` (its id), titled `title`, from
/// `who`; never waits for it. Several from one conversation in a row
/// collapse into one notification, updated in place; each conversation
/// has its own.
pub fn desktop_notify(chat: &str, title: &str, who: &str, text: &str) {
    let (count, body) = add(&mut groups(), chat, who, text, Instant::now());
    if count == 1 {
        let summary = if who == title || who.is_empty() { title.to_string() } else { format!("{who} — {title}") };
        show(summary, text.to_string(), Card::Group { chat: chat.to_string(), replace: false });
    } else {
        show(format!("{count} new messages — {title}"), body, Card::Group { chat: chat.to_string(), replace: true });
    }
}

/// For what must not be folded into the group (an incoming call).
pub fn desktop_alert(title: &str, text: &str) {
    show(title.to_string(), text.to_string(), Card::Alone);
}

/// Which card a notification is for.
enum Card {
    /// Its own card.
    Alone,
    /// The conversation's group card: `replace` it when one is showing,
    /// else start it.
    Group { chat: String, replace: bool },
}

#[cfg(not(windows))]
fn show(summary: String, text: String, card: Card) {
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
            let id = run(&job, replaces);
            if let (Some(id), Card::Group { chat, .. }) = (id, &job.card) {
                if let Some((_, g)) = groups().iter_mut().find(|(k, _)| k == chat) {
                    g.id = id;
                }
            }
        }
    }

    /// The card's id, when this `notify-send` can tell it (libnotify 0.8+);
    /// older ones get a plain notification, one card each.
    fn run(job: &Job, replaces: u32) -> Option<u32> {
        let mut cmd = Command::new("notify-send");
        cmd.args(["--app-name=ttuyrmsh", "--icon=mail-message-new", "--print-id"]);
        if replaces > 0 {
            cmd.arg(format!("--replace-id={replaces}"));
        }
        let out = cmd.arg(&job.summary).arg(&job.text).stdin(Stdio::null()).stderr(Stdio::null()).output();
        match out {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().parse().ok(),
            _ => {
                let _ = Command::new("notify-send")
                    .args(["--app-name=ttuyrmsh", "--icon=mail-message-new"])
                    .arg(&job.summary)
                    .arg(&job.text)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                None
            }
        }
    }
}

/// Windows shows toasts only of apps it knows (a Start menu shortcut with
/// an id): until there is an installer, they go out as PowerShell's.
#[cfg(windows)]
fn show(summary: String, text: String, _card: Card) {
    use tauri_winrt_notification::Toast;
    std::thread::spawn(move || {
        let _ = Toast::new(Toast::POWERSHELL_APP_ID).title(&summary).text1(&text).show();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_one_line() {
        assert_eq!(line("Ana", "oi\n\n  tudo   bem?"), "Ana: oi tudo bem?");
        assert_eq!(line("", "só o texto"), "só o texto");
        assert_eq!(line("Ana", "a\u{2029}b\rc"), "Ana: a b c");
    }

    #[test]
    fn each_conversation_has_its_own_group_and_shows_its_newest() {
        let (mut g, t) = (Vec::new(), Instant::now());
        assert_eq!(add(&mut g, "19:a", "Ana", "primeira", t), (1, "Ana: primeira".into()));
        assert_eq!(add(&mut g, "19:b", "Caio", "outra conversa", t), (1, "Caio: outra conversa".into()));
        assert_eq!(add(&mut g, "19:a", "Bia", "segunda", t), (2, "Bia: segunda".into()));
        assert_eq!(add(&mut g, "19:a", "", "terceira", t), (3, "terceira".into()));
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
