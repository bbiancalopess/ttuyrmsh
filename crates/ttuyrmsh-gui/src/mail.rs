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
use crate::App;

/// Your address (the thread's own lines go on the right).
static ME: OnceLock<String> = OnceLock::new();

/// Outlook's token: mail goes through Outlook web's own API (owa.rs).
async fn token(h: &AppHandle) -> Result<(std::sync::Arc<crate::live::Backend>, String), String> {
    let app = h.state::<App>();
    let b = crate::live::live(&app)?;
    let t = {
        let mut s = b.session.lock().await;
        s.ensure_fresh(&b.http).await.map_err(err)?;
        s.token_for(&b.http, mail::OUTLOOK_RESOURCE).await.map_err(err)?
    };
    if ME.get().is_none() {
        if let Some(me) = mail::address(&t) {
            let _ = ME.set(me);
        }
    }
    Ok((b, t))
}

/// Your Outlook settings, as Outlook has them.
#[tauri::command]
pub async fn outlook_settings(h: AppHandle) -> Result<ttuyrmsh_core::outlook_settings::OutlookSettings, String> {
    let (b, t) = token(&h).await?;
    Ok(ttuyrmsh_core::outlook_settings::read(&b.http, &t).await)
}

/// Changes some of them in Outlook: `part` mail, calendar, junk or auto_reply, `changes` by
/// the names `outlook_settings` gives.
#[tauri::command]
pub async fn outlook_set(h: AppHandle, part: String, changes: serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    let (b, t) = token(&h).await?;
    ttuyrmsh_core::outlook_settings::set(&b.http, &t, &part, &changes).await.map_err(err)
}

/// An inbox rule: `act` on, off, delete or move (to `priority`).
#[tauri::command]
pub async fn outlook_rule(h: AppHandle, act: String, id: String, priority: Option<i64>) -> Result<(), String> {
    let (b, t) = token(&h).await?;
    ttuyrmsh_core::outlook_settings::rule(&b.http, &t, &act, &id, priority).await.map_err(err)
}

/// Renames one of your mail folders, in Outlook.
#[tauri::command]
pub async fn mail_rename_folder(h: AppHandle, id: String, name: String) -> Result<(), String> {
    let (b, t) = token(&h).await?;
    mail::rename_folder(&b.http, &t, &id, &name).await.map_err(err)
}

/// A new inbox rule, made in Outlook.
#[tauri::command]
pub async fn outlook_new_rule(h: AppHandle, rule: ttuyrmsh_core::outlook_settings::NewRule) -> Result<(), String> {
    let (b, t) = token(&h).await?;
    ttuyrmsh_core::outlook_settings::new_rule(&b.http, &t, &rule).await.map_err(err)
}

/// A category: `act` add (gives its id), color or delete.
#[tauri::command]
pub async fn outlook_category(h: AppHandle, act: String, id: Option<String>, name: Option<String>, color: Option<i64>) -> Result<Option<String>, String> {
    use ttuyrmsh_core::outlook_settings as os;
    let (b, t) = token(&h).await?;
    let id = id.unwrap_or_default();
    match act.as_str() {
        "add" => os::add_category(&b.http, &t, name.as_deref().unwrap_or(""), color.unwrap_or(-1)).await.map(Some),
        "color" => os::color_category(&b.http, &t, &id, color.unwrap_or(-1)).await.map(|_| None),
        "delete" => os::delete_category(&b.http, &t, &id).await.map(|_| None),
        _ => return Err(format!("no such category action: {act}")),
    }
    .map_err(err)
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
    /// the folder its newest message is in (a search's finds are anywhere)
    folder: String,
}

/// A folder's threads, the newest first, from the disk cache (`mail_sync`
/// keeps it): `top` of them from `skip`. Nothing asked of the network.
#[tauri::command]
pub async fn mail_threads(h: AppHandle, folder: String, top: Option<usize>, skip: Option<usize>) -> Result<Vec<ThreadRow>, String> {
    token(&h).await?; // your address, for whose lines are yours
    let app = h.state::<App>();
    let found: Vec<mail::Mail> =
        app.cache.mail_page(&folder, skip.unwrap_or(0), top.unwrap_or(80)).map_err(err)?.iter().filter_map(mail::Mail::from_owa).collect();
    Ok(rows(&found))
}

/// What `mail_sync` did: whether the folder changed, and whether it is
/// all read (false: call again for more).
#[derive(Serialize)]
pub struct Synced {
    changed: bool,
    done: bool,
}

