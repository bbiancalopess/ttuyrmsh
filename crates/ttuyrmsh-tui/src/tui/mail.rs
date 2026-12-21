//! E-mail in the chat list, as the GUI has it: after the chats' sections,
//! each of your mail folders is a section by its own name, the rest of the
//! inbox "E-mails" (Sent, Drafts, Deleted, Scheduled are not; Archive and
//! Junk only when not empty). A thread opens in the conversation's place,
//! each message (and each one only quoted in another) a bubble; the message
//! box answers it, to all. Read again every minute.

use super::*;
use ttuyrmsh_core::mail::{self, Mail, Thread};

/// What the list holds of your mailbox.
#[derive(Default)]
pub(super) struct MailState {
    /// the folders shown as sections: (folder, its name here)
    pub(super) folders: Vec<(mail::Folder, String)>,
    /// each folder's newest threads, once read
    pub(super) threads: HashMap<String, Vec<Thread>>,
    loading: HashSet<String>,
    /// your address
    me: String,
    /// the open thread's messages (`open` is "mail:<conversation>")
    held: Vec<Mail>,
    last: Option<std::time::Instant>,
    asked: bool,
}

pub(super) const MAIL_PREFIX: &str = "mail:";
const SKIP: [&str; 4] = ["sentitems", "drafts", "deleteditems", "scheduled"];
const IF_ANY: [&str; 2] = ["archive", "junkemail"];
const SKIP_NAMES: [&str; 20] = [
    "Adiado", "Scheduled", "Anotações", "Notes", "Notas", "Pastas de Pesquisa", "Search Folders", "Itens Enviados", "Sent Items",
    "Elementos enviados", "Rascunhos", "Drafts", "Borradores", "Itens Excluídos", "Deleted Items", "Elementos eliminados",
    "Caixa de Saída", "Outbox", "Bandeja de salida", "Carpetas de búsqueda",
];

/// "⏰ Acompanhar" → "Acompanhar"
fn plain_name(n: &str) -> String {
    let t = n.trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
    if t.is_empty() { n.to_string() } else { t.to_string() }
}

/// The folders as sections: yours by name, then the inbox as "E-mails".
fn shown(all: Vec<mail::Folder>) -> Vec<(mail::Folder, String)> {
    let mut out = Vec::new();
    let mut inbox = None;
    let mut skip_depth: Option<u32> = None;
    for f in all {
        if skip_depth.is_some_and(|d| f.depth > d) {
            continue;
        }
        let wk = f.well_known.as_deref().unwrap_or("");
        let skip = SKIP.contains(&wk) || (IF_ANY.contains(&wk) && f.total == 0) || (wk.is_empty() && SKIP_NAMES.contains(&plain_name(&f.name).as_str()));
        skip_depth = skip.then_some(f.depth);
        if skip {
            continue;
        }
        if wk == "inbox" {
            inbox = Some(f);
        } else {
            let name = plain_name(&f.name);
            out.push((f, name));
        }
    }
    out.sort_by_key(|(_, n)| n.to_lowercase());
    out.extend(inbox.map(|f| (f, "E-mails".to_string())));
    out
}

/// A message as a chat line, for the bubbles: yours as yours.
fn as_message(m: &Mail, me_mri: &str, me_mail: &str) -> Message {
    let mine = !m.from.email.is_empty() && m.from.email.eq_ignore_ascii_case(me_mail);
    let who = if mine { me_mri.to_string() } else { format!("mail:{}", m.from.email) };
    let ms = m.received.timestamp_millis();
    let quoted = if m.id.contains("#q") { "<p><i>(from the history)</i></p>" } else { "" };
    let html = if m.html.trim().is_empty() { format!("<p><i>{}</i></p>", html::escape(&m.subject)) } else { format!("{quoted}{}", m.html) };
    Message {
        id: Some(ms.to_string()),
        messagetype: Some("RichText/Html".into()),
        content: Some(html),
        from: Some(format!("https://mail/contacts/{who}")),
        imdisplayname: Some(m.from.name.clone()),
        originalarrivaltime: Some(m.received.to_rfc3339()),
        composetime: Some(m.received.to_rfc3339()),
        clientmessageid: None,
        version: None,
        properties: serde_json::Value::Null,
    }
}

