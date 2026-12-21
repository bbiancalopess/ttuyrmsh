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

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use chrono::{DateTime, Utc};
use rand::RngCore;
use reqwest::Client;
use serde_json::{json, Value};

const GRAPH: &str = "https://graph.microsoft.com/v1.0";
pub const OUTLOOK_RESOURCE: &str = "https://outlook.office.com";
const OWA: &str = "https://outlook.office.com/owa";
/// What a thread's list reads of a message.
const LIST: &str = "id,conversationId,subject,from,toRecipients,ccRecipients,receivedDateTime,isRead,hasAttachments,bodyPreview,inferenceClassification,parentFolderId,isDraft,importance,flag,categories";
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
}

impl Mail {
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

async fn get(http: &Client, token: &str, url: &str, what: &str) -> Result<Value> {
    let resp = crate::graph::send(http.get(url).bearer_auth(token).header("Prefer", IMMUTABLE)).await.with_context(|| what.to_string())?;
    let status = resp.status();
    let v: Value = resp.json().await.with_context(|| what.to_string())?;
    if !status.is_success() {
        bail!("{what}: {status} {}", v["error"]["message"].as_str().unwrap_or(""));
    }
    Ok(v)
}

fn folder_of(v: &Value, well_known: Option<&str>) -> Folder {
    Folder {
        id: v["id"].as_str().unwrap_or("").to_string(),
        name: v["displayName"].as_str().unwrap_or("").to_string(),
        well_known: well_known.map(str::to_string),
        unread: v["unreadItemCount"].as_u64().unwrap_or(0) as u32,
        total: v["totalItemCount"].as_u64().unwrap_or(0) as u32,
        depth: 0,
        parent: v["parentFolderId"].as_str().map(str::to_string),
    }
}

/// Outlook's own folders that hold no mail you file.
fn kept(v: &Value) -> bool {
    let name = v["displayName"].as_str().unwrap_or("");
    v["isHidden"].as_bool() != Some(true)
        && !matches!(name, "Outbox" | "Caixa de Saída" | "Conversation History" | "Histórico de Conversa" | "Histórico de Conversas" | "RSS Feeds" | "Feeds RSS" | "RSS Subscriptions" | "Assinaturas RSS" | "Sync Issues" | "Problemas de Sincronização")
}

/// The folders inside `parent`, and theirs, depth first, by name.
async fn children(http: &Client, token: &str, parent: &str, depth: u32) -> Vec<Folder> {
    let Ok(v) = get(http, token, &format!("{GRAPH}/me/mailFolders/{parent}/childFolders?$top=100"), "reading mail folders").await else { return Vec::new() };
    let mut kids: Vec<&Value> = v["value"].as_array().into_iter().flatten().filter(|v| kept(v)).collect();
    kids.sort_by_key(|v| v["displayName"].as_str().unwrap_or("").to_lowercase());
    let mut out = Vec::new();
    for k in kids {
        let mut f = folder_of(k, None);
        f.depth = depth;
        let id = f.id.clone();
        out.push(f);
        if depth < 3 && k["childFolderCount"].as_u64().unwrap_or(0) > 0 {
            out.extend(Box::pin(children(http, token, &id, depth + 1)).await);
        }
    }
    out
}

/// Your folders: the well-known ones in Outlook's order, then yours by
/// name; each followed by the folders inside it (Inbox › Alerts…).
pub async fn folders(http: &Client, token: &str) -> Result<Vec<Folder>> {
    // asked together, Graph now and then turns some away (too many at
    // once): asked again, or the inbox would pass for a folder of yours
    let known = futures_util::future::join_all(WELL_KNOWN.iter().map(|w| async move {
        for attempt in 0..4u64 {
            match get(http, token, &format!("{GRAPH}/me/mailFolders/{w}"), "reading a mail folder").await {
                Ok(v) => return Some((folder_of(&v, Some(w)), v["childFolderCount"].as_u64().unwrap_or(0))),
                // a folder this mailbox has not (404) stays out
                Err(e) if e.to_string().contains(" 404 ") => return None,
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(300 * (attempt + 1))).await,
            }
        }
        None
    }))
    .await;
    let all = get(http, token, &format!("{GRAPH}/me/mailFolders?$top=100"), "reading the mail folders").await?;
    let mut top: Vec<(Folder, u64)> = known.into_iter().flatten().collect();
    let mut mine: Vec<(Folder, u64)> = all["value"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| kept(v))
        .map(|v| (folder_of(v, None), v["childFolderCount"].as_u64().unwrap_or(0)))
        .filter(|(f, _)| !top.iter().any(|(k, _)| k.id == f.id))
        .collect();
    mine.sort_by_key(|(f, _)| f.name.to_lowercase());
    top.extend(mine);
    let kids = futures_util::future::join_all(top.iter().map(|(f, n)| async move { if *n > 0 { children(http, token, &f.id, 1).await } else { Vec::new() } })).await;
    let mut out = Vec::new();
    for ((f, _), k) in top.into_iter().zip(kids) {
        out.push(f);
        out.extend(k);
    }
    Ok(out)
}