/// Folders being read now: one reader a folder.
static SYNCING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// A folder's changes into the disk cache, a few pages at a time: the
/// first time its newest messages first (to show at once), then all of it
/// (Graph's delta); after that only what changed.
#[tauri::command]
pub async fn mail_sync(h: AppHandle, folder: String) -> Result<Synced, String> {
    {
        let mut on = SYNCING.lock().unwrap_or_else(|e| e.into_inner());
        if on.contains(&folder) {
            return Ok(Synced { changed: false, done: true });
        }
        on.push(folder.clone());
    }
    let out = sync(&h, &folder).await;
    SYNCING.lock().unwrap_or_else(|e| e.into_inner()).retain(|f| f != &folder);
    out
}

async fn sync(h: &AppHandle, folder: &str) -> Result<Synced, String> {
    let (b, t) = token(h).await?;
    let app = h.state::<App>();
    let key = format!("owa_sync:{folder}");
    let put = |raws: &[serde_json::Value]| {
        let rows: Vec<(String, String, i64, serde_json::Value)> = raws
            .iter()
            .filter_map(|v| {
                let id = mail::graph_id(v["ItemId"]["Id"].as_str()?);
                let at = v["DateTimeReceived"].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map_or(0, |d| d.timestamp_millis());
                Some((id, folder.to_string(), at, v.clone()))
            })
            .collect();
        app.cache.put_mail(&rows).map_err(err)
    };
    let mut state = app.cache.meta(&key).ok().flatten().filter(|s| !s.is_empty());
    let mut changed = false;
    if state.is_none() {
        // the first time: what is newest, to show now; then the rest
        app.cache.forget_mail(folder).map_err(err)?;
        put(&mail::newest_raw(&b.http, &t, folder, 50, 0).await.map_err(err)?)?;
        changed = true;
    }
    for _ in 0..8 {
        let page = match mail::changes(&b.http, &t, folder, state.as_deref()).await {
            Ok(p) => p,
            // a state the server no longer knows: from nothing again
            Err(e) if format!("{e:#}").contains("SyncState") => {
                let _ = app.cache.del_meta(&key);
                return Err(err(e));
            }
            Err(e) => return Err(err(e)),
        };
        if !page.changed.is_empty() || !page.gone.is_empty() || !page.read.is_empty() {
            changed = true;
        }
        put(&page.changed)?;
        app.cache.drop_mail(folder, &page.gone).map_err(err)?;
        for (id, read) in &page.read {
            app.cache.set_mail_read(id, *read).map_err(err)?;
        }
        app.cache.set_meta(&key, &page.state).map_err(err)?;
        state = Some(page.state);
        if page.done {
            return Ok(Synced { changed, done: true });
        }
    }
    Ok(Synced { changed, done: false })
}

#[tauri::command]
pub fn set_unread(h: AppHandle, n: i64) {
    if let Some(w) = h.get_webview_window("main") {
        let _ = w.set_badge_count((n > 0).then_some(n));
        let _ = w.set_title(&if n > 0 { format!("({n}) ttuyrmsh") } else { "ttuyrmsh".into() });
    }
}

/// E-mail with these words, anywhere in your mailbox, as threads.
#[tauri::command]
pub async fn mail_search(h: AppHandle, q: String) -> Result<Vec<ThreadRow>, String> {
    if q.trim().is_empty() {
        return Ok(Vec::new());
    }
    let (b, t) = token(&h).await?;
    let found = mail::search(&b.http, &t, q.trim(), 50).await.map_err(err)?;
    Ok(rows(&found))
}

fn rows(found: &[mail::Mail]) -> Vec<ThreadRow> {
    mail::threads(found, me())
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
                folder: th.last.folder.clone(),
            }
        })
        .collect()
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
    /// only in another's history
    /// laid out by its sender: shown on paper, as sent (`designed`)
    designed: bool,
    quoted: bool,
    /// its sensitivity label ("USO INTERNO"), out of its words
    label: Option<String>,
    important: bool,
    /// who it went to, with their addresses: to answer it
    to_addr: Vec<Person>,
    cc_addr: Vec<Person>,
    bcc_addr: Vec<Person>,
    /// the files sent with it, as a chat's
    files: Vec<FileRow>,
    /// saved (Outlook's flag), and when Outlook reminds you of it
    flagged: bool,
    reminder_ms: Option<i64>,
    /// Outlook's reactions, as a chat's
    reactions: Vec<crate::ReactionRow>,
    /// its address in Outlook on the web
    link: String,
    /// for Outlook's "Ignore conversation"
    conversation: String,
    /// a meeting's e-mail: when it is and what changed
    meeting: Option<MeetingRow>,
}

/// The meeting of an e-mail, for its card. Times are in ms; whole days
/// start and end at midnight here.
#[derive(Serialize)]
pub struct MeetingRow {
    /// invite, update, cancelled, accepted, tentative or declined
    kind: &'static str,
    start_ms: i64,
    end_ms: i64,
    all_day: bool,
    location: String,
    series: bool,
    occurrence: bool,
    outdated: bool,
    /// what it was, only if this e-mail changed it
    before: Option<(i64, i64)>,
    before_location: Option<String>,
    text_changed: bool,
    proposed: Option<(i64, i64)>,
}