impl App {
    async fn mail_token(b: &Backend) -> Result<String> {
        let mut s = b.session.lock().await;
        s.ensure_fresh(&b.http).await?;
        s.token_for(&b.http, ttuyrmsh_core::share::GRAPH_RESOURCE).await
    }

    /// Your folders, once (and every few minutes, for their counts).
    pub(super) fn load_mail_folders(&mut self) {
        self.mail.asked = true;
        let (b, tx) = (self.backend.clone(), self.tx.clone());
        tokio::spawn(async move {
            let res = async {
                let t = Self::mail_token(&b).await?;
                let me = mail::address(&t).unwrap_or_default();
                Ok((me, mail::folders(&b.http, &t).await?))
            }
            .await;
            let _ = tx.send(Msg::MailFolders(res));
        });
    }

    pub(super) fn load_mail_threads(&mut self, folder: &str) {
        if !self.mail.loading.insert(folder.to_string()) {
            return;
        }
        let (b, tx, folder) = (self.backend.clone(), self.tx.clone(), folder.to_string());
        tokio::spawn(async move {
            let res = async {
                let t = Self::mail_token(&b).await?;
                mail::messages(&b.http, &t, &folder, 60, 0).await
            }
            .await;
            let _ = tx.send(Msg::MailThreads(folder, res));
        });
    }

    fn load_mail_thread(&self, conversation: &str) {
        let (b, tx, conv) = (self.backend.clone(), self.tx.clone(), conversation.to_string());
        tokio::spawn(async move {
            let res = async {
                let t = Self::mail_token(&b).await?;
                let held = mail::thread(&b.http, &t, &conv).await?;
                // read now, as Outlook marks a thread you open
                let unread: Vec<String> = held.iter().filter(|m| !m.read).map(|m| m.id.clone()).collect();
                if !unread.is_empty() {
                    let _ = mail::mark_read(&b.http, &t, &unread).await;
                }
                Ok(held)
            }
            .await;
            let _ = tx.send(Msg::MailThread(conv, res));
        });
    }