/// A folder's messages, newest first: `top` of them after the `skip` newest
/// (without their bodies).
pub async fn messages(http: &Client, token: &str, folder: &str, top: usize, skip: usize) -> Result<Vec<Mail>> {
    let url = format!("{GRAPH}/me/mailFolders/{folder}/messages?$top={top}&$skip={skip}&$orderby=receivedDateTime%20desc&$select={LIST}");
    let v = get(http, token, &url, "reading the mail").await?;
    Ok(v["value"].as_array().into_iter().flatten().filter_map(Mail::from_graph).collect())
}

/// A folder's changes since its link (Graph's delta): messages new or
/// changed (their list fields), and the ids gone (deleted or moved away).
/// `next`: more of this round; `done`: the link for the next round.
#[derive(Default, Debug)]
pub struct Changes {
    pub changed: Vec<Value>,
    pub gone: Vec<String>,
    pub next: Option<String>,
    pub done: Option<String>,
}

/// Where a folder's changes start (everything in it, the first time).
pub fn changes_from(folder: &str) -> String {
    format!("{GRAPH}/me/mailFolders/{folder}/messages/delta?$select={LIST}")
}

/// One page of a folder's changes, from `link` (`changes_from`, or a
/// `next`/`done` of the last page).
pub async fn changes(http: &Client, token: &str, link: &str) -> Result<Changes> {
    let r = crate::graph::send(http.get(link).bearer_auth(token).header("Prefer", "odata.maxpagesize=100")).await?;
    let status = r.status();
    if !status.is_success() {
        let body = r.text().await.unwrap_or_default();
        return Err(anyhow!("reading a folder's changes: {status} {}", body.chars().take(300).collect::<String>()));
    }
    let v: Value = r.json().await?;
    let mut out = Changes { next: v["@odata.nextLink"].as_str().map(str::to_string), done: v["@odata.deltaLink"].as_str().map(str::to_string), ..Default::default() };
    for m in v["value"].as_array().into_iter().flatten() {
        if m.get("@removed").is_some() {
            if let Some(id) = m["id"].as_str() {
                out.gone.push(id.to_string());
            }
        } else {
            out.changed.push(m.clone());
        }
    }
    Ok(out)
}

/// The newest messages of a folder as Graph sends them (for the cache).
pub async fn newest_raw(http: &Client, token: &str, folder: &str, top: usize) -> Result<Vec<Value>> {
    let url = format!("{GRAPH}/me/mailFolders/{folder}/messages?$top={top}&$orderby=receivedDateTime%20desc&$select={LIST}");
    let v = get(http, token, &url, "reading the mail").await?;
    Ok(v["value"].as_array().cloned().unwrap_or_default())
}