impl From<&mail::Meeting> for MeetingRow {
    fn from(m: &mail::Meeting) -> MeetingRow {
        let ms = |(a, b): mail::Span| (a.timestamp_millis(), b.timestamp_millis());
        MeetingRow {
            kind: m.kind.as_str(),
            start_ms: m.start.timestamp_millis(),
            end_ms: m.end.timestamp_millis(),
            all_day: m.all_day,
            location: m.location.clone(),
            series: m.series,
            occurrence: m.occurrence,
            outdated: m.outdated,
            before: m.before.map(ms),
            before_location: m.before_location.clone(),
            text_changed: m.text_changed,
            proposed: m.proposed.map(ms),
        }
    }
}

/// A file sent with a message, as the page draws a chat's.
#[derive(Serialize)]
pub struct FileRow {
    /// the attachment's id (to open it); empty for a cloud file
    id: String,
    name: String,
    /// its extension ("PDF")
    kind: String,
    size: u64,
    /// a cloud file's address: opened as a chat's
    url: Option<String>,
    /// a picture's small copy: [address, size unknown]
    preview: Option<(String, Option<(u32, u32)>)>,
}

/// Pictures up to this size show in place, as Teams'.
const PREVIEWED: u64 = 15 << 20;

fn file_rows(m: &mail::Mail) -> Vec<FileRow> {
    use base64::Engine;
    let b64 = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
    m.shown_files()
        .into_iter()
        .map(|f| {
            let kind = f.name.rsplit_once('.').map(|(_, e)| e.to_ascii_uppercase()).filter(|e| e.len() <= 5).unwrap_or_default();
            let picture = f.link.is_none() && f.content_type.starts_with("image/") && f.size <= PREVIEWED;
            FileRow {
                id: if f.link.is_some() { String::new() } else { f.id.clone() },
                name: f.name.clone(),
                kind,
                size: f.size,
                url: f.link.clone(),
                preview: picture.then(|| (format!("{}/mailfile/{}", crate::media_base(), b64(&f.id)), None)),
            }
        })
        .collect()
}

/// A picture sent as a file (`media://localhost/mailfile/…`): read once,
/// then kept with the other images.
pub(crate) async fn file_picture(h: &AppHandle, id: &str) -> Option<std::path::PathBuf> {
    use ttuyrmsh_core::media;
    let key = format!("mailfile:{id}");
    if let Some(p) = media::kept_image(&key) {
        return Some(p);
    }
    let (b, t) = token(h).await.ok()?;
    let (_, ty, bytes) = mail::attachment(&b.http, &t, id).await.map_err(|e| eprintln!("ttuyrmsh-gui: a mail's file: {e}")).ok()?;
    media::keep_image(&key, &bytes, Some(&ty)).ok()
}

/// A file sent with a message: saved to the downloads folder, then opened
/// (as a chat's). Gives where it went.
#[tauri::command]
pub async fn mail_file(h: AppHandle, id: String, open: Option<bool>) -> Result<String, String> {
    use ttuyrmsh_core::{share, system};
    let (b, t) = token(&h).await?;
    let (name, _, bytes) = mail::attachment(&b.http, &t, &id).await.map_err(err)?;
    let dir = share::downloads_dir().map_err(err)?;
    let path = share::save(&dir, &name, &bytes).map_err(err)?;
    if open != Some(false) {
        system::open_file(&path).map_err(err)?;
    }
    Ok(path.to_string_lossy().into_owned())
}

/// The mailbox's room in Outlook, and each folder's.
#[tauri::command]
pub async fn mail_storage(h: AppHandle) -> Result<mail::Storage, String> {
    let (b, t) = token(&h).await?;
    mail::storage(&b.http, &t).await.map_err(err)
}

/// A message's Internet headers: (name, value), the route included.
#[tauri::command]
pub async fn mail_headers(h: AppHandle, id: String) -> Result<Vec<(String, String)>, String> {
    let (b, t) = token(&h).await?;
    mail::headers(&b.http, &t, &id).await.map_err(err)
}

/// The message as a .eml file in the downloads folder, named by its
/// subject. Gives where it went.
#[tauri::command]
pub async fn mail_save_eml(h: AppHandle, id: String, subject: String) -> Result<String, String> {
    use ttuyrmsh_core::share;
    let (b, t) = token(&h).await?;
    let bytes = mail::mime(&b.http, &t, &id).await.map_err(err)?;
    let base: String = subject.chars().map(|c| if c.is_alphanumeric() || " -_.,()".contains(c) { c } else { '_' }).collect::<String>().trim().chars().take(80).collect();
    let name = format!("{}.eml", if base.is_empty() { "message" } else { &base });
    let path = share::save(&share::downloads_dir().map_err(err)?, &name, &bytes).map_err(err)?;
    Ok(path.to_string_lossy().into_owned())
}

