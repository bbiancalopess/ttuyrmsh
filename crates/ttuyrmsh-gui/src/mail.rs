//! E-mail as chats: folders as sections, threads as conversations, each
//! message a line with only what it added. Graph reads it; Outlook web's
//! channel says when the inbox changed ("mail" to the page) and new mail
//! gives a desktop notification as a chat message does.

use std::collections::HashSet;
use std::sync::OnceLock;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use ttuyrmsh_core::mail::{self, MailPush};
use ttuyrmsh_core::notify::desktop_notify;

use crate::live::err;
use crate::panels::graph_token;
use crate::App;

/// Your address (the thread's own lines go on the right).
static ME: OnceLock<String> = OnceLock::new();

async fn token(h: &AppHandle) -> Result<(std::sync::Arc<crate::live::Backend>, String), String> {
    let (b, t) = graph_token(h).await?;
    if ME.get().is_none() {
        if let Some(me) = mail::address(&t) {
            let _ = ME.set(me);
        }
    }
    Ok((b, t))
}

fn me() -> &'static str {
    ME.get().map_or("", String::as_str)
}

#[derive(Serialize)]
pub struct FolderRow {
    id: String,
    name: String,
    well_known: Option<String>,
    unread: u32,
    total: u32,
    depth: u32,
}

#[tauri::command]
pub async fn mail_folders(h: AppHandle) -> Result<Vec<FolderRow>, String> {
    let (b, t) = token(&h).await?;
    Ok(mail::folders(&b.http, &t)
        .await
        .map_err(err)?
        .into_iter()
        .map(|f| FolderRow { id: f.id, name: f.name, well_known: f.well_known, unread: f.unread, total: f.total, depth: f.depth })
        .collect())
}

#[derive(Serialize)]
pub struct ThreadRow {
    conversation: String,
    subject: String,
    /// who wrote, newest first, without you; you alone: the last sender
    people: Vec<String>,
    /// their addresses, in the same order (for their photos)
    emails: Vec<String>,
    ms: i64,
    count: usize,
    unread: usize,
    notice: bool,
    preview: String,
    attachments: bool,
    flagged: bool,
    important: bool,
    focused: bool,
    /// the last message is yours
    mine: bool,
    categories: Vec<String>,
}

#[tauri::command]
pub async fn mail_threads(h: AppHandle, folder: String, top: Option<usize>, skip: Option<usize>) -> Result<Vec<ThreadRow>, String> {
    let (b, t) = token(&h).await?;
    let found = mail::messages(&b.http, &t, &folder, top.unwrap_or(80).min(200), skip.unwrap_or(0)).await.map_err(err)?;
    Ok(mail::threads(&found, me())
        .into_iter()
        .map(|th| {
            let mine = th.last.from.email.eq_ignore_ascii_case(me());
            // only you wrote (Sent Items): who it went to
            let who = if th.people.is_empty() { &th.last.to } else { &th.people };
            let people: Vec<String> = who.iter().map(|p| p.name.clone()).collect();
            let emails: Vec<String> = who.iter().map(|p| p.email.clone()).collect();
            ThreadRow {
                conversation: th.conversation,
                subject: th.subject,
                people,
                emails,
                ms: th.last.received.timestamp_millis(),
                count: th.count,
                unread: th.unread,
                notice: th.notice,
                preview: th.last.preview.chars().take(200).collect(),
                attachments: th.last.attachments,
                flagged: th.last.flagged,
                important: th.last.important,
                focused: th.last.focused,
                mine,
                categories: th.last.categories.clone(),
            }
        })
        .collect())
}

#[derive(Serialize)]
pub struct MailRow {
    id: String,
    mine: bool,
    sender: String,
    email: String,
    ms: i64,
    /// what it added, sanitized, without remote pictures
    html: String,
    to: Vec<String>,
    cc: Vec<String>,
    subject: String,
    attachments: bool,
    read: bool,
}

/// A thread, oldest first; what was unread is marked read (as opening it
/// in Outlook does).
/// Something done to a thread in a folder: "read", "unread", "flag",
/// "unflag", "delete", "archive" or "move" (`to`: a folder's id).
#[tauri::command]
pub async fn mail_act(h: AppHandle, folder: String, conversation: String, act: String, to: Option<String>) -> Result<(), String> {
    let what = match act.as_str() {
        "read" => mail::Act::Read(true),
        "unread" => mail::Act::Read(false),
        "flag" => mail::Act::Flag(true),
        "unflag" => mail::Act::Flag(false),
        "delete" => mail::Act::Delete,
        "archive" => mail::Act::Move("archive".into()),
        "move" => mail::Act::Move(to.filter(|t| !t.is_empty()).ok_or("no folder to move it to")?),
        other => return Err(format!("unknown: {other}")),
    };
    let (b, t) = token(&h).await?;
    let mut ids = mail::ids_in(&b.http, &t, &folder, &conversation).await.map_err(err)?;
    // "unread": the newest one, as Outlook does
    if what == mail::Act::Read(false) {
        ids.truncate(1);
    }
    mail::act(&b.http, &t, &ids, &what).await.map_err(err)
}

