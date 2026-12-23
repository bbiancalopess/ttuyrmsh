//! Your e-mail, through Microsoft Graph (the token Teams' own login gives
//! has `Mail.ReadWrite` and `Mail.Send`), and Outlook web's notification
//! channel for the news (Graph's own push needs a public URL). See
//! `docs/api/mail.md`.
//!
//! Shown as chats: a folder is a section, a thread (`conversationId`) is a
//! conversation, a message is a line with only what it added
//! (`uniqueBody`). Most threads are one message from a system or a list:
//! [`Thread::notice`] tells them apart, to keep them out of the way.

pub mod history;

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use base64::Engine;
use chrono::{DateTime, Utc};
use rand::RngCore;
use reqwest::Client;
use serde_json::{json, Value};

use crate::owa;

pub const OUTLOOK_RESOURCE: &str = "https://outlook.office.com";
const OWA: &str = "https://outlook.office.com/owa";
/// What a thread's list reads of a message (Outlook web's names).
const LIST: [&str; 18] = [
    "ReminderIsSet", "ReminderDueBy", "Subject", "From", "DisplayTo", "DisplayCc", "DateTimeReceived", "IsRead", "HasAttachments", "Preview", "InferenceClassification", "ParentFolderId", "IsDraft",
    "Importance", "Flag", "Categories", "ConversationId", "ItemClass",
];

/// The shape of an item: its id and `props`; HTML bodies.
fn item_shape(props: &[&str]) -> Value {
    json!({ "__type": "ItemResponseShape:#Exchange", "BaseShape": "IdOnly", "BodyType": "HTML", "AdditionalProperties": props.iter().map(|p| owa::prop(p)).collect::<Vec<_>>() })
}
/// Folders in the order Outlook lists them, by their well-known names.
pub const WELL_KNOWN: [&str; 7] = ["inbox", "drafts", "sentitems", "archive", "deleteditems", "junkemail", "scheduled"];
/// Ids as Outlook web's channel gives them (and stable when a message moves).
const IMMUTABLE: &str = "IdType=\"ImmutableId\"";

#[derive(Debug, Clone, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    /// "inbox", "sentitems"…; `None` for your own
    pub well_known: Option<String>,
    pub unread: u32,
    pub total: u32,
    /// 0 at the top; a folder inside another comes right after it, one deeper
    pub depth: u32,
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Address {
    pub name: String,
    pub email: String,
}

#[cfg(test)]
impl Address {
    fn of(v: &Value) -> Address {
        let e = &v["emailAddress"];
        let email = e["address"].as_str().unwrap_or("").to_string();
        let name = e["name"].as_str().filter(|n| !n.trim().is_empty()).map(str::to_string).unwrap_or_else(|| email.clone());
        Address { name, email }
    }

    fn list(v: &Value) -> Vec<Address> {
        v.as_array().into_iter().flatten().map(Address::of).collect()
    }
}

/// One message, as a list or a thread shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mail {
    pub id: String,
    pub conversation: String,
    pub subject: String,
    pub from: Address,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    /// only on what you sent (read with a thread)
    pub bcc: Vec<Address>,
    pub received: DateTime<Utc>,
    pub read: bool,
    pub attachments: bool,
    pub preview: String,
    /// Outlook's Focused inbox (false: Other)
    pub focused: bool,
    pub folder: String,
    pub draft: bool,
    pub important: bool,
    pub flagged: bool,
    /// Outlook's categories ("[e-mails] fit")
    pub categories: Vec<String>,
    /// only what this message added (`uniqueBody`), HTML; empty in lists
    pub html: String,
    /// all of it, with the history it quotes (`body`); empty in lists
    pub full: String,
    /// the files sent with it (read with a thread)
    pub files: Vec<MailFile>,
    /// when Outlook reminds you of it (a flag with a reminder)
    pub reminder: Option<DateTime<Utc>>,
    /// Outlook's reactions (read with a thread): one each, of `REACTIONS`
    pub reactions: Vec<MailReaction>,
    /// yours among them
    pub my_reaction: Option<String>,
    /// the meeting it invites to, changes, cancels or answers (read with a
    /// thread)
    pub meeting: Option<Meeting>,
}

/// What a meeting's e-mail is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MeetingKind {
    #[default]
    Invite,
    Update,
    Cancelled,
    /// the answers of who was invited
    Accepted,
    Tentative,
    Declined,
}

impl MeetingKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MeetingKind::Invite => "invite",
            MeetingKind::Update => "update",
            MeetingKind::Cancelled => "cancelled",
            MeetingKind::Accepted => "accepted",
            MeetingKind::Tentative => "tentative",
            MeetingKind::Declined => "declined",
        }
    }
}

/// A start and an end.
pub type Span = (DateTime<Utc>, DateTime<Utc>);

/// The meeting of a meeting's e-mail, as that e-mail has it (the calendar
/// may have changed since), and what it changed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Meeting {
    pub kind: MeetingKind,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    /// whole days: from midnight to midnight here
    pub all_day: bool,
    pub location: String,
    /// a whole series (`start` is its first), or one meeting of a series
    pub series: bool,
    pub occurrence: bool,
    /// a later e-mail took its place
    pub outdated: bool,
    /// when and where it was, if this e-mail changed it (no place: "")
    pub before: Option<Span>,
    pub before_location: Option<String>,
    /// its description changed
    pub text_changed: bool,
    /// the time an answer proposes
    pub proposed: Option<Span>,
    /// which meeting: the event's id, and its place in a series
    uid: String,
    recurrence: String,
}

impl Meeting {
    fn from_owa(v: &Value) -> Option<Meeting> {
        let class = v["ItemClass"].as_str()?.strip_prefix("IPM.Schedule.Meeting.")?;
        let kind = match class {
            "Canceled" => MeetingKind::Cancelled,
            "Resp.Pos" => MeetingKind::Accepted,
            "Resp.Tent" => MeetingKind::Tentative,
            "Resp.Neg" => MeetingKind::Declined,
            "Request" if matches!(v["MeetingRequestType"].as_str(), Some("FullUpdate" | "InformationalUpdate" | "SilentUpdate")) => MeetingKind::Update,
            "Request" => MeetingKind::Invite,
            _ => return None,
        };
        let time = |v: &Value| DateTime::parse_from_rfc3339(v.as_str()?).ok().map(|t| t.with_timezone(&Utc));
        let (start, end) = (time(&v["Start"])?, time(&v["End"])?);
        let days = whole_days(start, end, v["IsAllDayEvent"] == true);
        let (start, end) = days.unwrap_or((start, end));
        let location = v["Location"]["DisplayName"].as_str().unwrap_or("").trim().to_string();
        // ChangeHighlights: each value as it was before (only what changed)
        let was = &v["ChangeHighlights"];
        let update = kind == MeetingKind::Update;
        let before = (time(&was["Start"]), time(&was["End"]));
        let before = (update && before != (None, None)).then(|| (before.0.unwrap_or(start), before.1.unwrap_or(end))).filter(|b| *b != (start, end));
        let series = v["CalendarItemType"] == "RecurringMaster";
        Some(Meeting {
            kind,
            start,
            end,
            all_day: days.is_some(),
            before,
            before_location: (update && was["HasLocationChanged"] == true).then(|| was["Location"].as_str().unwrap_or("").trim().to_string()).filter(|l| *l != location),
            text_changed: update && was["HasBodyChanged"] == true,
            location,
            series,
            occurrence: !series && (v["IsRecurring"] == true || v["RecurrenceId"].is_string()),
            outdated: v["IsOutOfDate"] == true,
            proposed: time(&v["ProposedStart"]).zip(time(&v["ProposedEnd"])),
            uid: v["UID"].as_str().unwrap_or("").to_string(),
            recurrence: v["RecurrenceId"].as_str().unwrap_or("").to_string(),
        })
    }
}

/// A meeting of whole days, from midnight to midnight here: Outlook seldom
/// says it is one in an e-mail (`said`), and then its days may be UTC's.
pub fn whole_days(start: DateTime<Utc>, end: DateTime<Utc>, said: bool) -> Option<Span> {
    use chrono::{Local, NaiveTime, TimeZone};
    let midnight = |t: NaiveTime| t == NaiveTime::MIN;
    let here = (start.with_timezone(&Local), end.with_timezone(&Local));
    if end > start && midnight(here.0.time()) && midnight(here.1.time()) {
        return Some((start, end));
    }
    if !said || !midnight(start.time()) || !midnight(end.time()) {
        return None;
    }
    let same_date = |t: DateTime<Utc>| Local.from_local_datetime(&t.naive_utc()).earliest().map(|d| d.with_timezone(&Utc));
    same_date(start).zip(same_date(end))
}

/// An update that doesn't say what it changed: compared to the invitation
/// or update of the same meeting before it in the thread (oldest first).
fn with_changes(thread: &mut [Mail]) {
    for i in 0..thread.len() {
        let (held, rest) = thread.split_at_mut(i);
        let Some(m) = rest[0].meeting.as_mut() else { continue };
        if m.kind != MeetingKind::Update || m.uid.is_empty() || m.before.is_some() || m.before_location.is_some() || m.text_changed {
            continue;
        }
        let same = |p: &&Meeting| matches!(p.kind, MeetingKind::Invite | MeetingKind::Update) && p.uid == m.uid && p.recurrence == m.recurrence;
        let Some(p) = held.iter().rev().filter_map(|h| h.meeting.as_ref()).find(same) else { continue };
        m.before = Some((p.start, p.end)).filter(|b| *b != (m.start, m.end));
        m.before_location = Some(p.location.clone()).filter(|l| *l != m.location);
    }
}

/// The reactions Outlook has: one person, one of these.
pub const REACTIONS: [&str; 6] = ["like", "heart", "laugh", "surprised", "sad", "celebrate"];

/// One kind of reaction on a message, and who left it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MailReaction {
    pub kind: String,
    pub people: Vec<Address>,
}

/// A message's address in Outlook on the web (Outlook's own "copy link").
pub fn web_link(id: &str) -> String {
    let id: String = owa_id(id).bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect();
    format!("https://outlook.office.com/owa/?ItemID={id}&exvsurl=1&viewmodel=ReadMessageItem")
}

/// A file sent with a message.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MailFile {
    /// Outlook web's id of the attachment (as it gives it)
    pub id: String,
    pub name: String,
    pub content_type: String,
    pub size: u64,
    /// a picture in the text (`cid:`), not a file of its own
    pub inline: bool,
    pub cid: String,
    /// an e-mail attached (kept as a .eml)
    pub message: bool,
    /// a cloud file's address (OneDrive / SharePoint) in place of its bytes
    pub link: Option<String>,
}