#[derive(Serialize, serde::Deserialize, Clone)]
pub struct Person {
    name: String,
    email: String,
}

impl From<&mail::Address> for Person {
    fn from(a: &mail::Address) -> Person {
        Person { name: a.name.clone(), email: a.email.clone() }
    }
}

impl From<Person> for mail::Address {
    fn from(p: Person) -> mail::Address {
        mail::Address { name: p.name, email: p.email }
    }
}

/// Does `what` in Outlook, then read or unread in the disk cache too: the
/// list is read from it, and a folder's changes can take a while to come.
async fn change(h: &AppHandle, http: &ttuyrmsh_core::reqwest::Client, t: &str, ids: &[String], what: &mail::Act) -> Result<(), String> {
    mail::act(http, t, ids, what).await.map_err(err)?;
    if let mail::Act::Read(read) = what {
        let app = h.state::<App>();
        for id in ids {
            // done in Outlook already: the next changes bring it here
            if let Err(e) = app.cache.set_mail_read(id, *read) {
                eprintln!("ttuyrmsh-gui: mail read, kept here: {e:#}");
            }
        }
    }
    Ok(())
}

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
    change(&h, &b.http, &t, &ids, &what).await
}

/// Does `act` to one message: read, unread, flag, unflag, delete, or
/// remind (a flag with Outlook's reminder at `at_ms`).
#[tauri::command]
pub async fn mail_message_act(h: AppHandle, id: String, act: String, at_ms: Option<i64>) -> Result<(), String> {
    let what = match act.as_str() {
        "read" => mail::Act::Read(true),
        "unread" => mail::Act::Read(false),
        "flag" => mail::Act::Flag(true),
        "unflag" => mail::Act::Flag(false),
        "delete" => mail::Act::Delete,
        "complete" => mail::Act::Complete,
        "noremind" => mail::Act::NoReminder,
        "remind" => mail::Act::Remind(at_ms.and_then(chrono::DateTime::from_timestamp_millis).ok_or("no time to remind you at")?),
        // "react:heart", "react:" takes yours off
        other if other.starts_with("react:") => mail::Act::React(other["react:".len()..].to_string()),
        other => return Err(format!("unknown: {other}")),
    };
    let (b, t) = token(&h).await?;
    change(&h, &b.http, &t, &[id], &what).await
}

/// Outlook's "Ignore conversation": it and what comes to it later go to
/// Deleted Items (`on` false: stop ignoring it).
#[tauri::command]
pub async fn mail_ignore(h: AppHandle, conversation: String, on: bool) -> Result<(), String> {
    let (b, t) = token(&h).await?;
    mail::ignore(&b.http, &t, &conversation, on).await.map_err(err)
}

/// An e-mail saved for later (flagged), as the Saved list shows it.
#[derive(Serialize)]
pub struct SavedMail {
    id: String,
    conversation: String,
    folder: String,
    subject: String,
    sender: String,
    email: String,
    ms: i64,
    preview: String,
    reminder_ms: Option<i64>,
}

/// Your flagged e-mails in every folder shown, the newest first.
#[tauri::command]
pub async fn mail_saved(h: AppHandle) -> Result<Vec<SavedMail>, String> {
    let (b, t) = token(&h).await?;
    let folders: Vec<String> = mail::folders(&b.http, &t).await.map_err(err)?.into_iter().map(|f| f.id).collect();
    Ok(mail::flagged(&b.http, &t, &folders)
        .await
        .map_err(err)?
        .into_iter()
        .map(|m| SavedMail {
            id: m.id,
            conversation: m.conversation,
            folder: m.folder,
            subject: m.subject,
            sender: m.from.name,
            email: m.from.email,
            ms: m.received.timestamp_millis(),
            preview: m.preview,
            reminder_ms: m.reminder.map(|t| t.timestamp_millis()),
        })
        .collect())
}

/// Every message in a folder read.
#[tauri::command]
pub async fn mail_all_read(h: AppHandle, folder: String) -> Result<usize, String> {
    let (b, t) = token(&h).await?;
    let ids = mail::unread_in(&b.http, &t, &folder, 2000).await.map_err(err)?;
    change(&h, &b.http, &t, &ids, &mail::Act::Read(true)).await?;
    Ok(ids.len())
}

/// People to write to (Graph's people: those you write to most first).
#[tauri::command]
pub async fn mail_people(h: AppHandle, q: String) -> Result<Vec<Person>, String> {
    if q.trim().len() < 2 {
        return Ok(Vec::new());
    }
    let (b, t) = token(&h).await?;
    Ok(mail::people(&b.http, &t, q.trim()).await.map_err(err)?.iter().map(Person::from).collect())
}

/// A file going with an e-mail: kept by Rust (`path`), as a chat's; `at`:
/// a picture in the text, where `<img data-at="N">` stands.
#[derive(serde::Deserialize)]
pub struct MailFile {
    path: String,
    name: String,
    at: Option<usize>,
}