/// Every message in a folder read.
#[tauri::command]
pub async fn mail_all_read(h: AppHandle, folder: String) -> Result<usize, String> {
    let (b, t) = token(&h).await?;
    let ids = mail::unread_in(&b.http, &t, &folder, 2000).await.map_err(err)?;
    mail::act(&b.http, &t, &ids, &mail::Act::Read(true)).await.map_err(err)?;
    Ok(ids.len())
}

#[tauri::command]
pub async fn mail_thread(h: AppHandle, conversation: String) -> Result<Vec<MailRow>, String> {
    let (b, t) = token(&h).await?;
    let found = mail::thread(&b.http, &t, &conversation).await.map_err(err)?;
    let unread: Vec<String> = found.iter().filter(|m| !m.read).map(|m| m.id.clone()).collect();
    if !unread.is_empty() {
        let (http, t) = (b.http.clone(), t.clone());
        tauri::async_runtime::spawn(async move {
            if let Err(e) = mail::mark_read(&http, &t, &unread).await {
                eprintln!("ttuyrmsh-gui: mail read: {e:#}");
            }
        });
    }
    let names = |a: &[mail::Address]| a.iter().map(|p| p.name.clone()).collect();
    Ok(found
        .into_iter()
        .map(|m| MailRow {
            mine: m.from.email.eq_ignore_ascii_case(me()),
            sender: m.from.name.clone(),
            email: m.from.email.clone(),
            ms: m.received.timestamp_millis(),
            html: mail_html(&m.html),
            to: names(&m.to),
            cc: names(&m.cc),
            subject: m.subject,
            attachments: m.attachments,
            read: m.read,
            id: m.id,
        })
        .collect())
}

/// An e-mail's HTML for a bubble: text, lists, tables and links; no
/// styles, no scripts, no pictures (remote ones tell the sender you read
/// it; inline ones come apart, later).
pub(crate) fn mail_html(src: &str) -> String {
    let tags: HashSet<&str> = [
        "a", "b", "strong", "i", "em", "u", "s", "strike", "del", "p", "br", "div", "span", "ul", "ol", "li", "blockquote", "pre", "code", "h1", "h2", "h3",
        "h4", "h5", "h6", "table", "thead", "tbody", "tfoot", "tr", "td", "th", "hr", "sub", "sup", "small",
    ]
    .into_iter()
    .collect();
    let clean = ammonia::Builder::default()
        .tags(tags)
        .clean_content_tags(["script", "style", "head", "title"].into_iter().collect())
        .url_schemes(["http", "https", "mailto"].into_iter().collect())
        .link_rel(Some("noopener noreferrer"))
        .clean(src)
        .to_string();
    trim_blank(&without_empty(&clean))
}

/// What is left of signatures, spacers and the pictures taken out: empty
/// paragraphs, cells and tables, runs of line breaks.
fn without_empty(html: &str) -> String {
    const TAGS: [&str; 14] = ["p", "div", "span", "b", "strong", "i", "em", "u", "td", "th", "tr", "tbody", "thead", "table"];
    let blank = |s: &str| {
        let mut rest = s.trim();
        loop {
            let before = rest.len();
            for b in ["&nbsp;", "<br>", "\u{a0}"] {
                rest = rest.trim_start_matches(b).trim_start();
            }
            if rest.is_empty() {
                return true;
            }
            if rest.len() == before {
                return false;
            }
        }
    };
    let mut out = html.to_string();
    loop {
        let before = out.len();
        for t in TAGS {
            let (open, close) = (format!("<{t}>"), format!("</{t}>"));
            let mut from = 0;
            while let Some(i) = out[from..].find(&open).map(|i| i + from) {
                let inner = i + open.len();
                match out[inner..].find(&close) {
                    Some(j) if !out[inner..inner + j].contains('<') || blank(&out[inner..inner + j]) => {
                        if blank(&out[inner..inner + j]) {
                            // a paragraph's place stays as one break between its neighbours
                            let keep = if t == "p" || t == "div" { "<br>" } else { "" };
                            out.replace_range(i..inner + j + close.len(), keep);
                            from = i;
                        } else {
                            from = inner;
                        }
                    }
                    _ => from = inner,
                }
            }
        }
        while out.contains("<br><br><br>") {
            out = out.replace("<br><br><br>", "<br><br>");
        }
        while out.contains("<br>\n<br>\n<br>") {
            out = out.replace("<br>\n<br>\n<br>", "<br>\n<br>");
        }
        if out.len() == before {
            return out;
        }
    }
}