/// Messages with these words anywhere (sender, subject, text,
/// attachments), in every folder, by relevance: Graph's search.
pub async fn search(http: &Client, token: &str, q: &str, top: usize) -> Result<Vec<Mail>> {
    let mut url = url::Url::parse(&format!("{GRAPH}/me/messages"))?;
    url.query_pairs_mut().append_pair("$search", &format!("\"{}\"", q.replace('"', ""))).append_pair("$top", &top.to_string()).append_pair("$select", LIST);
    let v = get(http, token, url.as_str(), "looking in the mail").await?;
    // Exchange keeps a copy of Teams' chats (sent by "19:…@thread.v2"):
    // those are the chats' own, not mail
    let chat_copy = |m: &Mail| m.from.name.starts_with("19:") || m.from.email.contains("@thread.") || m.from.email.contains("@unq.gbl.spaces");
    Ok(v["value"].as_array().into_iter().flatten().filter_map(Mail::from_graph).filter(|m| !m.draft && !chat_copy(m)).collect())
}

/// A thread's messages in every folder, oldest first, each with only what
/// it added to the one before.
pub async fn thread(http: &Client, token: &str, conversation: &str) -> Result<Vec<Mail>> {
    let filter = format!("conversationId eq '{}'", conversation.replace('\'', "''"));
    let mut url = url::Url::parse(&format!("{GRAPH}/me/messages"))?;
    url.query_pairs_mut().append_pair("$filter", &filter).append_pair("$select", &format!("{LIST},bccRecipients,uniqueBody,body")).append_pair("$top", "100");
    let v = get(http, token, url.as_str(), "reading a mail thread").await?;
    let mut out: Vec<Mail> = v["value"].as_array().into_iter().flatten().filter_map(Mail::from_graph).filter(|m| !m.draft).collect();
    out.sort_by(|a, b| a.received.cmp(&b.received));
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
    use base64::Engine;
    let v = get(http, token, &format!("{GRAPH}/me/messages/{}/attachments", urlencode(id)), "reading a mail's pictures").await?;
    Ok(v["value"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["isInline"].as_bool() == Some(true) || a["contentId"].is_string())
        .filter_map(|a| {
            let cid = a["contentId"].as_str()?.trim_matches(['<', '>']).to_string();
            let bytes = base64::engine::general_purpose::STANDARD.decode(a["contentBytes"].as_str()?).ok()?;
            Some((cid, a["contentType"].as_str().unwrap_or("image/png").to_string(), bytes))
        })
        .collect())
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
/// most first, people outside the company too (Graph's people).
pub async fn people(http: &Client, token: &str, q: &str) -> Result<Vec<Address>> {
    let mut url = url::Url::parse(&format!("{GRAPH}/me/people"))?;
    url.query_pairs_mut().append_pair("$search", &format!("\"{}\"", q.replace('"', ""))).append_pair("$top", "10").append_pair("$select", "displayName,scoredEmailAddresses");
    let v = get(http, token, url.as_str(), "looking for people").await?;
    Ok(v["value"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let email = p["scoredEmailAddresses"].as_array()?.first()?["address"].as_str()?.to_string();
            let name = p["displayName"].as_str().filter(|n| !n.is_empty()).unwrap_or(&email).to_string();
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

fn recipients(list: &[Address]) -> Value {
    json!(list.iter().map(|a| json!({ "emailAddress": { "name": a.name, "address": a.email } })).collect::<Vec<_>>())
}

/// `ours` at the top of a draft's body (Outlook's answer: a blank start,
/// then the message answered).
fn above(ours: &str, draft: &str) -> String {
    let lower = draft.to_ascii_lowercase();
    match lower.find("<body").and_then(|b| lower[b..].find('>').map(|e| b + e + 1)) {
        Some(at) => format!("{}{ours}{}", &draft[..at], &draft[at..]),
        None => format!("{ours}{draft}"),
    }
}

/// Writes and sends: Outlook's own draft of the answer or forward (with
/// the history below, as Outlook writes it), our words on top, the people
/// and files, then sent. A draft that could not go is taken away.
pub async fn send(http: &Client, token: &str, how: &Compose, html: &str, to: &[Address], cc: &[Address], bcc: &[Address], parts: Vec<Part>) -> Result<()> {
    use base64::Engine;
    let post = |url: String, body: Value| crate::graph::send(http.post(url).bearer_auth(token).header("Prefer", IMMUTABLE).json(&body));
    let start = match how {
        Compose::ReplyAll(id) => post(format!("{GRAPH}/me/messages/{}/createReplyAll", urlencode(id)), json!({})),
        Compose::Reply(id) => post(format!("{GRAPH}/me/messages/{}/createReply", urlencode(id)), json!({})),
        Compose::Forward(id) => post(format!("{GRAPH}/me/messages/{}/createForward", urlencode(id)), json!({})),
        Compose::New(subject) => post(format!("{GRAPH}/me/messages"), json!({ "subject": subject })),
    };
    let resp = start.await.context("writing the e-mail")?;
    let status = resp.status();
    let draft: Value = resp.json().await.context("writing the e-mail")?;
    if !status.is_success() {
        bail!("writing the e-mail: {status} {}", draft["error"]["message"].as_str().unwrap_or(""));
    }
    let draft_id = draft["id"].as_str().context("writing the e-mail: no draft")?.to_string();
    let at = format!("{GRAPH}/me/messages/{}", urlencode(&draft_id));
    let done = async {
        let body = above(html, draft["body"]["content"].as_str().unwrap_or(""));
        let resp = crate::graph::send(
            http.patch(&at)
                .bearer_auth(token)
                .header("Prefer", IMMUTABLE)
                .json(&json!({ "toRecipients": recipients(to), "ccRecipients": recipients(cc), "bccRecipients": recipients(bcc), "body": { "contentType": "HTML", "content": body } })),
        )
        .await?;
        if !resp.status().is_success() {
            bail!("writing the e-mail: {}", resp.status());
        }
        for p in parts {
            let mut a = json!({ "@odata.type": "#microsoft.graph.fileAttachment", "name": p.name, "contentType": p.content_type, "contentBytes": base64::engine::general_purpose::STANDARD.encode(&p.bytes) });
            if let Some(cid) = p.inline {
                a["isInline"] = json!(true);
                a["contentId"] = json!(cid);
            }
            let resp = post(format!("{at}/attachments"), a).await?;
            if !resp.status().is_success() {
                bail!("attaching {}: {}", p.name, resp.status());
            }
        }
        let resp = post(format!("{at}/send"), json!({})).await?;
        if !resp.status().is_success() {
            bail!("sending the e-mail: {}", resp.status());
        }
        anyhow::Ok(())
    }
    .await;
    if done.is_err() {
        let _ = crate::graph::send(http.delete(&at).bearer_auth(token)).await;
    }
    done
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
}

impl Act {
    fn request(&self, id: &str) -> Value {
        let url = format!("/me/messages/{}", urlencode(id));
        let headers = json!({ "Content-Type": "application/json", "Prefer": IMMUTABLE });
        match self {
            Act::Read(r) => json!({ "method": "PATCH", "url": url, "headers": headers, "body": { "isRead": r } }),
            Act::Flag(f) => json!({ "method": "PATCH", "url": url, "headers": headers, "body": { "flag": { "flagStatus": if *f { "flagged" } else { "notFlagged" } } } }),
            Act::Move(to) => json!({ "method": "POST", "url": format!("{url}/move"), "headers": headers, "body": { "destinationId": to } }),
            Act::Delete => json!({ "method": "POST", "url": format!("{url}/move"), "headers": headers, "body": { "destinationId": "deleteditems" } }),
        }
    }
}

/// Does `what` to each message, twenty to a request (Graph's batch).
pub async fn act(http: &Client, token: &str, ids: &[String], what: &Act) -> Result<()> {
    for chunk in ids.chunks(20) {
        let requests: Vec<Value> = chunk
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let mut r = what.request(id);
                r["id"] = json!(i.to_string());
                r
            })
            .collect();
        let resp = crate::graph::send(http.post(format!("{GRAPH}/$batch")).bearer_auth(token).json(&json!({ "requests": requests }))).await.context("changing mail")?;
        let status = resp.status();
        let v: Value = resp.json().await.context("changing mail")?;
        if !status.is_success() {
            bail!("changing mail: {status} {}", v["error"]["message"].as_str().unwrap_or(""));
        }
        if let Some(bad) = v["responses"].as_array().into_iter().flatten().find(|r| r["status"].as_u64().is_none_or(|s| s >= 300)) {
            bail!("changing mail: {} {}", bad["status"], bad["body"]["error"]["message"].as_str().unwrap_or(""));
        }
    }
    Ok(())
}

/// The ids of a thread's messages in one folder (what Outlook moves when
/// you move a conversation there).
pub async fn ids_in(http: &Client, token: &str, folder: &str, conversation: &str) -> Result<Vec<String>> {
    let filter = format!("conversationId eq '{}'", conversation.replace('\'', "''"));
    let mut url = url::Url::parse(&format!("{GRAPH}/me/mailFolders/{folder}/messages"))?;
    url.query_pairs_mut().append_pair("$filter", &filter).append_pair("$select", "id").append_pair("$top", "100");
    let v = get(http, token, url.as_str(), "reading a mail thread").await?;
    Ok(v["value"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_string)).collect())
}

/// The ids of a folder's unread messages (at most `cap`).
pub async fn unread_in(http: &Client, token: &str, folder: &str, cap: usize) -> Result<Vec<String>> {
    let mut url = format!("{GRAPH}/me/mailFolders/{folder}/messages?$filter=isRead%20eq%20false&$select=id&$top=100");
    let mut out = Vec::new();
    while out.len() < cap {
        let v = get(http, token, &url, "reading unread mail").await?;
        out.extend(v["value"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_string)));
        match v["@odata.nextLink"].as_str() {
            Some(next) => url = next.to_string(),
            None => break,
        }
    }
    out.truncate(cap);
    Ok(out)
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
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let addr = |k: &str| Address {
        name: v[k]["Mailbox"]["Name"].as_str().unwrap_or("").to_string(),
        email: v[k]["Mailbox"]["EmailAddress"].as_str().unwrap_or("").to_string(),
    };
    let received = DateTime::parse_from_rfc3339(v["DateTimeReceived"].as_str()?).ok()?.with_timezone(&Utc);
    // Outlook adds its own tip first ("Geralmente, você não recebe…")
    let preview = without_tip_text(&s("Preview"));
    Some(Mail {
        id: graph_id(v["ItemId"]["Id"].as_str()?),
        conversation: graph_id(v["ConversationId"]["Id"].as_str().unwrap_or("")),
        subject: s("Subject"),
        from: addr("From"),
        received,
        read: v["IsRead"].as_bool().unwrap_or(false),
        attachments: v["HasAttachments"].as_bool().unwrap_or(false),
        preview,
        focused: true,
        folder: graph_id(v["ParentFolderId"]["Id"].as_str().unwrap_or("")),
        draft: v["IsDraft"].as_bool().unwrap_or(false),
        important: v["Importance"] == "High",
        flagged: v["Flag"]["FlagStatus"] == "Flagged",
        ..Mail::default()
    })
}