/// Answers message `id` ("all", "one") or forwards it ("forward"): your
/// words on top of Outlook's draft (the history below), then sent; "new":
/// a message of its own, with `subject`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn mail_send(h: AppHandle, id: String, how: String, html: String, to: Vec<Person>, cc: Vec<Person>, bcc: Vec<Person>, files: Vec<MailFile>, subject: Option<String>) -> Result<(), String> {
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err("no one to send it to".into());
    }
    let how = match how.as_str() {
        "all" => mail::Compose::ReplyAll(id),
        "one" => mail::Compose::Reply(id),
        "forward" => mail::Compose::Forward(id),
        "new" => mail::Compose::New(subject.unwrap_or_default()),
        other => return Err(format!("unknown: {other}")),
    };
    let mut html = html;
    let mut parts = Vec::new();
    for f in files {
        let bytes = std::fs::read(&f.path).map_err(|e| format!("{}: {e}", f.name))?;
        if bytes.len() > 3 * 1024 * 1024 {
            return Err(format!("{}: over 3 MB, not yet", f.name));
        }
        let content_type = mime_of(&f.name);
        let inline = f.at.map(|at| {
            let cid = format!("ttuyrmsh-{at}");
            html = html.replace(&format!("<img data-at=\"{at}\">"), &format!("<img src=\"cid:{cid}\">"));
            cid
        });
        parts.push(mail::Part { name: f.name, content_type, bytes, inline });
    }
    let (b, t) = token(&h).await?;
    let outlook = {
        let mut s = b.session.lock().await;
        s.token_for(&b.http, mail::OUTLOOK_RESOURCE).await
    };
    if let Ok(outlook) = outlook {
        html = mail::sign_into(&b.http, &outlook, &html, &how, &mut parts).await;
    }
    let people = |l: Vec<Person>| l.into_iter().map(mail::Address::from).collect::<Vec<_>>();
    mail::send(&b.http, &t, &how, &html, &people(to), &people(cc), &people(bcc), parts).await.map_err(err)
}

fn mime_of(name: &str) -> String {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "zip" => "application/zip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
    .to_string()
}

/// A thread, oldest first; what was unread is marked read (as opening it
/// in Outlook does).
#[tauri::command]
pub async fn mail_thread(h: AppHandle, conversation: String) -> Result<Vec<MailRow>, String> {
    let (b, t) = token(&h).await?;
    let found = mail::thread(&b.http, &t, &conversation).await.map_err(err)?;
    let unread: Vec<String> = found.iter().filter(|m| !m.read).map(|m| m.id.clone()).collect();
    if !unread.is_empty() {
        let (http, t) = (b.http.clone(), t.clone());
        tauri::async_runtime::spawn(async move {
            if let Err(e) = change(&h, &http, &t, &unread, &mail::Act::Read(true)).await {
                eprintln!("ttuyrmsh-gui: mail read: {e}");
            }
        });
    }
    let names = |a: &[mail::Address]| a.iter().map(|p| p.name.clone()).collect();
    Ok(mail::with_history(found)
        .into_iter()
        .map(|mut m| {
            let label = mail::sensitivity(&m.html).map(|(label, rest)| {
                m.html = rest;
                label
            });
            MailRow {
                label,
                important: m.important,
                mine: !m.from.email.is_empty() && m.from.email.eq_ignore_ascii_case(me()),
                sender: m.from.name.clone(),
                email: m.from.email.clone(),
                ms: m.received.timestamp_millis(),
                // a quoted one's pictures are among those of the one quoting it
                html: with_pictures(&unwrapped(&mail_html(&m.html)), m.id.split('#').next().unwrap_or(&m.id)),
                quoted: m.id.contains("#q"),
                designed: designed(&m.html),
                to_addr: m.to.iter().map(Person::from).collect(),
                cc_addr: m.cc.iter().map(Person::from).collect(),
                bcc_addr: m.bcc.iter().map(Person::from).collect(),
                files: file_rows(&m),
                meeting: m.meeting.as_ref().map(MeetingRow::from),
                flagged: m.flagged,
                reminder_ms: m.reminder.map(|t| t.timestamp_millis()),
                reactions: m
                    .reactions
                    .iter()
                    .map(|r| {
                        let mine = m.my_reaction.as_deref() == Some(r.kind.as_str());
                        crate::mail_reaction_row(&r.kind, r.people.iter().map(|p| (p.name.clone(), p.email.clone())).collect(), mine, me())
                    })
                    .collect(),
                link: mail::web_link(m.id.split('#').next().unwrap_or(&m.id)),
                conversation: m.conversation.clone(),
                to: names(&m.to),
                cc: names(&m.cc),
                subject: m.subject,
                attachments: m.attachments,
                read: m.read,
                id: m.id,
            }
        })
        .collect())
}