/// Outlook's bodies end in empty paragraphs and line breaks.
fn trim_blank(html: &str) -> String {
    let mut s = html.trim().to_string();
    loop {
        let before = s.len();
        for tail in ["<br>", "<p></p>", "<div></div>", "<p>&nbsp;</p>", "<div>&nbsp;</div>", "&nbsp;"] {
            if let Some(t) = s.strip_suffix(tail) {
                s = t.trim_end().to_string();
            }
        }
        if s.len() == before {
            return s;
        }
    }
}

#[derive(Clone, Serialize)]
struct MailNews {
    conversation: String,
    folder: String,
}

/// Outlook web's channel, for as long as the window is open.
pub fn start(h: AppHandle) {
    if std::env::var_os("TTUYRMSH_GUI_NO_MAIL").is_some() {
        return;
    }
    let Some(b) = h.state::<App>().live.get().cloned() else { return };
    tauri::async_runtime::spawn(async move {
        // the inbox's id (and your address) first, once
        let inbox = loop {
            match token(&h).await {
                Ok((b, t)) => match mail::folders(&b.http, &t).await {
                    Ok(fs) => {
                        if let Some(f) = fs.into_iter().find(|f| f.well_known.as_deref() == Some("inbox")) {
                            break f.id;
                        }
                    }
                    Err(e) => eprintln!("ttuyrmsh-gui: mail folders: {e:#}"),
                },
                Err(e) => eprintln!("ttuyrmsh-gui: mail: {e}"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let tokens = {
            let b = b.clone();
            move || {
                let (b, inbox) = (b.clone(), inbox.clone());
                async move {
                    let mut s = b.session.lock().await;
                    s.ensure_fresh(&b.http).await?;
                    Ok((s.token_for(&b.http, mail::OUTLOOK_RESOURCE).await?, inbox))
                }
            }
        };
        tauri::async_runtime::spawn(mail::keep_up(b.http.clone(), tokens, tx));
        let since = crate::started_ms() as i64;
        let mut told: HashSet<String> = HashSet::new();
        while let Some(p) = rx.recv().await {
            match p {
                MailPush::Up => {
                    let _ = h.emit("mail_push", true);
                }
                MailPush::Down(why) => {
                    eprintln!("ttuyrmsh-gui: mail channel down ({why})");
                    let _ = h.emit("mail_push", false);
                }
                MailPush::Folder(folder, unread) => {
                    let _ = h.emit("mail_count", (folder, unread));
                }
                MailPush::Row(m) => {
                    let _ = h.emit("mail", MailNews { conversation: m.conversation.clone(), folder: m.folder.clone() });
                    if !m.read && m.received.timestamp_millis() >= since && told.insert(m.id.clone()) && !m.from.email.eq_ignore_ascii_case(me()) {
                        notify(&m);
                    }
                }
            }
        }
    });
}

fn notify(m: &mail::Mail) {
    if std::env::var_os("TTUYRMSH_GUI_NO_NOTIFY").is_some() {
        return;
    }
    let looking = crate::alerts::VIEWING.lock().is_ok_and(|v| v.focused_on(&format!("mail:{}", m.conversation)));
    let (quiet, preview) = crate::alerts::PREFS.lock().map(|p| p.quiet_for_mail()).unwrap_or((false, true));
    if looking || quiet {
        return;
    }
    let text = if preview { m.preview.lines().find(|l| !l.trim().is_empty()).unwrap_or("").to_string() } else { "…".into() };
    desktop_notify(&format!("✉ {}", mail::plain_subject(&m.subject)), &m.from.name, &text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_html_keeps_text_and_tables_not_pictures_or_styles() {
        let html = mail_html(
            r#"<html><head><title>x</title><style>p{color:red}</style></head><body><p style="color:red">Oi <b>Ana</b></p><img src="https://track.er/p.gif"><table><tr><td>1</td></tr></table><a href="https://a.b/c" onclick="x()">link</a><p>&nbsp;</p><br></body></html>"#,
        );
        assert_eq!(html, r#"<p>Oi <b>Ana</b></p><table><tbody><tr><td>1</td></tr></tbody></table><a href="https://a.b/c" rel="noopener noreferrer">link</a>"#);
    }

    #[test]
    fn a_signature_without_its_pictures_leaves_no_hole() {
        let html = mail_html(r#"<p>Ciente!</p><p>&nbsp;</p><p>Atenciosamente,</p><div><br></div><table><tr><td><img src="https://x/logo.png"></td><td><span><img src="cid:a"></span></td></tr></table><div><span>&nbsp;</span></div><p><br></p>"#);
        assert_eq!(html, "<p>Ciente!</p><br><p>Atenciosamente,</p>");
    }
}