impl MailFile {
    fn from_owa(a: &Value) -> Option<MailFile> {
        let kind = a["__type"].as_str().unwrap_or("");
        let message = kind.starts_with("ItemAttachment");
        let name = a["Name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or(if message { "message" } else { "file" }).to_string();
        Some(MailFile {
            id: a["AttachmentId"]["Id"].as_str()?.to_string(),
            name: if message && !name.to_ascii_lowercase().ends_with(".eml") { format!("{name}.eml") } else { name },
            content_type: a["ContentType"].as_str().unwrap_or("").to_string(),
            size: a["Size"].as_u64().unwrap_or(0),
            inline: a["IsInline"].as_bool().unwrap_or(false),
            cid: a["ContentId"].as_str().unwrap_or("").trim_matches(['<', '>']).to_string(),
            message,
            link: kind
                .starts_with("ReferenceAttachment")
                .then(|| a["AttachLongPathName"].as_str().or(a["WebUrl"].as_str()).filter(|u| u.starts_with("https://")).map(str::to_string))
                .flatten(),
        })
    }
}

impl Mail {
    /// A message as Outlook web's API (and its channel) has it.
    pub fn from_owa(v: &Value) -> Option<Mail> {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let mailbox = |m: &Value| {
            let email = m["EmailAddress"].as_str().unwrap_or("").to_string();
            let name = m["Name"].as_str().filter(|n| !n.trim().is_empty()).map(str::to_string).unwrap_or_else(|| email.clone());
            Address { name, email }
        };
        let list = |k: &str, display: &str| {
            let got: Vec<Address> = v[k].as_array().into_iter().flatten().map(mailbox).collect();
            if !got.is_empty() {
                return got;
            }
            // the list only has the names ("Ana Souza; Bia Rocha")
            v[display].as_str().unwrap_or("").split(';').map(str::trim).filter(|n| !n.is_empty()).map(|n| Address { name: n.to_string(), email: String::new() }).collect()
        };
        let received = DateTime::parse_from_rfc3339(v["DateTimeReceived"].as_str()?).ok()?.with_timezone(&Utc);
        let body = |k: &str| v[k]["Value"].as_str().map(without_tip);
        Some(Mail {
            id: graph_id(v["ItemId"]["Id"].as_str()?),
            conversation: graph_id(v["ConversationId"]["Id"].as_str().unwrap_or("")),
            subject: s("Subject"),
            from: mailbox(&v["From"]["Mailbox"]),
            to: list("ToRecipients", "DisplayTo"),
            cc: list("CcRecipients", "DisplayCc"),
            bcc: v["BccRecipients"].as_array().into_iter().flatten().map(mailbox).collect(),
            received,
            read: v["IsRead"].as_bool().unwrap_or(true),
            attachments: v["HasAttachments"].as_bool().unwrap_or(false),
            // Outlook adds its own tip first ("Geralmente, você não recebe…")
            preview: without_tip_text(&s("Preview")),
            focused: v["InferenceClassification"].as_str() != Some("Other"),
            folder: graph_id(v["ParentFolderId"]["Id"].as_str().unwrap_or("")),
            draft: v["IsDraft"].as_bool().unwrap_or(false),
            important: v["Importance"] == "High",
            flagged: v["Flag"]["FlagStatus"] == "Flagged",
            categories: v["Categories"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
            html: body("UniqueBody").or_else(|| body("Body")).unwrap_or_default(),
            full: body("Body").unwrap_or_default(),
            files: v["Attachments"].as_array().into_iter().flatten().filter_map(MailFile::from_owa).collect(),
            // a flag's reminder: a meeting's invitation has its meeting's
            // (before it starts), not one you set
            reminder: (v["ReminderIsSet"].as_bool() == Some(true) && v["Flag"]["FlagStatus"] == "Flagged")
                .then(|| v["ReminderDueBy"].as_str().and_then(|t| DateTime::parse_from_rfc3339(t).ok()))
                .flatten()
                .map(|t| t.with_timezone(&Utc)),
            reactions: v["Reactions"].as_array().into_iter().flatten().filter_map(|r| {
                let people: Vec<Address> = r["Reactors"].as_array().into_iter().flatten().map(|p| {
                    let (name, email) = (p["ReactorEmail"]["Name"].as_str().unwrap_or(""), p["ReactorEmail"]["EmailAddress"].as_str().unwrap_or(""));
                    Address { name: if name.trim().is_empty() { email } else { name }.to_string(), email: email.to_string() }
                }).collect();
                Some(MailReaction { kind: r["ReactionType"].as_str()?.to_string(), people })
            }).filter(|r| !r.people.is_empty()).collect(),
            my_reaction: v["OwnerReactionType"].as_str().filter(|k| !k.is_empty()).map(str::to_string),
            meeting: Meeting::from_owa(v),
        })
    }

    /// The files to show as files: not the pictures its text shows (an
    /// inline one its text does not name is a file, as Outlook has it).
    pub fn shown_files(&self) -> Vec<&MailFile> {
        let named = |cid: &str| !cid.is_empty() && (self.full.contains(&format!("cid:{cid}")) || self.html.contains(&format!("cid:{cid}")));
        self.files.iter().filter(|f| !(f.inline && named(&f.cid))).collect()
    }

    #[cfg(test)]
    pub fn from_graph(v: &Value) -> Option<Mail> {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let received = v["receivedDateTime"].as_str().and_then(|t| DateTime::parse_from_rfc3339(t).ok())?.with_timezone(&Utc);
        Some(Mail {
            id: s("id"),
            conversation: s("conversationId"),
            subject: s("subject"),
            from: Address::of(&v["from"]),
            to: Address::list(&v["toRecipients"]),
            cc: Address::list(&v["ccRecipients"]),
            bcc: Address::list(&v["bccRecipients"]),
            received,
            read: v["isRead"].as_bool().unwrap_or(true),
            attachments: v["hasAttachments"].as_bool().unwrap_or(false),
            preview: without_tip_text(&s("bodyPreview")),
            focused: v["inferenceClassification"].as_str() != Some("other"),
            folder: s("parentFolderId"),
            draft: v["isDraft"].as_bool().unwrap_or(false),
            important: v["importance"].as_str() == Some("high"),
            flagged: v["flag"]["flagStatus"].as_str() == Some("flagged"),
            categories: v["categories"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
            html: without_tip(v["uniqueBody"]["content"].as_str().or(v["body"]["content"].as_str()).unwrap_or("")),
            full: v["body"]["content"].as_str().map(without_tip).unwrap_or_default(),
            files: Vec::new(),
            reminder: None,
            reactions: Vec::new(),
            my_reaction: None,
            meeting: None,
        })
    }
}

/// Outlook's "first contact" tip that it writes atop a message ("You don't
/// often get email from…  Learn why this is important"): a table of its
/// own, with a link to aka.ms. Not something the sender said.
pub fn without_tip(html: &str) -> String {
    let Some(at) = html.find("aka.ms/LearnAboutSenderIdentification") else { return html.to_string() };
    // the innermost table still open at the link: the tip's own
    let tag = |from: usize| html[from..].find("<table").map(|n| n + from).into_iter().chain(html[from..].find("</table").map(|n| n + from)).min();
    let mut open = Vec::new();
    let mut i = 0;
    while let Some(next) = tag(i).filter(|&n| n < at) {
        if html[next..].starts_with("</table") {
            open.pop();
        } else {
            open.push(next);
        }
        i = next + 2;
    }
    let Some(&start) = open.last() else { return html.to_string() };
    let mut depth = 1usize;
    let mut i = at;
    while let Some(next) = tag(i) {
        if html[next..].starts_with("</table") {
            depth -= 1;
            if depth == 0 {
                let end = html[next..].find('>').map_or(html.len(), |e| next + e + 1);
                return format!("{}{}", &html[..start], &html[end..]);
            }
        } else {
            depth += 1;
        }
        i = next + 2;
    }
    html.to_string()
}

/// The same tip in a preview: its first line.
pub fn without_tip_text(text: &str) -> String {
    match text.split_once(['\r', '\n']) {
        Some((first, rest)) if first.contains("Saiba por que isso é importante") || first.contains("Learn why this is important") || first.contains("Por qué esto es importante") => {
            rest.trim_start().to_string()
        }
        _ => text.to_string(),
    }
}

/// A conversation of the list: its messages in one folder, newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Thread {
    pub conversation: String,
    /// the subject without "RE:", "ENC:"…
    pub subject: String,
    pub last: Mail,
    pub count: usize,
    pub unread: usize,
    /// who wrote in it, newest first, without you
    pub people: Vec<Address>,
    /// a one-off from a system or a list, not a conversation with people
    pub notice: bool,
}

/// "RE: ENC: Orçamento" → "Orçamento" (Portuguese, English, Spanish prefixes).
pub fn plain_subject(s: &str) -> String {
    let mut rest = s.trim();
    loop {
        let Some((head, tail)) = rest.split_once(':') else { break };
        let h = head.trim().to_lowercase();
        let h = h.trim_end_matches(|c: char| c == ']' || c.is_ascii_digit() || c == '[');
        if !["re", "res", "enc", "fw", "fwd", "rv", "tr", "aw", "wg", "ref"].contains(&h) {
            break;
        }
        rest = tail.trim_start();
    }
    if rest.is_empty() { "(no subject)".into() } else { rest.to_string() }
}

/// A sender that is a machine: "no-reply@", "notifications@", "mailer-daemon"…
fn machine(email: &str) -> bool {
    let local = email.split('@').next().unwrap_or("").to_lowercase();
    ["noreply", "no-reply", "no_reply", "donotreply", "do-not-reply", "naoresponda", "nao-responda", "notification", "notify", "alert", "mailer", "postmaster", "bounce", "news", "marketing", "info", "automated", "system"]
        .iter()
        .any(|w| local.contains(w))
}

fn domain(email: &str) -> String {
    email.rsplit('@').next().unwrap_or("").to_lowercase()
}

/// The list's conversations: `mails` (one folder, any order) grouped by
/// thread, newest first. `me` is your address: a thread with a reply, or
/// from a person of your organization, is a conversation; the rest
/// (one message from outside or from a machine) a notice.
pub fn threads(mails: &[Mail], me: &str) -> Vec<Thread> {
    let mut by: HashMap<&str, Vec<&Mail>> = HashMap::new();
    let mut order = Vec::new();
    for m in mails {
        let key = if m.conversation.is_empty() { m.id.as_str() } else { m.conversation.as_str() };
        by.entry(key).or_insert_with(|| {
            order.push(key);
            Vec::new()
        }).push(m);
    }
    let home = domain(me);
    let mut out: Vec<Thread> = order
        .into_iter()
        .map(|key| {
            let mut ms = by.remove(key).unwrap_or_default();
            ms.sort_by(|a, b| b.received.cmp(&a.received));
            let last = ms[0].clone();
            let mut people: Vec<Address> = Vec::new();
            for m in &ms {
                if !m.from.email.eq_ignore_ascii_case(me) && !people.iter().any(|p| p.email.eq_ignore_ascii_case(&m.from.email)) {
                    people.push(m.from.clone());
                }
            }
            let replied = ms.len() > 1 || plain_subject(&last.subject) != last.subject.trim();
            let person_here = ms.iter().any(|m| !machine(&m.from.email) && domain(&m.from.email) == home && !home.is_empty());
            Thread {
                conversation: key.to_string(),
                subject: plain_subject(&last.subject),
                count: ms.len(),
                unread: ms.iter().filter(|m| !m.read).count(),
                people,
                notice: !(replied || person_here) || machine(&last.from.email) && ms.len() == 1,
                last,
            }
        })
        .collect();
    out.sort_by(|a, b| b.last.received.cmp(&a.last.received));
    out
}

/// Outlook's own folders that hold no mail you file.
fn kept(name: &str) -> bool {
    !matches!(name, "Outbox" | "Caixa de Saída" | "Conversation History" | "Histórico de Conversa" | "Histórico de Conversas" | "RSS Feeds" | "Feeds RSS" | "RSS Subscriptions" | "Assinaturas RSS" | "Sync Issues" | "Problemas de Sincronização")
}

/// Your folders: the well-known ones in Outlook's order, then yours by
/// name; each followed by the folders inside it (Inbox › Alerts…), three
/// deep at most. Outlook's other own folders (chats' history, feeds) stay
/// out, as hidden ones.
pub async fn folders(http: &Client, token: &str) -> Result<Vec<Folder>> {
    let mut props: Vec<Value> = ["DisplayName", "UnreadCount", "TotalCount", "ParentFolderId", "DistinguishedFolderId", "FolderClass", "ChildFolderCount"].iter().map(|p| owa::prop(p)).collect();
    props.push(json!({ "__type": "ExtendedPropertyUri:#Exchange", "PropertyTag": "0x10f4", "PropertyType": "Boolean" }));
    let body = owa::call(
        http,
        token,
        "FindFolder",
        json!({
            "__type": "FindFolderRequest:#Exchange",
            "FolderShape": { "__type": "FolderResponseShape:#Exchange", "BaseShape": "IdOnly", "AdditionalProperties": props },
            "Paging": owa::page(0, 10000),
            "ParentFolderIds": [owa::folder_ref("msgfolderroot")],
            "Traversal": "Deep",
            "ShapeName": "Folder",
            "ReturnParentFolder": true,
        }),
    )
    .await?;
    let all = owa::first(&body, "reading the mail folders")?["RootFolder"]["Folders"].as_array().cloned().unwrap_or_default();
    let hidden = |v: &Value| v["ExtendedProperty"].as_array().into_iter().flatten().any(|p| p["ExtendedFieldURI"]["PropertyTag"] == "0x10f4" && p["Value"] == "true");
    let mail = |v: &Value| v["FolderClass"].as_str().is_none_or(|c| c == "IPF.Note" || c.starts_with("IPF.Note."));
    let folders: Vec<(Folder, String)> = all
        .iter()
        .filter(|v| mail(v) && !hidden(v) && kept(v["DisplayName"].as_str().unwrap_or("")))
        .filter_map(|v| {
            let known = v["DistinguishedFolderId"].as_str().filter(|d| !d.is_empty());
            // Outlook's other own folders (chats' history, feeds…)
            if known.is_some_and(|k| !WELL_KNOWN.contains(&k)) {
                return None;
            }
            let id = graph_id(v["FolderId"]["Id"].as_str()?);
            let parent = graph_id(v["ParentFolderId"]["Id"].as_str().unwrap_or(""));
            Some((
                Folder {
                    id,
                    name: v["DisplayName"].as_str().unwrap_or("").to_string(),
                    well_known: known.map(str::to_string),
                    unread: v["UnreadCount"].as_u64().unwrap_or(0) as u32,
                    total: v["TotalCount"].as_u64().unwrap_or(0) as u32,
                    depth: 0,
                    parent: Some(parent.clone()),
                },
                parent,
            ))
        })
        .collect();
    let ids: std::collections::HashSet<&str> = all.iter().filter_map(|v| v["FolderId"]["Id"].as_str()).collect();
    let is_top = |parent: &str| !ids.contains(owa_id(parent).as_str());
    let mut top: Vec<&Folder> = folders.iter().filter(|(_, p)| is_top(p)).map(|(f, _)| f).collect();
    let rank = |f: &Folder| f.well_known.as_deref().and_then(|w| WELL_KNOWN.iter().position(|k| *k == w)).unwrap_or(WELL_KNOWN.len());
    top.sort_by_key(|f| (rank(f), f.name.to_lowercase()));
    fn under(f: &Folder, depth: u32, all: &[(Folder, String)], out: &mut Vec<Folder>) {
        let mut f = f.clone();
        f.depth = depth;
        let id = f.id.clone();
        if depth == 0 {
            f.parent = None;
        }
        out.push(f);
        if depth >= 3 {
            return;
        }
        let mut kids: Vec<&Folder> = all.iter().filter(|(_, p)| *p == id).map(|(k, _)| k).collect();
        kids.sort_by_key(|k| k.name.to_lowercase());
        for k in kids {
            under(k, depth + 1, all, out);
        }
    }
    let mut out = Vec::new();
    for f in top {
        under(f, 0, &folders, &mut out);
    }
    Ok(out)
}

/// A folder's messages as Outlook web sends them, newest first: `top`
/// after the `skip` newest (without their bodies), each with its folder.
pub async fn newest_raw(http: &Client, token: &str, folder: &str, top: usize, skip: usize) -> Result<Vec<Value>> {
    let body = owa::call(
        http,
        token,
        "FindItem",
        json!({
            "__type": "FindItemRequest:#Exchange",
            "ItemShape": item_shape(&LIST),
            "ParentFolderIds": [owa::folder_ref(folder)],
            "Traversal": "Shallow",
            "Paging": owa::page(skip, top),
            "SortOrder": [{ "__type": "SortResults:#Exchange", "Order": "Descending", "Path": owa::prop("DateTimeReceived") }],
        }),
    )
    .await?;
    let items = owa::first(&body, "reading the mail")?["RootFolder"]["Items"].as_array().cloned().unwrap_or_default();
    Ok(items.into_iter().map(|v| in_folder(v, folder)).collect())
}

/// A message read from a folder's list says which folder.
fn in_folder(mut v: Value, folder: &str) -> Value {
    if v["ParentFolderId"]["Id"].as_str().is_none_or(str::is_empty) && !WELL_KNOWN.contains(&folder) {
        v["ParentFolderId"] = json!({ "Id": owa_id(folder) });
    }
    v
}

/// The flagged messages in `folders` (ids, as `folders` gives them), the
/// newest first: Outlook's "Flagged", saved for later.
pub async fn flagged(http: &Client, token: &str, folders: &[String]) -> Result<Vec<Mail>> {
    if folders.is_empty() {
        return Ok(Vec::new());
    }
    // PidTagFlagStatus: 2 is flagged (1 done)
    let restriction = json!({
        "__type": "RestrictionType:#Exchange",
        "Item": { "__type": "IsEqualTo:#Exchange", "Item": { "__type": "ExtendedPropertyUri:#Exchange", "PropertyTag": "0x1090", "PropertyType": "Integer" }, "FieldURIOrConstant": { "__type": "FieldURIOrConstantType:#Exchange", "Item": { "__type": "Constant:#Exchange", "Value": "2" } } },
    });
    let mut out = Vec::new();
    for chunk in folders.chunks(100) {
        let body = owa::call(
            http,
            token,
            "FindItem",
            json!({
                "__type": "FindItemRequest:#Exchange",
                "ItemShape": item_shape(&LIST),
                "ParentFolderIds": chunk.iter().map(|f| owa::folder_ref(f)).collect::<Vec<_>>(),
                "Traversal": "Shallow",
                "Paging": owa::page(0, 200),
                "Restriction": restriction,
                "SortOrder": [{ "__type": "SortResults:#Exchange", "Order": "Descending", "Path": owa::prop("DateTimeReceived") }],
            }),
        )
        .await?;
        // one answer a folder, in their order
        for (a, folder) in owa::answers(&body, "reading flagged mail")?.iter().zip(chunk) {
            out.extend(a["RootFolder"]["Items"].as_array().into_iter().flatten().filter_map(|v| Mail::from_owa(&in_folder(v.clone(), folder))));
        }
    }
    out.sort_by(|a, b| b.received.cmp(&a.received));
    Ok(out)
}

/// A folder's messages, newest first: `top` of them after the `skip` newest
/// (without their bodies).
pub async fn messages(http: &Client, token: &str, folder: &str, top: usize, skip: usize) -> Result<Vec<Mail>> {
    Ok(newest_raw(http, token, folder, top, skip).await?.iter().filter_map(Mail::from_owa).collect())
}

/// A folder's changes since `state` (none: everything in it): messages new
/// or changed (their list fields), the ids gone (deleted or moved away),
/// read or unread elsewhere; `state` for the next call, and whether that
/// was all (`done`; else call again).
#[derive(Default, Debug)]
pub struct Changes {
    pub changed: Vec<Value>,
    pub gone: Vec<String>,
    pub read: Vec<(String, bool)>,
    pub state: String,
    pub done: bool,
}

/// A page of a folder's changes (Outlook web's SyncFolderItems).
pub async fn changes(http: &Client, token: &str, folder: &str, state: Option<&str>) -> Result<Changes> {
    let mut req = json!({
        "__type": "SyncFolderItemsRequest:#Exchange",
        "ItemShape": item_shape(&LIST),
        "SyncFolderId": owa::target(folder),
        "MaxChangesReturned": 200,
        "SyncScope": "NormalItems",
    });
    if let Some(s) = state.filter(|s| !s.is_empty()) {
        req["SyncState"] = json!(s);
    }
    let body = owa::call(http, token, "SyncFolderItems", req).await?;
    Ok(changes_from(owa::first(&body, "reading a folder's changes")?, folder))
}

/// A SyncFolderItems answer as [`Changes`].
fn changes_from(a: &Value, folder: &str) -> Changes {
    let found = a["Changes"]["Changes"].as_array().map_or(&[][..], Vec::as_slice);
    // Outlook leaves the field out when there is more
    let done = a["IncludesLastItemInRange"].as_bool().unwrap_or(false) || found.is_empty();
    let mut out = Changes { state: a["SyncState"].as_str().unwrap_or("").to_string(), done, ..Default::default() };
    for c in found {
        let id = |v: &Value| v["ItemId"]["Id"].as_str().map(graph_id);
        match c["ChangeType"].as_str().unwrap_or("") {
            "Delete" => out.gone.extend(id(c)),
            "ReadFlagChange" => out.read.extend(id(c).map(|i| (i, c["IsRead"].as_bool().unwrap_or(true)))),
            _ if c["Item"].is_object() => out.changed.push(in_folder(c["Item"].clone(), folder)),
            _ => {}
        }
    }
    out
}

/// Messages with these words anywhere (sender, subject, text,
/// attachments), in every folder, by relevance: Outlook web's search.
pub async fn search(http: &Client, token: &str, q: &str, top: usize) -> Result<Vec<Mail>> {
    let found = owa::search(http, token, q, top).await?;
    // Exchange keeps a copy of Teams' chats (sent by "19:…@thread.v2"):
    // those are the chats' own, not mail
    let chat_copy = |m: &Mail| m.from.name.starts_with("19:") || m.from.email.contains("@thread.") || m.from.email.contains("@unq.gbl.spaces");
    Ok(found.iter().filter_map(searched).filter(|m| !m.draft && !chat_copy(m)).collect())
}

/// A search's result (its `Source`) as a [`Mail`].
fn searched(v: &Value) -> Option<Mail> {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let id = |rest: &str, ews: &str| v[rest].as_str().map(str::to_string).or_else(|| v[ews]["Id"].as_str().or(v[ews].as_str()).map(graph_id)).unwrap_or_default();
    let from = &v["From"]["EmailAddress"];
    let received = DateTime::parse_from_rfc3339(v["DateTimeReceived"].as_str()?).ok()?.with_timezone(&Utc);
    Some(Mail {
        id: id("ItemRestId", "ItemId"),
        conversation: id("ConversationRestId", "ConversationId"),
        subject: Some(s("Subject")).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| s("ConversationTopic")),
        from: Address {
            name: from["Name"].as_str().unwrap_or("").to_string(),
            email: from["Address"].as_str().unwrap_or("").to_string(),
        },
        to: s("DisplayTo").split(';').map(str::trim).filter(|n| !n.is_empty()).map(|n| Address { name: n.to_string(), email: String::new() }).collect(),
        received,
        read: v["IsRead"].as_bool().unwrap_or(true),
        attachments: v["HasAttachments"].as_bool().unwrap_or(false),
        preview: without_tip_text(&s("Preview")),
        focused: v["InferenceClassification"].as_str() != Some("Other"),
        folder: id("ParentFolderRestId", "ParentFolderId"),
        draft: v["IsDraft"].as_bool().unwrap_or(false),
        important: v["Importance"] == "High",
        ..Mail::default()
    })
}

/// What a thread reads of each message.
const THREAD: [&str; 37] = [
    "Reactions", "OwnerReactionType", "ReminderIsSet", "ReminderDueBy", "Attachments", "Subject", "From", "ToRecipients", "CcRecipients", "BccRecipients", "DateTimeReceived", "IsRead", "HasAttachments", "Preview", "ParentFolderId", "IsDraft",
    "Importance", "Flag", "Categories", "ConversationId", "UniqueBody", "Body", "InferenceClassification", "ItemClass",
    // a meeting's e-mail: when, where and what it changed
    "Start", "End", "Location", "IsAllDayEvent", "CalendarItemType", "IsRecurring", "MeetingRequestType", "ChangeHighlights", "IsOutOfDate", "ProposedStart", "ProposedEnd", "UID", "RecurrenceId",
];

/// A conversation's messages as Outlook web has them (not in Deleted
/// Items or Drafts), oldest first, raw.
async fn conversation_items(http: &Client, token: &str, conversation: &str, props: &[&str]) -> Result<Vec<Value>> {
    let body = owa::call(
        http,
        token,
        "GetConversationItems",
        json!({
            "__type": "GetConversationItemsRequest:#Exchange",
            "ItemShape": item_shape(props),
            "FoldersToIgnore": [owa::folder_ref("deleteditems"), owa::folder_ref("drafts")],
            "SortOrder": "DateOrderAscending",
            "MaxItemsToReturn": 100,
            "Conversations": [{ "__type": "ConversationRequestType:#Exchange", "ConversationId": { "__type": "ItemId:#Exchange", "Id": owa_id(conversation) } }],
        }),
    )
    .await?;
    let a = owa::first(&body, "reading a mail thread")?;
    Ok(a["Conversation"]["ConversationNodes"].as_array().into_iter().flatten().flat_map(|n| n["Items"].as_array().into_iter().flatten()).cloned().collect())
}

/// A thread's messages in every folder, oldest first, each with only what
/// it added to the one before.
pub async fn thread(http: &Client, token: &str, conversation: &str) -> Result<Vec<Mail>> {
    let mut out: Vec<Mail> = conversation_items(http, token, conversation, &THREAD).await?.iter().filter_map(Mail::from_owa).filter(|m| !m.draft).collect();
    out.sort_by(|a, b| a.received.cmp(&b.received));
    with_changes(&mut out);
    Ok(out)
}

/// The sensitivity label Outlook writes at the top of a message's words
/// ("USO INTERNO", "Confidencial"): a short line in Calibri 10pt with a
/// 5pt margin, the first thing (or after a mail server's warning banner).
/// Its text, and the message without it, to show it as a label instead.
pub fn sensitivity(html: &str) -> Option<(String, String)> {
    let low = html.to_ascii_lowercase();
    let body = low.find("<body").unwrap_or(0);
    let mut from = body;
    while let Some(i) = low[from..].find("pt").map(|i| i + from) {
        let found = (|| {
            // the start tag holding this "5pt"/"5.0pt" margin
            let open = low[..i].rfind('<')?;
            let close = open + low[open..].find('>')?;
            if close < i {
                return None;
            }
            let tag = &low[open..=close];
            if !(tag.contains("margin:5pt") || tag.contains("margin:5.0pt") || tag.contains("margin-left:5pt") || tag.contains("margin: 5pt") || tag.contains("margin-left: 5pt")) {
                return None;
            }
            let name: String = tag[1..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if name != "p" && name != "div" {
                return None;
            }
            let end_tag = format!("</{name}>");
            let end = close + low[close..].find(&end_tag)? + end_tag.len();
            let text = crate::html::to_plain(&html[open..end]).trim().to_string();
            // little before it: at most a warning banner
            let before = crate::html::to_plain(&html[body..open]);
            if text.is_empty() || text.chars().count() > 40 || text.contains('\n') || before.trim().chars().count() > 600 {
                return None;
            }
            let mut rest_at = end;
            let after = &low[end..];
            let trimmed = after.trim_start();
            for br in ["<br>", "<br/>", "<br />"] {
                if trimmed.starts_with(br) {
                    rest_at = end + (after.len() - trimmed.len()) + br.len();
                    break;
                }
            }
            Some((text, format!("{}{}", &html[..open], &html[rest_at..])))
        })();
        if found.is_some() {
            return found;
        }
        from = i + 2;
        if from - body > 20_000 {
            return None;
        }
    }
    None
}

/// A message's pictures shown in its body (`cid:` in it): content id
/// (without its <>), type and bytes.
pub async fn inline_parts(http: &Client, token: &str, id: &str) -> Result<Vec<(String, String, Vec<u8>)>> {
    let body = owa::call(
        http,
        token,
        "GetItem",
        json!({ "__type": "GetItemRequest:#Exchange", "ItemShape": item_shape(&["Attachments"]), "ItemIds": [owa::item_ref(id)] }),
    )
    .await?;
    let item = &owa::first(&body, "reading a mail's pictures")?["Items"][0];
    let wanted: Vec<Value> = item["Attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["IsInline"].as_bool() == Some(true) || a["ContentId"].as_str().is_some_and(|c| !c.is_empty()))
        .filter_map(|a| a["AttachmentId"]["Id"].as_str().map(|i| json!({ "__type": "AttachmentId:#Exchange", "Id": i })))
        .collect();
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let body = owa::call(http, token, "GetAttachment", json!({ "__type": "GetAttachmentRequest:#Exchange", "AttachmentIds": wanted })).await?;
    Ok(owa::answers(&body, "reading a mail's pictures")?
        .into_iter()
        .flat_map(|a| a["Attachments"].as_array().cloned().unwrap_or_default())
        .filter_map(|a| {
            let cid = a["ContentId"].as_str()?.trim_matches(['<', '>']).to_string();
            let bytes = base64::engine::general_purpose::STANDARD.decode(a["Content"].as_str()?).ok()?;
            Some((cid, a["ContentType"].as_str().unwrap_or("image/png").to_string(), bytes))
        })
        .collect())
}

/// A file sent with a message, by its id: its name, type and bytes.
pub async fn attachment(http: &Client, token: &str, id: &str) -> Result<(String, String, Vec<u8>)> {
    use base64::Engine;
    let body = owa::call(
        http,
        token,
        "GetAttachment",
        json!({
            "__type": "GetAttachmentRequest:#Exchange",
            "AttachmentIds": [{ "__type": "AttachmentId:#Exchange", "Id": id }],
        }),
    )
    .await?;
    let a = &owa::first(&body, "reading the file")?["Attachments"][0];
    // an attached e-mail comes as fields, not as a file: Outlook opens it
    let Some(content) = a["Content"].as_str() else { bail!("an attached e-mail opens in Outlook for now") };
    let bytes = base64::engine::general_purpose::STANDARD.decode(content.trim()).context("reading the file")?;
    let message = a["__type"].as_str().is_some_and(|t| t.starts_with("ItemAttachment"));
    let name = a["Name"].as_str().unwrap_or("file").to_string();
    let name = if message && !name.to_ascii_lowercase().ends_with(".eml") { format!("{name}.eml") } else { name };
    let ty = if message { "message/rfc822".to_string() } else { a["ContentType"].as_str().unwrap_or("application/octet-stream").to_string() };
    Ok((name, ty, bytes))
}

/// A thread with the history its messages quote: each one you hold, with
/// only its own words, and each one only quoted (from before you were in
/// it, or sent from elsewhere), once, in time order. A quoted one keeps
/// the id of the message that quoted it ("<id>#q<n>"), for its pictures.
pub fn with_history(held: Vec<Mail>) -> Vec<Mail> {
    let gist = |html: &str| crate::html::to_plain(html).split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase().chars().take(80).collect::<String>();
    let same = |a: &Address, b: &Address| (!a.email.is_empty() && a.email.eq_ignore_ascii_case(&b.email)) || (!a.name.is_empty() && a.name.eq_ignore_ascii_case(&b.name));
    let mut out: Vec<Mail> = Vec::new();
    let mut quoted: Vec<Mail> = Vec::new();
    for m in &held {
        let mut mine = m.clone();
        mine.html = history::split(&m.html).0;
        out.push(mine);
    }
    let gists: Vec<String> = out.iter().map(|m| gist(&m.html)).collect();
    for m in &held {
        for (n, q) in history::split(&m.full).1.into_iter().enumerate() {
            let g = gist(&q.html);
            let close = |t: DateTime<Utc>| q.sent.is_some_and(|s| (s - t).num_seconds().abs() <= 180);
            let known = out.iter().zip(&gists).any(|(h, hg)| same(&h.from, &q.from) && (close(h.received) || (!g.is_empty() && *hg == g)))
                || quoted.iter().any(|h| same(&h.from, &q.from) && (close(h.received) || (!g.is_empty() && gist(&h.html) == g)));
            if known {
                continue;
            }
            quoted.push(Mail {
                id: format!("{}#q{n}", m.id),
                conversation: m.conversation.clone(),
                subject: q.subject,
                from: q.from,
                to: q.to,
                cc: q.cc,
                received: q.sent.unwrap_or(m.received - chrono::Duration::milliseconds(n as i64 + 1)),
                read: true,
                html: q.html,
                ..Default::default()
            });
        }
    }
    out.extend(quoted);
    out.sort_by(|a, b| a.received.cmp(&b.received));
    out
}

/// People to write to, by part of a name or address: those you write to
/// most first, people outside the company too (Outlook web's FindPeople).
pub async fn people(http: &Client, token: &str, q: &str) -> Result<Vec<Address>> {
    let body = owa::call(
        http,
        token,
        "FindPeople",
        json!({
            "__type": "FindPeopleRequest:#Exchange",
            "IndexedPageItemView": owa::page(0, 10),
            "QueryString": q,
            "PersonaShape": { "__type": "PersonaResponseShape:#Exchange", "BaseShape": "Default" },
            "ShouldResolveOneOffEmailAddress": false,
            "SearchPeopleSuggestionIndex": true,
        }),
    )
    .await?;
    let a = owa::first(&body, "looking for people")?;
    Ok(a["ResultSet"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let email = p["EmailAddress"]["EmailAddress"].as_str().filter(|e| e.contains('@'))?.to_string();
            let name = p["DisplayName"].as_str().filter(|n| !n.is_empty()).unwrap_or(&email).to_string();
            Some(Address { name, email })
        })
        .collect())
}

/// Who "reply all" goes to, as Outlook: the sender and everyone it went
/// to, you left out; for your own message, those you wrote to.
pub fn reply_all_people(m: &Mail, me: &str) -> (Vec<Address>, Vec<Address>) {
    let not_me = |a: &&Address| !a.email.eq_ignore_ascii_case(me);
    let mut to: Vec<Address> = Vec::new();
    let mine = m.from.email.eq_ignore_ascii_case(me);
    for a in (if mine { m.to.iter().collect::<Vec<_>>() } else { std::iter::once(&m.from).chain(&m.to).collect() }).into_iter().filter(not_me) {
        if !to.iter().any(|b| b.email.eq_ignore_ascii_case(&a.email)) {
            to.push(a.clone());
        }
    }
    let cc = m.cc.iter().filter(not_me).filter(|a| !to.iter().any(|b| b.email.eq_ignore_ascii_case(&a.email))).cloned().collect();
    (to, cc)
}

/// How a message is written: an answer to message `id`, to all or to its
/// sender, or `id` forwarded.
#[derive(Debug, Clone, PartialEq)]
pub enum Compose {
    ReplyAll(String),
    Reply(String),
    Forward(String),
    /// a new message, with this subject
    New(String),
}

/// A file sent with a message; `inline`: a picture in the text
/// (`<img src="cid:…">`), by that content id.
pub struct Part {
    pub name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub inline: Option<String>,
}

fn html(value: &str) -> Value {
    json!({ "__type": "BodyContentType:#Exchange", "BodyType": "HTML", "Value": value })
}

/// Writes and sends, as Outlook web does: an answer or forward is
/// Outlook's own (our words over the history, as Outlook writes it), with
/// the people of our lines. With files, it is saved first, the files
/// attached, then sent; a draft that could not go is taken away.
pub async fn send(http: &Client, token: &str, how: &Compose, html_body: &str, to: &[Address], cc: &[Address], bcc: &[Address], parts: Vec<Part>) -> Result<()> {
    let people = |mut item: Value| {
        item["ToRecipients"] = owa::mailboxes(to);
        item["CcRecipients"] = owa::mailboxes(cc);
        item["BccRecipients"] = owa::mailboxes(bcc);
        item
    };
    // an answer names its message with its current version (ChangeKey)
    let reference = match how {
        Compose::ReplyAll(id) | Compose::Reply(id) | Compose::Forward(id) => {
            let body = owa::call(http, token, "GetItem", json!({ "__type": "GetItemRequest:#Exchange", "ItemShape": item_shape(&[]), "ItemIds": [owa::item_ref(id)] }))
                .await
                .context("reading the message answered")?;
            owa::first(&body, "reading the message answered")?["Items"][0]["ItemId"].clone()
        }
        Compose::New(_) => Value::Null,
    };
    let answer = |kind: &str| {
        let mut r = reference.clone();
        r["__type"] = json!("ItemId:#Exchange");
        people(json!({ "__type": format!("{kind}:#Exchange"), "ReferenceItemId": r, "NewBodyContent": html(html_body) }))
    };
    let item = match how {
        Compose::ReplyAll(_) => answer("ReplyAllToItem"),
        Compose::Reply(_) => answer("ReplyToItem"),
        Compose::Forward(_) => answer("ForwardItem"),
        Compose::New(subject) => people(json!({ "__type": "Message:#Exchange", "Subject": subject, "Body": html(html_body) })),
    };
    let create = |disposition: &str| {
        json!({
            "__type": "CreateItemRequest:#Exchange",
            "Items": [item.clone()],
            "MessageDisposition": disposition,
            "SavedItemFolderId": owa::target("sentitems"),
        })
    };
    if parts.is_empty() {
        let body = owa::call(http, token, "CreateItem", create("SendAndSaveCopy")).await.context("sending the e-mail")?;
        owa::first(&body, "sending the e-mail")?;
        return Ok(());
    }
    let mut saved = create("SaveOnly");
    saved.as_object_mut().map(|o| o.remove("SavedItemFolderId"));
    let body = owa::call(http, token, "CreateItem", saved).await.context("writing the e-mail")?;
    let draft = owa::first(&body, "writing the e-mail")?["Items"][0]["ItemId"].clone();
    let draft_id = draft["Id"].as_str().context("writing the e-mail: no draft")?.to_string();
    let done = async {
        let mut change = draft["ChangeKey"].as_str().unwrap_or("").to_string();
        for p in parts {
            let mut a = json!({ "__type": "FileAttachment:#Exchange", "Name": p.name, "ContentType": p.content_type, "Content": base64::engine::general_purpose::STANDARD.encode(&p.bytes) });
            if let Some(cid) = p.inline {
                a["IsInline"] = json!(true);
                a["ContentId"] = json!(cid);
            }
            let body = owa::call(
                http,
                token,
                "CreateAttachment",
                json!({ "__type": "CreateAttachmentRequest:#Exchange", "ParentItemId": { "__type": "ItemId:#Exchange", "Id": draft_id, "ChangeKey": change }, "Attachments": [a] }),
            )
            .await
            .with_context(|| format!("attaching {}", p.name))?;
            let got = owa::first(&body, "attaching a file")?;
            if let Some(ck) = got["Attachments"][0]["AttachmentId"]["RootItemChangeKey"].as_str() {
                change = ck.to_string();
            }
        }
        // Outlook web sends a draft as a change with nothing changed
        let body = owa::call(
            http,
            token,
            "UpdateItem",
            json!({
                "__type": "UpdateItemRequest:#Exchange",
                "ItemChanges": [{ "__type": "ItemChange:#Exchange", "ItemId": { "__type": "ItemId:#Exchange", "Id": draft_id, "ChangeKey": change }, "Updates": [] }],
                "ConflictResolution": "AlwaysOverwrite",
                "MessageDisposition": "SendAndSaveCopy",
                "SavedItemFolderId": owa::target("sentitems"),
            }),
        )
        .await
        .context("sending the e-mail")?;
        owa::first(&body, "sending the e-mail")?;
        anyhow::Ok(())
    }
    .await;
    if done.is_err() {
        let _ = owa::call(
            http,
            token,
            "DeleteItem",
            json!({ "__type": "DeleteItemRequest:#Exchange", "ItemIds": [{ "__type": "ItemId:#Exchange", "Id": draft_id }], "DeleteType": "HardDelete" }),
        )
        .await;
    }
    done
}

/// The mailbox's room in Outlook: bytes used, the size past which it
/// stops sending and the one it warns at (0: not said), and each folder's
/// (name, bytes, messages), biggest first.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Storage {
    pub used: u64,
    pub quota: u64,
    pub warn: u64,
    pub folders: Vec<(String, u64, u64)>,
}

/// [`Storage`]: the folders' sizes are their PR_MESSAGE_SIZE_EXTENDED
/// (0x0E08), the quota is in Outlook web's session settings.
pub async fn storage(http: &Client, token: &str) -> Result<Storage> {
    let props = vec![owa::prop("folder:DisplayName"), owa::prop("folder:TotalCount"), json!({ "__type": "ExtendedPropertyUri:#Exchange", "PropertyTag": "0x0e08", "PropertyType": "Long" })];
    let (found, config) = tokio::join!(
        owa::call(
            http,
            token,
            "FindFolder",
            json!({
                "__type": "FindFolderRequest:#Exchange",
                "FolderShape": { "__type": "FolderResponseShape:#Exchange", "BaseShape": "IdOnly", "AdditionalProperties": props },
                "Paging": owa::page(0, 10000),
                "ParentFolderIds": [owa::folder_ref("msgfolderroot")],
                "Traversal": "Deep",
            }),
        ),
        owa::ask(http, token, "GetOwaUserConfiguration", json!({})),
    );
    let found = found.context("reading the folders' sizes")?;
    let all = owa::first(&found, "reading the folders' sizes")?["RootFolder"]["Folders"].as_array().cloned().unwrap_or_default();
    let mut folders: Vec<(String, u64, u64)> = all.iter().filter_map(|v| Some((v["DisplayName"].as_str()?.to_string(), size_of(v)?, v["TotalCount"].as_u64().unwrap_or(0)))).filter(|f| f.1 > 0).collect();
    folders.sort_by(|a, b| b.1.cmp(&a.1));
    let session = config.as_ref().map(|c| &c["SessionSettings"]).unwrap_or(&Value::Null);
    let n = |k: &str| session[k].as_u64().or_else(|| session[k].as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
    let used = match n("QuotaUsed") {
        0 => folders.iter().map(|f| f.1).sum(),
        u => u,
    };
    Ok(Storage { used, quota: n("QuotaSend"), warn: n("QuotaWarning"), folders })
}

/// A folder's PR_MESSAGE_SIZE_EXTENDED, as FindFolder gives it.
fn size_of(v: &Value) -> Option<u64> {
    // the tag comes back as "0xe08" (no leading zero)
    let tag = |p: &Value| p["ExtendedFieldURI"]["PropertyTag"].as_str().and_then(|t| u32::from_str_radix(t.trim_start_matches("0x").trim_start_matches("0X"), 16).ok());
    v["ExtendedProperty"].as_array()?.iter().find(|p| tag(p) == Some(0x0e08))?["Value"].as_str()?.parse().ok()
}

/// A message's Internet headers (Outlook's "View ▸ Message details"):
/// (name, value) in the order they came, the route it took included. Read
/// from the top of its MIME, where they are whole.
pub async fn headers(http: &Client, token: &str, id: &str) -> Result<Vec<(String, String)>> {
    Ok(header_lines(&mime(http, token, id).await?))
}

/// The header block of a MIME message: up to the first empty line, a
/// line starting with a space or tab going on the one before.
fn header_lines(mime: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(mime);
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.split('\n').map(|l| l.trim_end_matches('\r')) {
        if line.is_empty() {
            break;
        }
        if line.starts_with([' ', '\t']) {
            if let Some((_, v)) = out.last_mut() {
                v.push(' ');
                v.push_str(line.trim());
            }
        } else if let Some((n, v)) = line.split_once(':') {
            out.push((n.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

/// The message as a file (Outlook's "Download ▸ as .eml"): its MIME
/// bytes, as the server keeps them.
pub async fn mime(http: &Client, token: &str, id: &str) -> Result<Vec<u8>> {
    let mut shape = item_shape(&[]);
    shape["IncludeMimeContent"] = json!(true);
    let body = owa::call(http, token, "GetItem", json!({ "__type": "GetItemRequest:#Exchange", "ItemShape": shape, "ItemIds": [owa::item_ref(id)] }))
        .await
        .context("reading the message as a file")?;
    let item = &owa::first(&body, "reading the message as a file")?["Items"][0];
    let b64 = item["MimeContent"]["Value"].as_str().or_else(|| item["MimeContent"].as_str()).context("the message as a file: Outlook sent none")?;
    base64::engine::general_purpose::STANDARD.decode(b64).context("the message as a file")
}

/// Renames one of your folders, as Outlook web's "Rename folder" (its own
/// folders, Inbox and the like, keep their names: Outlook refuses).
pub async fn rename_folder(http: &Client, token: &str, id: &str, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        bail!("a folder needs a name");
    }
    if WELL_KNOWN.contains(&id) {
        bail!("Outlook's own folders keep their names");
    }
    let body = owa::call(
        http,
        token,
        "UpdateFolder",
        json!({
            "__type": "UpdateFolderRequest:#Exchange",
            "FolderChanges": [{
                "__type": "FolderChange:#Exchange",
                "FolderId": owa::folder_ref(id),
                "Updates": [{
                    "__type": "SetFolderField:#Exchange",
                    "Path": owa::prop("folder:DisplayName"),
                    "Folder": { "__type": "Folder:#Exchange", "DisplayName": name },
                }],
            }],
        }),
    )
    .await
    .context("renaming the folder")?;
    owa::first(&body, "renaming the folder")?;
    Ok(())
}

/// Marks messages read (only you see it; Outlook shows it too).
pub async fn mark_read(http: &Client, token: &str, ids: &[String]) -> Result<()> {
    act(http, token, ids, &Act::Read(true)).await
}

/// What can be done to mail, as Outlook does it.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Read(bool),
    Flag(bool),
    /// To a folder, by id or Outlook's name for it ("archive").
    Move(String),
    /// To Deleted Items, as Outlook's delete.
    Delete,
    /// Flagged, with Outlook's reminder at that time (it rings in Outlook
    /// too); due that day.
    Remind(DateTime<Utc>),
    /// Your reaction, one of `REACTIONS` (it replaces yours); "" takes it off.
    React(String),
    /// Outlook's "Mark complete": the flag done, its reminder gone.
    Complete,
    /// The reminder gone, the flag kept.
    NoReminder,
}

/// Does `what` to each message, fifty to a request.
pub async fn act(http: &Client, token: &str, ids: &[String], what: &Act) -> Result<()> {
    for chunk in ids.chunks(50) {
        let items: Vec<Value> = chunk.iter().map(|id| owa::item_ref(id)).collect();
        let set_all = |fields: &[(&str, Value)]| {
            let updates: Vec<Value> = fields
                .iter()
                .map(|(field, value)| {
                    let mut item = json!({ "__type": "Message:#Exchange" });
                    item[*field] = value.clone();
                    json!({ "__type": "SetItemField:#Exchange", "Path": owa::prop(field), "Item": item })
                })
                .collect();
            json!({
                "__type": "UpdateItemRequest:#Exchange",
                "ItemChanges": items.iter().map(|i| json!({ "__type": "ItemChange:#Exchange", "ItemId": i, "Updates": updates })).collect::<Vec<_>>(),
                "ConflictResolution": "AlwaysOverwrite",
                "MessageDisposition": "SaveOnly",
                "SuppressReadReceipts": true,
                // a meeting's invitation or answer: changed here only, never
                // sent again (else ErrorSentMeetingRequestUpdate)
                "SendMeetingInvitationsOrCancellations": "SendToNone",
            })
        };
        let move_to = |to: &str| json!({ "__type": "MoveItemRequest:#Exchange", "ItemIds": items, "ToFolderId": owa::target(to), "ReturnNewItemIds": false });
        let flag = |on: bool| json!({ "__type": "FlagType:#Exchange", "FlagStatus": if on { "Flagged" } else { "NotFlagged" } });
        let (action, req) = match what {
            Act::Read(r) => ("UpdateItem", set_all(&[("IsRead", json!(r))])),
            Act::Flag(true) => ("UpdateItem", set_all(&[("Flag", flag(true))])),
            // its reminder goes with the flag, as in Outlook
            Act::Flag(false) => ("UpdateItem", set_all(&[("Flag", flag(false)), ("ReminderIsSet", json!(false))])),
            Act::Remind(at) => {
                // due on that day, here
                let day = at.with_timezone(&chrono::Local).date_naive().and_hms_opt(0, 0, 0).and_then(|d| d.and_local_timezone(chrono::Local).single()).map(|d| d.to_rfc3339());
                let mut f = flag(true);
                if let Some(day) = day {
                    f["StartDate"] = json!(day);
                    f["DueDate"] = json!(day);
                }
                ("UpdateItem", set_all(&[("Flag", f), ("ReminderIsSet", json!(true)), ("ReminderDueBy", json!(at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)))]))
            }
            Act::Complete => ("UpdateItem", set_all(&[("Flag", json!({ "__type": "FlagType:#Exchange", "FlagStatus": "Complete" })), ("ReminderIsSet", json!(false))])),
            Act::NoReminder => ("UpdateItem", set_all(&[("ReminderIsSet", json!(false))])),
            Act::Move(to) => ("MoveItem", move_to(to)),
            Act::Delete => ("MoveItem", move_to("deleteditems")),
            Act::React(kind) => {
                if !kind.is_empty() && !REACTIONS.contains(&kind.as_str()) {
                    bail!("Outlook has no reaction {kind}");
                }
                ("ReactToItem", json!({ "__type": "ReactToItemRequest:#Exchange", "ItemIds": items, "ReactionType": kind }))
            }
        };
        let body = owa::call(http, token, action, req).await.context("changing mail")?;
        owa::answers(&body, "changing mail")?;
    }
    Ok(())
}

/// Outlook's "Ignore": the conversation (`conversation`, as `Mail`'s) and
/// whatever comes to it later go to Deleted Items; `false` stops that.
pub async fn ignore(http: &Client, token: &str, conversation: &str, on: bool) -> Result<()> {
    let req = json!({
        "__type": "ApplyConversationActionRequest:#Exchange",
        "ConversationActions": [{
            "__type": "ConversationAction:#Exchange",
            "Action": "AlwaysDelete",
            "ConversationId": { "__type": "ItemId:#Exchange", "Id": owa_id(conversation) },
            "EnableAlwaysDelete": on,
            "ProcessRightAway": true,
        }],
    });
    let body = owa::call(http, token, "ApplyConversationAction", req).await.context("ignoring the conversation")?;
    owa::answers(&body, "ignoring the conversation")?;
    Ok(())
}

/// The ids in a folder of the messages whose `field` is `value`, the
/// newest first, at most `cap`.
async fn ids_where(http: &Client, token: &str, folder: &str, field: &str, value: &str, cap: usize) -> Result<Vec<String>> {
    let restriction = json!({
        "__type": "RestrictionType:#Exchange",
        "Item": { "__type": "IsEqualTo:#Exchange", "Item": owa::prop(field), "FieldURIOrConstant": { "__type": "FieldURIOrConstantType:#Exchange", "Item": { "__type": "Constant:#Exchange", "Value": value } } },
    });
    let mut out = Vec::new();
    while out.len() < cap {
        let body = owa::call(
            http,
            token,
            "FindItem",
            json!({
                "__type": "FindItemRequest:#Exchange",
                "ItemShape": item_shape(&[]),
                "ParentFolderIds": [owa::folder_ref(folder)],
                "Traversal": "Shallow",
                "Paging": owa::page(out.len(), 200),
                "Restriction": restriction,
                "SortOrder": [{ "__type": "SortResults:#Exchange", "Order": "Descending", "Path": owa::prop("DateTimeReceived") }],
            }),
        )
        .await?;
        let page = owa::first(&body, "reading mail")?["RootFolder"]["Items"].as_array().cloned().unwrap_or_default();
        out.extend(page.iter().filter_map(|v| v["ItemId"]["Id"].as_str().map(graph_id)));
        if page.len() < 200 {
            break;
        }
    }
    out.truncate(cap);
    Ok(out)
}

/// The ids of a thread's messages in one folder (what Outlook moves when
/// you move a conversation there).
pub async fn ids_in(http: &Client, token: &str, folder: &str, conversation: &str) -> Result<Vec<String>> {
    ids_where(http, token, folder, "ConversationId", &owa_id(conversation), 500).await
}

/// The ids of a folder's unread messages (at most `cap`), the newest first.
pub async fn unread_in(http: &Client, token: &str, folder: &str, cap: usize) -> Result<Vec<String>> {
    ids_where(http, token, folder, "IsRead", "false", cap).await
}

fn urlencode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

// ---- Outlook web's notification channel -------------------------------

/// What the channel says.
#[derive(Debug, Clone, PartialEq)]
pub enum MailPush {
    /// connected and subscribed
    Up,
    /// lost; it reconnects by itself
    Down(String),
    /// a message of the inbox came or changed (the same one can come a few
    /// times as the server fills it in)
    Row(Mail),
    /// a folder's counts changed: (folder id, unread)
    Folder(String, u32),
}

/// Outlook web's folder ids are Graph's in standard base64.
pub fn owa_id(graph_id: &str) -> String {
    graph_id.replace('-', "+").replace('_', "/")
}

/// Back to Graph's (URL-safe) form.
pub fn graph_id(owa: &str) -> String {
    owa.replace('+', "-").replace('/', "_")
}

/// The records of a stream's `data:` line ({"type":1,"target":"syncMessage",
/// "arguments":[[…]]}, each ended by \x1e) as pushes.
pub fn parse_records(line: &str) -> Vec<MailPush> {
    let mut out = Vec::new();
    let mut de = serde_json::Deserializer::from_str(line.trim_start_matches("data:").trim()).into_iter::<Value>();
    while let Some(Ok(rec)) = de.next() {
        if rec["target"] != "syncMessage" {
            continue;
        }
        for n in rec["arguments"][0].as_array().into_iter().flatten() {
            if n["id"] == "HierarchyNotification" {
                if let Some(f) = n["folderId"].as_str() {
                    out.push(MailPush::Folder(graph_id(f), n["unreadCount"].as_u64().unwrap_or(0) as u32));
                }
            } else if let Some(item) = n.get("Item") {
                if let Some(m) = owa_mail(item) {
                    out.push(MailPush::Row(m));
                }
            }
        }
    }
    out
}

/// A row of the channel (EWS-shaped JSON) as a [`Mail`].
fn owa_mail(v: &Value) -> Option<Mail> {
    Mail::from_owa(v)
}

pub(crate) fn new_uuid() -> String {
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

fn claims(token: &str) -> Result<Value> {
    let body = token.split('.').nth(1).context("an odd token")?;
    Ok(serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(body.trim_end_matches('='))?)?)
}

/// Your address, from a token's claims (Graph's or Outlook's).
pub fn address(token: &str) -> Option<String> {
    let c = claims(token).ok()?;
    c["upn"].as_str().or(c["unique_name"].as_str()).or(c["preferred_username"].as_str()).map(str::to_lowercase)
}

/// The mailbox the channel lives in, from the Outlook token's claims.
pub(crate) fn anchor(token: &str) -> Result<String> {
    let c = claims(token)?;
    match (c["puid"].as_str(), c["tid"].as_str()) {
        (Some(p), Some(t)) => Ok(format!("PUID:{p}@{t}")),
        _ => bail!("the Outlook token names no mailbox"),
    }
}

/// Which of your signatures: Outlook keeps one for new mail, one for answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    New,
    Reply,
}

/// A signature of yours: its name in Outlook and its HTML.
#[derive(Clone, Debug)]
pub struct Signature {
    pub name: String,
    pub html: String,
}

const CLOUD_SETTINGS: [&str; 2] = ["https://outlook.cloud.microsoft/ows/v1/OutlookCloudSettings", "https://outlook.office.com/ows/v1/OutlookCloudSettings"];

/// Your Outlook signature for new mail or for answers, as Outlook keeps it
/// in the cloud (its "roaming" signatures): which one is the default, then
/// its HTML. Not a public API (Graph has none for this): Outlook web's own
/// settings service. `token`: Outlook's. None when you set none.
pub async fn signature(http: &Client, token: &str, kind: Sign) -> Result<Option<Signature>> {
    let anchor = anchor(token)?;
    let ask = |base: &str, path: &str, name: &str, large: bool| {
        let mut url = url::Url::parse(&format!("{base}{path}")).expect("a fixed url");
        url.query_pairs_mut().append_pair("settingname", name);
        let mut req = http.get(url).bearer_auth(token).header("X-AnchorMailbox", &anchor).header("Accept", "application/json");
        if large {
            req = req.header("x-islargesetting", "true");
        }
        req
    };
    let key = match kind {
        Sign::New => "roaming_new_signature",
        Sign::Reply => "roaming_reply_signature",
    };
    let find = |v: &Value, k: &str| {
        v.as_array().into_iter().flatten().find(|s| s["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(k))).and_then(|s| s["value"].as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
    };
    let mut last = None;
    for base in CLOUD_SETTINGS {
        let resp = match ask(base, "/settings/", &format!("signaturehtml,{key}"), false).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                last = Some(anyhow::anyhow!("reading your signature: {} {}", r.status(), r.text().await.unwrap_or_default().chars().take(200).collect::<String>()));
                continue;
            }
            Err(e) => {
                last = Some(e.into());
                continue;
            }
        };
        let defaults: Value = resp.json().await?;
        let Some(name) = find(&defaults, key) else {
            // only the old, single one (OWA's own), if any
            return Ok(find(&defaults, "signaturehtml").map(|html| Signature { name: String::new(), html }));
        };
        let all: Value = ask(base, "/settings/account", &name, true).send().await?.error_for_status()?.json().await?;
        let html = all.as_array().into_iter().flatten().find(|s| s["secondaryKey"].as_str() == Some("htm")).and_then(|s| s["value"].as_str()).map(str::to_string);
        return Ok(html.map(|html| Signature { name, html }));
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("reading your signature")))
}

/// Your signature, read once in a while (every answer would ask again).
static SIGNATURES: std::sync::Mutex<Vec<(Sign, std::time::Instant, Option<Signature>)>> = std::sync::Mutex::new(Vec::new());

/// `signature`, kept ten minutes.
pub async fn signature_kept(http: &Client, token: &str, kind: Sign) -> Result<Option<Signature>> {
    let fresh = |(k, at, _): &(Sign, std::time::Instant, Option<Signature>)| *k == kind && at.elapsed() < Duration::from_secs(600);
    if let Some((_, _, s)) = SIGNATURES.lock().ok().and_then(|l| l.iter().find(|e| fresh(e)).cloned()) {
        return Ok(s);
    }
    let s = signature(http, token, kind).await?;
    if let Ok(mut l) = SIGNATURES.lock() {
        l.retain(|(k, ..)| *k != kind);
        l.push((kind, std::time::Instant::now(), s.clone()));
    }
    Ok(s)
}

/// Our words with your signature under them, as Outlook puts it (its
/// "Signature" block, which Outlook knows again as yours). Its pictures,
/// written into it (data:), go as the message's inline pictures, as
/// Outlook sends them: mail readers (Gmail) show no data: pictures.
pub fn signed(html: &str, sig: &Signature, parts: &mut Vec<Part>) -> String {
    let mut body = String::new();
    let mut rest = sig.html.as_str();
    let mut n = 0;
    while let Some(at) = rest.find("src=\"data:") {
        body.push_str(&rest[..at]);
        let after = &rest[at + 4..];
        let end = after[1..].find('"').map(|e| e + 1).unwrap_or(after.len());
        let uri = &after[1..end];
        let picture = uri.split_once(";base64,").and_then(|(head, data)| {
            let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?;
            Some((head.trim_start_matches("data:").to_string(), bytes))
        });
        match picture {
            Some((content_type, bytes)) => {
                n += 1;
                let cid = format!("signature-{n}");
                let ext = content_type.rsplit('/').next().unwrap_or("png");
                parts.push(Part { name: format!("signature-{n}.{ext}"), content_type, bytes, inline: Some(cid.clone()) });
                body.push_str(&format!("src=\"cid:{cid}\""));
            }
            None => body.push_str(&rest[at..at + 4 + end + 1]),
        }
        rest = &after[(end + 1).min(after.len())..];
    }
    body.push_str(rest);
    let name = crate::html::escape(&sig.name);
    format!("{html}<div id=\"Signature\" data-signature-name=\"{name}\"><div><br></div>{body}</div>")
}

/// Our words signed as Outlook would sign them: your signature for new
/// mail, or for answers (forwards too, as Outlook does). Without one, or
/// when it can't be read, the words alone (told on stderr). `outlook`:
/// Outlook's token.
pub async fn sign_into(http: &Client, outlook: &str, html: &str, how: &Compose, parts: &mut Vec<Part>) -> String {
    let kind = if matches!(how, Compose::New(_)) { Sign::New } else { Sign::Reply };
    match signature_kept(http, outlook, kind).await {
        Ok(Some(sig)) => signed(html, &sig, parts),
        Ok(None) => html.to_string(),
        Err(e) => {
            eprintln!("mail: no signature ({e:#})");
            html.to_string()
        }
    }
}

/// The cookies Outlook sets on the way: they keep every request of a
/// channel on the server that holds it (without them the channel is up
/// and subscribed, and nothing ever comes).
#[derive(Default)]
struct Jar(std::sync::Mutex<Vec<(String, String)>>);

impl Jar {
    async fn send(&self, req: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let cookie = self.0.lock().map(|j| j.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")).unwrap_or_default();
        let req = if cookie.is_empty() { req } else { req.header("Cookie", cookie) };
        let resp = req.send().await?.error_for_status()?;
        if let Ok(mut j) = self.0.lock() {
            for h in resp.headers().get_all("set-cookie") {
                let Some((k, v)) = h.to_str().ok().and_then(|c| c.split(';').next()).and_then(|kv| kv.split_once('=')) else { continue };
                let (k, v) = (k.trim().to_string(), v.trim().to_string());
                j.retain(|(x, _)| *x != k);
                j.push((k, v));
            }
        }
        Ok(resp)
    }
}

/// One connection: negotiate, stream, subscribe to the inbox's rows and
/// the folders' counts; sends what comes until it breaks.
async fn channel(http: &Client, token: &str, inbox: &str, tx: &tokio::sync::mpsc::UnboundedSender<MailPush>) -> Result<String> {
    let anchor = anchor(token)?;
    let cid = new_uuid();
    let jar = Jar::default();
    let post = |url: String, body: String| {
        // an empty body still says so (Outlook answers 411 otherwise)
        let len = body.len().to_string();
        http.post(url).bearer_auth(token).header("X-AnchorMailbox", &anchor).header("Content-Type", "text/plain;charset=UTF-8").header("Content-Length", len).body(body)
    };
    let neg: Value = jar.send(post(format!("{OWA}/notificationchannel/negotiate?cid={cid}&UA=0&negotiateVersion=1"), String::new())).await?.json().await?;
    let conn = neg["connectionToken"].as_str().or(neg["connectionId"].as_str()).context("no connection from Outlook")?;
    let url = format!("{OWA}/notificationchannel?cid={cid}&UA=0&id={}", urlencode(conn));
    let mut stream = jar.send(http.get(&url).bearer_auth(token).header("X-AnchorMailbox", &anchor).header("Accept", "text/event-stream")).await?;
    jar.send(post(url.clone(), "{\"protocol\":\"json\",\"version\":1}\u{1e}".into())).await?;
    let sub = |id: &str, params: Value| json!({ "__type": "SubscriptionData:#Exchange", "SubscriptionId": id, "Parameters": params });
    let mut row = json!({ "__type": "SubscriptionParameters:#Exchange", "NotificationType": "RowNotification", "FolderId": owa_id(inbox),
        "FocusedViewFilter": -1, "IsConversation": false, "Filter": "All", "ChannelId": cid, "ShapeName": "MailListItem",
        "SortBy": [{ "__type": "SortResults:#Exchange", "Order": "Descending", "Path": { "__type": "PropertyUri:#Exchange", "FieldURI": "ReceivedOrRenewTime" } }] });
    row["ChannelId"] = json!(cid);
    let body = json!({
        "request": { "__type": "NotificationSubscribeJsonRequest:#Exchange",
            "Header": { "__type": "JsonRequestHeaders:#Exchange", "RequestServerVersion": "V2018_01_08",
                "TimeZoneContext": { "__type": "TimeZoneContext:#Exchange", "TimeZoneDefinition": { "__type": "TimeZoneDefinitionType:#Exchange", "Id": "UTC" } } } },
        "subscriptionData": [
            sub("HierarchyNotification", json!({ "__type": "SubscriptionParameters:#Exchange", "NotificationType": "HierarchyNotification", "ChannelId": cid })),
            sub("ttuyrmsh-inbox", row),
        ]
    });
    let got: Value = jar
        .send(
            http.post(format!("{OWA}/service.svc?action=SubscribeToNotification&app=Mail&n=1"))
                .bearer_auth(token)
                .header("X-AnchorMailbox", &anchor)
                .header("Action", "SubscribeToNotification")
                .header("x-req-source", "Mail")
                .header("Prefer", IMMUTABLE)
                .json(&body),
        )
        .await?
        .json()
        .await?;
    let trace = std::env::var_os("TTUYRMSH_MAIL_TRACE").is_some();
    if trace {
        eprintln!("mail channel: subscribed {got}");
    }
    if !got.as_array().is_some_and(|a| a.iter().any(|s| s["SuccessfullyCreated"] == true)) {
        bail!("Outlook took no subscription");
    }
    let _ = tx.send(MailPush::Up);
    let mut ping = tokio::time::interval(Duration::from_secs(15));
    ping.tick().await;
    let mut buf = String::new();
    // TTUYRMSH_MAIL_TRACE: every line of the stream to stderr (real mail: keep it local)
    loop {
        tokio::select! {
            chunk = stream.chunk() => {
                let Some(bytes) = chunk? else { return Ok("the stream ended".into()) };
                buf.push_str(&String::from_utf8_lossy(&bytes));
                while let Some(end) = buf.find('\n') {
                    let line: String = buf.drain(..=end).collect();
                    if trace {
                        eprintln!("mail channel: {}", line.trim_end());
                    }
                    if line.starts_with("data:") {
                        for p in parse_records(&line) {
                            if tx.send(p).is_err() {
                                return Ok("closed".into());
                            }
                        }
                    }
                }
            }
            _ = ping.tick() => {
                jar.send(post(url.clone(), "{\"type\":6}\u{1e}".into())).await?;
            }
        }
    }
}

/// Keeps the channel up for as long as `tx` is open. `token` gives a fresh
/// Outlook token and the inbox's id each time it connects.
pub async fn keep_up<F, Fut>(http: Client, mut token: F, tx: tokio::sync::mpsc::UnboundedSender<MailPush>)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(String, String)>>,
{
    let mut backoff = Duration::from_secs(5);
    loop {
        let why = match token().await {
            Ok((t, inbox)) => match channel(&http, &t, &inbox, &tx).await {
                Ok(why) => why,
                Err(e) => format!("{e:#}"),
            },
            Err(e) => format!("{e:#}"),
        };
        if tx.send(MailPush::Down(why)).is_err() {
            return;
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(300));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folders_size_as_findfolder_gives_it() {
        let v = json!({ "ExtendedProperty": [{ "ExtendedFieldURI": { "PropertyTag": "0x10f4", "PropertyType": "Boolean" }, "Value": "true" }, { "ExtendedFieldURI": { "PropertyTag": "0xe08", "PropertyType": "Long" }, "Value": "2048" }] });
        assert_eq!(size_of(&v), Some(2048));
        assert_eq!(size_of(&json!({})), None);
    }

    #[test]
    fn headers_from_the_top_of_mime() {
        let h = header_lines(b"Received: from a\r\n\tby b; Mon\r\nSubject: Oi\r\n\r\nBody: not a header\r\n");
        assert_eq!(h, vec![("Received".into(), "from a by b; Mon".into()), ("Subject".into(), "Oi".into())]);
    }

    #[test]
    fn a_folder_is_all_read_only_when_outlook_says_so_or_has_no_more() {
        let page = |changes: Value| json!({ "SyncState": "s", "Changes": { "Changes": changes } });
        let read = json!([{ "ChangeType": "ReadFlagChange", "ItemId": { "Id": "A+B/C=" }, "IsRead": true }]);
        // more to come: Outlook leaves IncludesLastItemInRange out
        let more = changes_from(&page(read.clone()), "inbox");
        assert_eq!(more.read, [("A-B_C=".to_string(), true)]);
        assert!(!more.done);
        let mut last = page(read);
        last["IncludesLastItemInRange"] = json!(true);
        assert!(changes_from(&last, "inbox").done);
        // nothing changed: the end, said or not
        assert!(changes_from(&page(json!([])), "inbox").done);
    }

    #[test]
    fn a_thread_with_the_history_it_quotes_once() {
        let at = |h: u32, m: u32| history::when(&format!("15/12/2026 {h}:{m:02}")).unwrap();
        let addr = |n: &str| Address { name: n.into(), email: format!("{}@x.com", n.to_lowercase()) };
        let head = |who: &str, h: u32, m: u32| format!("<hr><b>De:</b> {who} &lt;{}@x.com&gt;<br><b>Enviado:</b> 15/12/2026 {h}:{m:02}<br><b>Para:</b> Ana<br><b>Assunto:</b> RE: x<br>", who.to_lowercase());
        // you came in at Bia's answer: Caio's first message only quoted, in both
        let bia = Mail { id: "B".into(), from: addr("Bia"), received: at(10, 0) + chrono::Duration::seconds(20), html: "<p>Topo.</p>".into(), full: format!("<p>Topo.</p>{}<p>Vamos?</p>", head("Caio", 9, 0)), ..Default::default() };
        let ana = Mail {
            id: "A".into(),
            from: addr("Ana"),
            received: at(11, 0),
            html: "<p>Eu também.</p>".into(),
            full: format!("<p>Eu também.</p>{}<p>Topo.</p>{}<p>Vamos?</p>", head("Bia", 10, 0), head("Caio", 9, 0)),
            ..Default::default()
        };
        let got = with_history(vec![bia, ana]);
        let who: Vec<(&str, &str)> = got.iter().map(|m| (m.from.name.as_str(), m.id.as_str())).collect();
        assert_eq!(who, [("Caio", "B#q0"), ("Bia", "B"), ("Ana", "A")]);
        assert!(got[0].html.contains("Vamos?") && got[0].received == at(9, 0));
        assert_eq!(got[1].html, "<p>Topo.</p>");
    }

    #[test]
    fn the_signature_goes_under_our_words_its_pictures_inline() {
        let sig = Signature { name: "Mia & co".into(), html: r#"<p>Mia Prado</p><img src="data:image/png;base64,iVBORw0K" width="80"><img src="https://example.com/x.png">"#.into() };
        let mut parts = Vec::new();
        let out = signed("<p>Oi!</p>", &sig, &mut parts);
        assert_eq!(out, r#"<p>Oi!</p><div id="Signature" data-signature-name="Mia &amp; co"><div><br></div><p>Mia Prado</p><img src="cid:signature-1" width="80"><img src="https://example.com/x.png"></div>"#);
        assert_eq!(parts.len(), 1);
        assert_eq!((parts[0].name.as_str(), parts[0].content_type.as_str(), parts[0].inline.as_deref()), ("signature-1.png", "image/png", Some("signature-1")));
        assert_eq!(&parts[0].bytes[..4], b"\x89PNG");
    }

    #[test]
    fn a_message_as_outlook_web_has_it() {
        let v = json!({
            "ItemId": { "Id": "AA+b/c=" }, "ConversationId": { "Id": "CC/d=" }, "Subject": "Oi",
            "From": { "Mailbox": { "Name": "Ana", "EmailAddress": "ana@example.com" } },
            "DisplayTo": "Bia Rocha; Caio Lima", "DateTimeReceived": "2026-12-21T10:00:00Z", "IsRead": false,
            "InferenceClassification": "Other", "Importance": "High", "Flag": { "FlagStatus": "Flagged" },
            "UniqueBody": { "BodyType": "HTML", "Value": "<p>Só isto</p>" }, "Body": { "BodyType": "HTML", "Value": "<p>Só isto</p><img src=\"cid:logo@x\"><hr>De: Bia" },
            "Reactions": [{ "ReactionType": "heart", "Count": 2, "Reactors": [
                { "ReactorEmail": { "Name": "Bia Rocha", "EmailAddress": "bia@example.com" }, "ReactionTime": "2026-01-02T10:00:00Z", "SkinTone": 0 },
                { "ReactorEmail": { "Name": "", "EmailAddress": "caio@example.com" }, "ReactionTime": "2026-01-02T10:01:00Z", "SkinTone": 0 },
            ] }],
            "OwnerReactionType": "",
            "Attachments": [
                { "__type": "FileAttachment:#Exchange", "AttachmentId": { "Id": "A1" }, "Name": "logo.png", "ContentType": "image/png", "IsInline": true, "ContentId": "<logo@x>", "Size": 10 },
                { "__type": "FileAttachment:#Exchange", "AttachmentId": { "Id": "A2" }, "Name": "plano.pdf", "ContentType": "application/pdf", "IsInline": false, "Size": 2048 },
                { "__type": "ItemAttachment:#Exchange", "AttachmentId": { "Id": "A3" }, "Name": "Re: visita" },
            ],
        });
        let m = Mail::from_owa(&v).unwrap();
        assert_eq!((m.id.as_str(), m.conversation.as_str()), ("AA-b_c=", "CC_d="));
        assert_eq!(m.to.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Bia Rocha", "Caio Lima"]);
        assert!(!m.read && !m.focused && m.important && m.flagged);
        assert_eq!(m.html, "<p>Só isto</p>");
        assert!(m.full.contains("De: Bia"));
        let shown: Vec<_> = m.shown_files().iter().map(|f| f.name.as_str()).collect();
        assert_eq!(shown, ["plano.pdf", "Re: visita.eml"]);
        assert_eq!(m.reactions.len(), 1);
        assert_eq!((m.reactions[0].kind.as_str(), m.reactions[0].people[1].name.as_str()), ("heart", "caio@example.com"));
        assert_eq!(m.my_reaction, None);
        assert!(web_link("AA-b_c=").ends_with("?ItemID=AA%2Bb%2Fc%3D&exvsurl=1&viewmodel=ReadMessageItem"));
        assert_eq!((m.files[0].cid.as_str(), m.files[1].size, m.files[2].message), ("logo@x", 2048, true));
    }

    fn mail(id: &str, conv: &str, from: &str, subject: &str, at: i64) -> Mail {
        Mail {
            id: id.into(),
            conversation: conv.into(),
            subject: subject.into(),
            from: Address { name: from.split('@').next().unwrap().into(), email: from.into() },
            received: DateTime::from_timestamp(at, 0).unwrap(),
            read: true,
            ..Mail::default()
        }
    }

    #[test]
    fn a_meeting_mail_says_when_and_what_changed() {
        let item = |class: &str, more: Value| {
            let mut v = json!({
                "ItemId": { "Id": "A" }, "ConversationId": { "Id": "C" }, "Subject": "Refino", "DateTimeReceived": "2027-01-02T10:00:00Z",
                "ItemClass": format!("IPM.Schedule.Meeting.{class}"), "Start": "2027-01-07T18:00:00Z", "End": "2027-01-07T19:00:00Z",
                "Location": { "DisplayName": "Sala 3" }, "CalendarItemType": "Single", "UID": "u1",
            });
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            Mail::from_owa(&v).unwrap()
        };
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let m = item("Request", json!({ "MeetingRequestType": "FullUpdate", "ChangeHighlights": { "HasStartTimeChanged": true, "Start": "2027-01-06T17:00:00Z", "HasLocationChanged": true, "Location": "Sala 1", "HasBodyChanged": true } })).meeting.unwrap();
        assert_eq!((m.kind, m.start, m.location.as_str(), m.all_day), (MeetingKind::Update, at("2027-01-07T18:00:00Z"), "Sala 3", false));
        // the end it doesn't name stayed as it is
        assert_eq!(m.before, Some((at("2027-01-06T17:00:00Z"), at("2027-01-07T19:00:00Z"))));
        assert_eq!((m.before_location.as_deref(), m.text_changed), (Some("Sala 1"), true));
        // no place before; a "change" to the same hour is none
        let m = item("Request", json!({ "MeetingRequestType": "InformationalUpdate", "ChangeHighlights": { "HasStartTimeChanged": true, "Start": "2027-01-07T18:00:00Z", "HasLocationChanged": true } })).meeting.unwrap();
        assert_eq!((m.before, m.before_location.as_deref()), (None, Some("")));
        let m = item("Request", json!({ "MeetingRequestType": "NewMeetingRequest", "CalendarItemType": "RecurringMaster", "IsOutOfDate": true })).meeting.unwrap();
        assert_eq!((m.kind, m.series, m.occurrence, m.outdated), (MeetingKind::Invite, true, false, true));
        let m = item("Canceled", json!({ "RecurrenceId": "2027-01-07T18:00:00Z" })).meeting.unwrap();
        assert_eq!((m.kind, m.occurrence), (MeetingKind::Cancelled, true));
        for (class, kind) in [("Resp.Pos", MeetingKind::Accepted), ("Resp.Tent", MeetingKind::Tentative), ("Resp.Neg", MeetingKind::Declined)] {
            assert_eq!(item(class, json!({})).meeting.unwrap().kind, kind);
        }
        let m = item("Resp.Tent", json!({ "ProposedStart": "2027-01-08T18:00:00Z", "ProposedEnd": "2027-01-08T19:00:00Z" })).meeting.unwrap();
        assert_eq!(m.proposed, Some((at("2027-01-08T18:00:00Z"), at("2027-01-08T19:00:00Z"))));
        // an ordinary message, or one without its times: no card
        assert_eq!(item("Request", json!({ "ItemClass": "IPM.Note" })).meeting, None);
        assert_eq!(item("Request", json!({ "Start": null })).meeting, None);
    }

    #[test]
    fn a_whole_day_meeting_keeps_its_dates() {
        use chrono::{Local, TimeZone};
        let midnight = |d: u32| Local.with_ymd_and_hms(2027, 1, d, 0, 0, 0).unwrap().with_timezone(&Utc);
        assert_eq!(whole_days(midnight(7), midnight(9), false), Some((midnight(7), midnight(9))));
        assert_eq!(whole_days(midnight(7), midnight(7) + chrono::Duration::hours(1), false), None);
        assert_eq!(whole_days(midnight(7) + chrono::Duration::hours(1), midnight(8) + chrono::Duration::hours(1), false), None);
        // said to be one, in UTC: the same dates here
        let utc = |d: u32| Utc.with_ymd_and_hms(2027, 1, d, 0, 0, 0).unwrap();
        assert_eq!(whole_days(utc(7), utc(8), true), Some((midnight(7), midnight(8))));
    }

    #[test]
    fn an_update_without_its_changes_is_compared_to_the_one_before() {
        let at = |h: i64| DateTime::from_timestamp(1_800_000_000 + h * 3600, 0).unwrap();
        let of = |kind, uid: &str, h: i64, place: &str| {
            let meeting = Meeting { kind, start: at(h), end: at(h + 1), location: place.into(), uid: uid.into(), ..Meeting::default() };
            Mail { meeting: Some(meeting), ..mail("1", "a", "ana@c.com", "Refino", h) }
        };
        let mut got = vec![
            of(MeetingKind::Invite, "u1", 1, "Sala 1"),
            of(MeetingKind::Invite, "u2", 5, "Sala 9"),
            of(MeetingKind::Accepted, "u1", 7, "Sala 7"),
            of(MeetingKind::Update, "u1", 2, "Sala 1"),
            of(MeetingKind::Update, "u3", 3, "Sala 3"),
        ];
        with_changes(&mut got);
        let m = got[3].meeting.as_ref().unwrap();
        assert_eq!((m.before, m.before_location.as_deref()), (Some((at(1), at(2))), None));
        assert_eq!(got[4].meeting.as_ref().unwrap().before, None);
        // Outlook said what changed (the text alone): nothing is added
        let mut got = vec![of(MeetingKind::Invite, "u1", 1, "Sala 1"), of(MeetingKind::Update, "u1", 2, "Sala 1")];
        got[1].meeting.as_mut().unwrap().text_changed = true;
        with_changes(&mut got);
        assert_eq!(got[1].meeting.as_ref().unwrap().before, None);
    }

    #[test]
    fn subjects_lose_their_prefixes() {
        assert_eq!(plain_subject("RE: ENC: Orçamento"), "Orçamento");
        assert_eq!(plain_subject("Res:Fwd: [2]: x"), "[2]: x");
        assert_eq!(plain_subject("RE[2]: Plano"), "Plano");
        assert_eq!(plain_subject("Reunião: amanhã"), "Reunião: amanhã");
        assert_eq!(plain_subject("  "), "(no subject)");
    }

    #[test]
    fn threads_group_by_conversation_newest_first() {
        let ms = [
            mail("1", "a", "ana@c.com", "Plano", 100),
            mail("2", "b", "no-reply@x.com", "Seu código", 300),
            mail("3", "a", "me@c.com", "RE: Plano", 200),
            mail("4", "c", "loja@fora.com", "Ofertas", 50),
            mail("5", "d", "bia@c.com", "Pergunta", 40),
        ];
        let t = threads(&ms, "me@c.com");
        assert_eq!(t.iter().map(|t| t.conversation.as_str()).collect::<Vec<_>>(), ["b", "a", "c", "d"]);
        let a = &t[1];
        assert_eq!((a.count, a.subject.as_str(), a.last.id.as_str()), (2, "Plano", "3"));
        assert_eq!(a.people, [Address { name: "ana".into(), email: "ana@c.com".into() }]);
        // a reply, or a colleague: conversations; a machine or a shop: notices
        assert_eq!(t.iter().map(|t| t.notice).collect::<Vec<_>>(), [true, false, true, false]);
    }

    #[test]
    fn the_channel_says_a_row_and_a_folder() {
        let line = r#"data: {"type":1,"target":"syncMessage","arguments":[[{"id":"pg","mark":2,"data":"update","EventType":"0"}]]}{"type":1,"target":"syncMessage","arguments":[[{"folderId":"AA/B+C=","displayName":"Caixa de Entrada","unreadCount":2,"id":"HierarchyNotification","EventType":"RowModified"}]]}{"type":1,"target":"syncMessage","arguments":[[{"id":"ttuyrmsh-inbox","Item":{"From":{"Mailbox":{"Name":"Ana","EmailAddress":"ana@x.com"}},"ItemId":{"Id":"AAk/x+y="},"ParentFolderId":{"Id":"AA/B+C="},"ConversationId":{"Id":"AAQ/z="},"Subject":"Oi","DateTimeReceived":"2026-12-21T10:16:10-03:00","IsRead":false,"HasAttachments":false,"Preview":"Geralmente, você não recebe emails de ana@x.com. Saiba por que isso é importante\r\nTudo bem?","Importance":"Normal","Flag":{"FlagStatus":"NotFlagged"}}}]]}"#;
        let got = parse_records(line);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], MailPush::Folder("AA_B-C=".into(), 2));
        let MailPush::Row(m) = &got[1] else { panic!("{got:?}") };
        assert_eq!((m.id.as_str(), m.conversation.as_str(), m.folder.as_str()), ("AAk_x-y=", "AAQ_z=", "AA_B-C="));
        assert_eq!((m.from.name.as_str(), m.subject.as_str(), m.preview.as_str(), m.read), ("Ana", "Oi", "Tudo bem?", false));
        assert_eq!(m.received, DateTime::parse_from_rfc3339("2026-12-21T13:16:10Z").unwrap());
    }

    #[test]
    fn graph_mail_reads_its_fields() {
        let v = json!({ "id": "m1", "conversationId": "c1", "subject": "Oi", "from": { "emailAddress": { "name": "", "address": "ana@x.com" } },
            "toRecipients": [{ "emailAddress": { "name": "Bia", "address": "bia@x.com" } }], "receivedDateTime": "2026-12-21T13:14:02Z",
            "isRead": false, "inferenceClassification": "other", "uniqueBody": { "content": "<p>só isto</p>" }, "body": { "content": "tudo" },
            "flag": { "flagStatus": "flagged" }, "importance": "high" });
        let m = Mail::from_graph(&v).unwrap();
        assert_eq!(m.from.name, "ana@x.com");
        assert_eq!(m.to[0].name, "Bia");
        assert!(!m.read && !m.focused && m.flagged && m.important);
        assert_eq!(m.html, "<p>só isto</p>");
    }

    #[test]
    fn outlooks_first_contact_tip_goes() {
        let html = r#"<div><table><tr><td><table><tr><td>x</td></tr></table></td><td>Geralmente, você não recebe emails de a@b.c. <a href="https://aka.ms/LearnAboutSenderIdentification">Saiba por que isso é importante</a></td></tr></table><p>Oi!</p><table><tr><td>dados</td></tr></table></div>"#;
        assert_eq!(without_tip(html), "<div><p>Oi!</p><table><tr><td>dados</td></tr></table></div>");
        assert_eq!(without_tip("<p>a</p>"), "<p>a</p>");
        assert_eq!(without_tip_text("Geralmente, você não recebe emails de a@b.c. Saiba por que isso é importante\r\nOi!"), "Oi!");
        assert_eq!(without_tip_text("Oi!\nTudo?"), "Oi!\nTudo?");
    }

    #[test]
    fn ids_go_both_ways() {
        assert_eq!(owa_id("AA-b_c="), "AA+b/c=");
        assert_eq!(graph_id(&owa_id("AA-b_c=")), "AA-b_c=");
    }

    #[test]
    fn a_sensitivity_label_comes_out_of_the_words() {
        let a = r#"<html><head><style>p{margin:0}</style></head><body lang="PT-BR"><p align="Left" style="font-family:Calibri; font-size:10pt; color:#000000; margin:5pt">USO INTERNO<br></p><br><div><p>Bom dia, Ana</p></div></body></html>"#;
        let (label, rest) = sensitivity(a).unwrap();
        assert_eq!(label, "USO INTERNO");
        assert!(rest.contains("Bom dia") && !rest.contains("INTERNO") && rest.contains("<body lang=\"PT-BR\"><div>"));
        let b = r#"<body dir="ltr"><div><div style="font-family:Calibri; text-align:left; color:rgb(0,0,0); margin-left:5pt; font-size:10pt">Confidencial</div><br></div><p>Oi</p></body>"#;
        assert_eq!(sensitivity(b).unwrap().0, "Confidencial");
        // a 5pt margin around words is not a label
        assert!(sensitivity(r#"<body><p style="margin:5pt">Bom dia, Ana. Segue a planilha com os números de março e abril.</p></body>"#).is_none());
        assert!(sensitivity("<body><p>Oi</p></body>").is_none());
    }
}