/// Your Outlook signature (for new mail, or for answers), to show under
/// what you write: what `mail_send` puts there. Its pictures stay written
/// into it (data:), for here only.
#[derive(Serialize)]
pub struct SignatureRow {
    name: String,
    html: String,
}

#[tauri::command]
pub async fn mail_signature(h: AppHandle, new: bool) -> Result<Option<SignatureRow>, String> {
    let (b, _) = token(&h).await?;
    let outlook = {
        let mut s = b.session.lock().await;
        s.token_for(&b.http, mail::OUTLOOK_RESOURCE).await.map_err(err)?
    };
    let kind = if new { mail::Sign::New } else { mail::Sign::Reply };
    let sig = mail::signature_kept(&b.http, &outlook, kind).await.map_err(err)?;
    Ok(sig.map(|s| SignatureRow { name: s.name, html: signature_html(&s.html) }))
}

/// A signature, cleaned as mail is, its written-in pictures kept.
fn signature_html(src: &str) -> String {
    let tags: HashSet<&str> = ["a", "b", "strong", "i", "em", "u", "p", "br", "div", "span", "table", "tbody", "tr", "td", "img", "small", "hr"].into_iter().collect();
    ammonia::Builder::default()
        .tags(tags)
        .add_tag_attributes("img", ["src", "alt", "width", "height"])
        .clean_content_tags(["script", "style", "head", "title"].into_iter().collect())
        .url_schemes(["http", "https", "mailto", "data"].into_iter().collect())
        .link_rel(Some("noopener noreferrer"))
        .clean(src)
        .to_string()
}

/// Whether the sender laid the e-mail out (a newsletter): its tables
/// painted (a <style> alone says nothing: Outlook writes one in every
/// answer). Shown as sent, on paper, as Outlook does; the rest (answers,
/// notes) in the app's own colors.
pub(crate) fn designed(src: &str) -> bool {
    let low = src.to_ascii_lowercase();
    low.contains("<table") && (low.contains("bgcolor") || low.contains("background"))
}

/// What of an e-mail's own CSS stays: what lays it out and hides its
/// hidden parts (preview text, the other theme's logo), never what could
/// place it over the app (position) or fetch (url()s are not kept by
/// these: background-image is not among them). A designed one keeps its
/// colors and borders too; a plain one, written for white, does not.
const STYLE_LAYOUT: [&str; 34] = [
    "display", "visibility", "overflow", "max-height", "max-width", "min-width", "width", "height", "min-height", "text-align", "vertical-align",
    "font-weight", "font-style", "text-decoration", "white-space", "padding", "padding-top", "padding-right", "padding-bottom", "padding-left",
    "margin", "margin-top", "margin-right", "margin-bottom", "margin-left", "line-height", "letter-spacing", "font-size", "border-collapse",
    "border-spacing", "table-layout", "word-break", "overflow-wrap", "text-transform",
];
const STYLE_PAINT: [&str; 14] = [
    "color", "background-color", "border", "border-top", "border-right", "border-bottom", "border-left", "border-color", "border-width",
    "border-style", "border-radius", "font-family", "opacity", "text-decoration-color",
];

/// An e-mail's HTML for a bubble: text, lists, tables, links and pictures,
/// with what of its own CSS can stay (`STYLE_LAYOUT`, and `STYLE_PAINT`
/// when it is `designed`); no scripts.
/// The class a signature its mail program marked keeps here (the page
/// folds it, mail.js).
const SIGNATURE: &str = "ttuyrmsh-sig";

/// Signatures as mail programs mark them (Outlook's id="Signature", also
/// "x_Signature" when quoted; Gmail's class="gmail_signature"), as one
/// class the cleaning keeps: ids and other classes go.
fn marked_signature(src: &str) -> String {
    let mut out = src.to_string();
    for mark in [
        "id=\"Signature\"",
        "id=\"x_Signature\"",
        "id=\"signature\"",
        "id=\"ms-outlook-mobile-signature\"",
        "class=\"gmail_signature\"",
        "class=\"x_gmail_signature\"",
    ] {
        out = out.replace(mark, &format!("class=\"{SIGNATURE}\""));
    }
    out
}