fn uuid() -> String {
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
fn anchor(token: &str) -> Result<String> {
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
    let cid = uuid();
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
    fn our_words_go_on_top_of_outlooks_draft() {
        assert_eq!(above("<p>Oi</p>", "<html><head></head><BODY dir=\"ltr\"><div></div><hr>De: Ana</BODY></html>"), "<html><head></head><BODY dir=\"ltr\"><p>Oi</p><div></div><hr>De: Ana</BODY></html>");
        assert_eq!(above("<p>Oi</p>", "<div>x</div>"), "<p>Oi</p><div>x</div>");
    }

    #[test]
    fn acts_as_graph_requests() {
        assert_eq!(Act::Read(false).request("a/b")["body"]["isRead"], false);
        assert_eq!(Act::Read(false).request("a/b")["url"], "/me/messages/a%2Fb");
        assert_eq!(Act::Flag(true).request("x")["body"]["flag"]["flagStatus"], "flagged");
        let m = Act::Move("archive".into()).request("x");
        assert_eq!((m["method"].as_str(), m["url"].as_str(), m["body"]["destinationId"].as_str()), (Some("POST"), Some("/me/messages/x/move"), Some("archive")));
        assert_eq!(Act::Delete.request("x")["body"]["destinationId"], "deleteditems");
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