    /// Mail's messages coming back.
    pub(super) fn on_mail(&mut self, msg: Msg) {
        match msg {
            Msg::MailFolders(Ok((me, all))) => {
                let first = self.mail.folders.is_empty();
                self.mail.me = me;
                let keep = self.selected_id();
                self.mail.folders = shown(all);
                // folded at first, but "E-mails"
                if first {
                    for (f, _) in &self.mail.folders {
                        if f.well_known.as_deref() != Some("inbox") {
                            self.collapsed.insert(format!("{MAIL_PREFIX}{}", f.id));
                        }
                    }
                }
                for (f, _) in self.mail.folders.clone() {
                    if !self.collapsed.contains(&format!("{MAIL_PREFIX}{}", f.id)) {
                        self.load_mail_threads(&f.id);
                    }
                }
                self.select_id(keep.as_deref());
            }
            Msg::MailFolders(Err(e)) => self.status = format!("e-mail: {e:#}"),
            Msg::MailThreads(folder, res) => {
                self.mail.loading.remove(&folder);
                match res {
                    Ok(found) => {
                        let keep = self.selected_id();
                        self.mail.threads.insert(folder, mail::threads(&found, &self.mail.me));
                        self.select_id(keep.as_deref());
                    }
                    Err(e) => self.status = format!("e-mail: {e:#}"),
                }
            }
            Msg::MailThread(conv, res) => match res {
                Ok(held) => {
                    let id = format!("{MAIL_PREFIX}{conv}");
                    let lines: Vec<Message> = mail::with_history(held.clone()).iter().map(|m| as_message(m, &self.me, &self.mail.me)).collect();
                    self.history.insert(id.clone(), lines);
                    if self.open.as_deref() == Some(id.as_str()) {
                        self.mail.held = held;
                        // what was unread here is read now
                        for list in self.mail.threads.values_mut() {
                            for t in list.iter_mut().filter(|t| t.conversation == conv) {
                                t.unread = 0;
                            }
                        }
                    }
                }
                Err(e) => self.status = format!("e-mail: {e:#}"),
            },
            Msg::MailSent(conv, res) => match res {
                Ok(()) => {
                    self.status = "sent".into();
                    // Outlook files it in a moment
                    let tx = self.tx.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        let _ = tx.send(Msg::MailReload(conv));
                    });
                }
                Err(e) => self.status = format!("not sent: {e:#}"),
            },
            Msg::MailReload(conv) => {
                if self.open.as_deref() == Some(format!("{MAIL_PREFIX}{conv}").as_str()) {
                    self.load_mail_thread(&conv);
                }
            }
            _ => {}
        }
    }

    /// Every minute or so: the folders' counts, the threads shown, the open one.
    pub(super) fn mail_tick(&mut self) {
        if !self.mail.asked {
            return self.load_mail_folders();
        }
        if self.mail.last.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return;
        }
        self.mail.last = Some(std::time::Instant::now());
        self.load_mail_folders();
        if let Some(conv) = self.open.as_deref().and_then(|o| o.strip_prefix(MAIL_PREFIX)).map(str::to_string) {
            self.load_mail_thread(&conv);
        }
    }

    /// The list's rows for mail: each folder's header, its threads when open.
    pub(super) fn mail_rows(&self) -> Vec<ListRow> {
        let mut rows = Vec::new();
        for (i, (f, _)) in self.mail.folders.iter().enumerate() {
            rows.push(ListRow::MailHeader(i));
            if self.collapsed.contains(&format!("{MAIL_PREFIX}{}", f.id)) {
                continue;
            }
            match self.mail.threads.get(&f.id) {
                Some(list) if list.is_empty() => rows.push(ListRow::MailNothing),
                Some(list) => rows.extend((0..list.len()).map(|t| ListRow::Mail(i, t))),
                None => {}
            }
        }
        rows
    }

    pub(super) fn mail_row_id(&self, fi: usize, ti: usize) -> Option<String> {
        let (f, _) = self.mail.folders.get(fi)?;
        let t = self.mail.threads.get(&f.id)?.get(ti)?;
        Some(format!("{MAIL_PREFIX}{}", t.conversation))
    }

    /// A folder's header: fold or unfold it (read the first time).
    pub(super) fn toggle_mail_folder(&mut self, fi: usize) {
        let Some((f, _)) = self.mail.folders.get(fi).cloned() else { return };
        let key = format!("{MAIL_PREFIX}{}", f.id);
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        } else if !self.mail.threads.contains_key(&f.id) {
            self.load_mail_threads(&f.id);
        }
    }

    /// A thread, in the conversation's place.
    pub(super) fn open_mail(&mut self, fi: usize, ti: usize) {
        let Some(id) = self.mail_row_id(fi, ti) else { return };
        if self.editing.take().is_some() {
            self.clear_input();
        }
        if self.open.as_deref() != Some(id.as_str()) {
            self.swap_draft(&id);
            self.talkback.active = None;
            self.sched.at = None;
            self.mail.held.clear();
        }
        self.open = Some(id.clone());
        self.scroll = 0;
        self.focus = Focus::Input;
        self.selected_msg = None;
        self.load_mail_thread(&id[MAIL_PREFIX.len()..]);
    }

    /// The open thread's subject, and who an answer goes to.
    pub(super) fn mail_head(&self, id: &str) -> Option<(String, String)> {
        let conv = id.strip_prefix(MAIL_PREFIX)?;
        let t = self.mail.threads.values().flatten().find(|t| t.conversation == conv);
        let subject = t.map(|t| t.subject.clone()).or_else(|| self.mail.held.last().map(|m| mail::plain_subject(&m.subject))).unwrap_or_default();
        let to = match self.mail.held.last() {
            Some(m) => {
                let (to, cc) = mail::reply_all_people(m, &self.mail.me);
                let mut names: Vec<String> = Vec::new();
                for n in to.iter().chain(&cc).map(|a| if a.name.is_empty() { a.email.clone() } else { a.name.clone() }) {
                    if !names.contains(&n) {
                        names.push(n);
                    }
                }
                format!("e-mail · Enter answers all: {}", names.join(", "))
            }
            None => "e-mail · reading…".into(),
        };
        Some((subject, to))
    }

    /// The box's words, to all of the open thread's newest message.
    pub(super) fn send_mail(&mut self, conv: String) {
        let Some(last) = self.mail.held.last().cloned() else {
            self.status = "the e-mail is still being read".into();
            return;
        };
        if self.compose.d.is_blank() {
            return;
        }
        let (html, _) = self.draft_html();
        let (to, cc) = mail::reply_all_people(&last, &self.mail.me);
        if to.is_empty() && cc.is_empty() {
            self.status = "no one to answer".into();
            return;
        }
        self.clear_input();
        self.status = "sending…".into();
        let (b, tx) = (self.backend.clone(), self.tx.clone());
        let thread = conv[MAIL_PREFIX.len()..].to_string();
        tokio::spawn(async move {
            let res = async {
                let t = Self::mail_token(&b).await?;
                let how = mail::Compose::ReplyAll(last.id.clone());
                let outlook = b.session.lock().await.token_for(&b.http, mail::OUTLOOK_RESOURCE).await?;
                let mut parts = Vec::new();
                let html = mail::sign_into(&b.http, &outlook, &html, &how, &mut parts).await;
                mail::send(&b.http, &t, &how, &html, &to, &cc, &[], parts).await
            }
            .await;
            let _ = tx.send(Msg::MailSent(thread, res));
        });
    }

    /// A thread's row in the list: ● unread, subject, who, when.
    pub(super) fn mail_item(&self, fi: usize, ti: usize, inner: usize) -> ListItem<'static> {
        let Some(t) = self.mail.folders.get(fi).and_then(|(f, _)| self.mail.threads.get(&f.id)).and_then(|l| l.get(ti)) else {
            return ListItem::new("");
        };
        let unread = t.unread > 0;
        let style = if unread { Style::new().add_modifier(Modifier::BOLD) } else { Style::new() };
        let who = t.people.first().map_or("you", |p| p.name.as_str());
        let time = compact_time(Some(&t.last.received.to_rfc3339()));
        let name_w = inner.saturating_sub(4 + 6);
        let text = format!("{} · {}", t.subject, who);
        ListItem::new(Line::from(vec![
            Span::styled(if unread { "● " } else { "  " }, Style::new().fg(Color::Cyan)),
            Span::styled("✉ ", Style::new().fg(Color::Rgb(90, 150, 220))),
            Span::styled(fit(&text, name_w), style),
            Span::styled(format!(" {time:>5}"), Style::new().fg(Color::DarkGray)),
        ]))
    }

    pub(super) fn mail_header_item(&self, fi: usize, inner: usize) -> ListItem<'static> {
        let Some((f, name)) = self.mail.folders.get(fi) else { return ListItem::new("") };
        let dim = Style::new().fg(Color::DarkGray);
        let open = !self.collapsed.contains(&format!("{MAIL_PREFIX}{}", f.id));
        let mut spans = vec![
            Span::styled(if open { "▾ " } else { "▸ " }, dim),
            Span::styled(fit(&format!("✉ {name}"), inner.saturating_sub(8)).trim_end().to_string(), Style::new().fg(Color::Rgb(140, 180, 230)).add_modifier(Modifier::BOLD)),
        ];
        if f.unread > 0 && !open {
            spans.push(Span::styled(format!("  ● {}", f.unread), Style::new().fg(Color::Cyan)));
        }
        ListItem::new(Line::from(spans))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, name: &str, wk: Option<&str>, depth: u32, total: u32) -> mail::Folder {
        mail::Folder { id: id.into(), name: name.into(), well_known: wk.map(str::to_string), unread: 0, total, depth, parent: None }
    }

    #[test]
    fn folders_as_sections_as_the_gui_shows_them() {
        let got = shown(vec![
            folder("i", "Caixa de Entrada", Some("inbox"), 0, 5),
            folder("e", "🪲 Erros", None, 1, 9),
            folder("s", "Itens Enviados", Some("sentitems"), 0, 9),
            folder("d", "Itens Excluídos", Some("deleteditems"), 0, 9),
            folder("dk", "Velhos", None, 1, 9),
            folder("a", "Arquivo Morto", Some("archive"), 0, 0),
            folder("j", "Lixo Eletrônico", Some("junkemail"), 0, 2),
            folder("p", "Projetos", None, 0, 1),
            folder("x", "Itens Enviados", None, 1, 3),
        ]);
        let names: Vec<&str> = got.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(names, ["Erros", "Lixo Eletrônico", "Projetos", "E-mails"]);
    }
}