pub(crate) fn mail_html(src: &str) -> String {
    let painted = designed(src);
    let src = &marked_signature(src);
    let tags: HashSet<&str> = [
        "a", "b", "strong", "i", "em", "u", "s", "strike", "del", "p", "br", "div", "span", "ul", "ol", "li", "blockquote", "pre", "code", "h1", "h2", "h3",
        "h4", "h5", "h6", "table", "thead", "tbody", "tfoot", "tr", "td", "th", "hr", "sub", "sup", "small", "img", "center", "font",
    ]
    .into_iter()
    .collect();
    let mut props: HashSet<&str> = STYLE_LAYOUT.into_iter().collect();
    if painted {
        props.extend(STYLE_PAINT);
    }
    let mut builder = ammonia::Builder::default();
    builder
        .tags(tags)
        .add_generic_attributes(["style", "align"])
        .filter_style_properties(props)
        .add_tag_attributes("img", ["src", "alt", "width", "height"])
        .add_tag_attributes("table", ["width", "cellpadding", "cellspacing", "border"])
        .add_tag_attributes("td", ["width", "height", "valign", "colspan", "rowspan"])
        .add_tag_attributes("th", ["width", "height", "valign", "colspan", "rowspan"])
        .add_allowed_classes("div", [SIGNATURE])
        .add_allowed_classes("table", [SIGNATURE])
        .add_allowed_classes("td", [SIGNATURE])
        .add_allowed_classes("p", [SIGNATURE]);
    if painted {
        builder.add_tag_attributes("table", ["bgcolor"]).add_tag_attributes("td", ["bgcolor"]).add_tag_attributes("font", ["color", "size", "face"]);
    }
    let clean = builder
        .clean_content_tags(["script", "style", "head", "title"].into_iter().collect())
        .url_schemes(["http", "https", "mailto", "cid"].into_iter().collect())
        .link_rel(Some("noopener noreferrer"))
        .clean(src)
        .to_string();
    // a style with nothing kept is no style
    trim_blank(&without_empty(&clean.replace(" style=\"\"", "").replace(" class=\"\"", "")))
}

/// The pictures of message `id` through the app's own scheme: one from
/// the web fetched by us (`media://`), one sent with it (`cid:`) from its
/// attachments. Always shown: whether you opened it is no secret to keep.
pub(crate) fn with_pictures(html: &str, id: &str) -> String {
    use base64::Engine;
    let b64 = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find("<img ") {
        let (before, tag) = rest.split_at(i);
        out.push_str(before);
        let end = tag.find('>').map_or(tag.len(), |e| e + 1);
        let (tag, after) = tag.split_at(end);
        let src = tag.split_once(" src=\"").and_then(|(_, s)| s.split_once('"')).map(|(s, _)| s.replace("&amp;", "&"));
        let to = match src.as_deref() {
            Some(s) if s.starts_with("cid:") => Some(format!("{}/mailcid/{}/{}", crate::media_base(), b64(id), b64(&s[4..]))),
            Some(s) if s.starts_with("https://") || s.starts_with("http://") => Some(crate::media_url(s)),
            _ => None,
        };
        if let (Some(src), Some(to)) = (src, to) {
            let old = format!(" src=\"{}\"", src.replace('&', "&amp;"));
            out.push_str(&tag.replacen(&old, &format!(" src=\"{to}\" loading=\"lazy\""), 1));
        } else {
            out.push_str(tag);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// A picture sent with a message (`media://localhost/mailcid/…`): read
/// from its attachments once, then kept with the other images.
pub(crate) async fn inline_picture(h: &AppHandle, id: &str, cid: &str) -> Option<std::path::PathBuf> {
    use ttuyrmsh_core::media;
    let key = |c: &str| format!("mailcid:{id}:{c}");
    if let Some(p) = media::kept_image(&key(cid)) {
        return Some(p);
    }
    let (b, t) = token(h).await.ok()?;
    let parts = mail::inline_parts(&b.http, &t, id).await.map_err(|e| eprintln!("ttuyrmsh-gui: a mail's pictures: {e}")).ok()?;
    let mut found = None;
    for (c, ty, bytes) in parts {
        let Ok(p) = media::keep_image(&key(&c), &bytes, Some(&ty)) else { continue };
        if c == cid {
            found = Some(p);
        }
    }
    found
}

/// A quoted message's own part comes inside its quote (Gmail's
/// blockquote): without it, and without the rule above the next one.
fn unwrapped(html: &str) -> String {
    let mut s = html.trim();
    loop {
        let before = s.len();
        s = s.trim_end_matches("<hr>").trim_end_matches("<br>").trim_start_matches("<br>").trim();
        // its own style may stay on it now (<blockquote style="margin:0">)
        if let Some(inner) = s.strip_prefix("<blockquote").filter(|r| r.starts_with('>') || r.starts_with(' ')).and_then(|r| r.split_once('>')).and_then(|(_, r)| r.strip_suffix("</blockquote>")) {
            s = inner.trim();
        }
        if s.len() == before {
            return s.to_string();
        }
    }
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
    desktop_notify(&format!("mail:{}", m.conversation), &format!("✉ {}", mail::plain_subject(&m.subject)), &m.from.name, &text);
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_newsletter_keeps_its_layout_and_hidden_parts_and_nothing_over_the_app() {
        let src = r##"<div style="display:none;max-height:0;overflow:hidden">preview</div><table width="600" bgcolor="#ffffff" style="position:fixed;top:0;background:url(https://t/x.png);background-color:#f0eee6;color:#111"><tr><td align="center" valign="top" style="padding:8px">Hi</td></tr></table><script>x()</script>"##;
        assert!(designed(src));
        let out = mail_html(src);
        assert!(out.contains("display:none"), "{out}");
        assert!(out.contains(r#"width="600""#) && out.contains(r##"bgcolor="#ffffff""##) && out.contains(r#"align="center""#), "{out}");
        assert!(out.contains("background-color:#f0eee6") && out.contains("color:#111"), "{out}");
        assert!(!out.contains("position") && !out.contains("url(") && !out.contains("script"), "{out}");
        // a plain one (an answer): its colors go, written for white
        let plain = mail_html(r#"<div style="color:rgb(0,0,0);font-weight:bold">Ok</div>"#);
        assert!(!plain.contains("color") && plain.contains("font-weight"), "{plain}");
    }

    #[test]
    fn a_signature_keeps_its_pictures_and_no_script() {
        let out = signature_html(r#"<div style="x"><b>Mia</b><img src="data:image/png;base64,AAAA" width="80"><script>x()</script><a href="javascript:x()">y</a></div>"#);
        assert_eq!(out, r#"<div><b>Mia</b><img src="data:image/png;base64,AAAA" width="80"><a rel="noopener noreferrer">y</a></div>"#);
    }

    use super::*;

    #[test]
    fn mail_html_keeps_text_tables_and_pictures_not_styles() {
        let html = mail_html(
            r#"<html><head><title>x</title><style>p{color:red}</style></head><body><p style="color:red">Oi <b>Ana</b></p><img src="https://a.b/p.gif" onerror="x()"><table><tr><td>1</td></tr></table><a href="https://a.b/c" onclick="x()">link</a><p>&nbsp;</p><br></body></html>"#,
        );
        assert_eq!(html, r#"<p>Oi <b>Ana</b></p><img src="https://a.b/p.gif"><table><tbody><tr><td>1</td></tr></tbody></table><a href="https://a.b/c" rel="noopener noreferrer">link</a>"#);
    }

    #[test]
    fn a_signature_keeps_its_pictures_and_loses_its_holes() {
        let html = mail_html(r#"<p>Ciente!</p><p>&nbsp;</p><p>Atenciosamente,</p><div><br></div><table><tr><td><img src="https://x/logo.png"></td><td><span><img src="cid:a@b"></span></td></tr></table><div><span>&nbsp;</span></div><p><br></p>"#);
        assert_eq!(html, r#"<p>Ciente!</p><br><p>Atenciosamente,</p><br><table><tbody><tr><td><img src="https://x/logo.png"></td><td><span><img src="cid:a@b"></span></td></tr></tbody></table>"#);
    }

    #[test]
    fn a_quoted_message_without_its_quote_around_it() {
        let html = r#"<div dir="ltr">Oi.</div><br><div class="gmail_quote"><div dir="ltr" class="gmail_attr">Em seg., 14 de dez. de 2026 às 16:40, Ana &lt;<a href="mailto:a@x">a@x</a>&gt; escreveu:<br></div><blockquote class="gmail_quote" style="margin:0"><div dir="ltr">Segunda.</div><br><div class="gmail_quote"><div dir="ltr" class="gmail_attr">Em dom., 13 de dez. de 2026 às 09:05, Ana &lt;a@x&gt; escreveu:<br></div><blockquote class="gmail_quote">Primeira.</blockquote></div></blockquote></div>"#;
        let (_, q) = ttuyrmsh_core::mail::history::split(html);
        let parts: Vec<String> = q.iter().map(|q| unwrapped(&mail_html(&q.html))).collect();
        assert_eq!(parts, ["<div>Segunda.</div>", "Primeira."]);
    }

    #[test]
    fn pictures_go_through_our_own_scheme() {
        use base64::Engine;
        let b64 = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
        let html = with_pictures(r#"<p>x</p><img src="cid:a@b" alt="logo"><img src="https://x/y?a=1&amp;b=2"><img src="data:x">"#, "M1");
        let base = crate::media_base();
        assert_eq!(
            html,
            format!(r#"<p>x</p><img src="{base}/mailcid/{}/{}" loading="lazy" alt="logo"><img src="{}" loading="lazy"><img src="data:x">"#, b64("M1"), b64("a@b"), crate::media_url("https://x/y?a=1&b=2"))
        );
    }

    #[test]
    fn a_marked_signature_keeps_its_mark() {
        let html = mail_html(r#"<div><p>Oi</p><div id="Signature"><p>Ana</p></div><div class="gmail_signature" dir="ltr">Bia</div><div id="x"></div></div>"#);
        assert_eq!(html.matches("class=\"ttuyrmsh-sig\"").count(), 2, "{html}");
        assert!(!html.contains("id="));
    }
}
