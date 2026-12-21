//! The history an e-mail carries below its own words, taken apart: each
//! quoted message with who sent it, when, to whom, and its own part. Outlook
//! heads each with "De: / Enviado: / Para: / Assunto:" lines (or From, Sent,
//! To, Subject…), Gmail with "Em <date>, <name> <address> escreveu:". The
//! headers are found in the text and the HTML is cut where they start and
//! end; the pieces come out unbalanced, which the page's sanitizer mends.

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};

use super::Address;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quoted {
    pub from: Address,
    pub sent: Option<DateTime<Utc>>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    /// its own part: up to the next quoted header
    pub html: String,
}

/// `html` split: what is above the first quoted header, then each quoted
/// message, newest first (as they come down the page).
pub fn split(html: &str) -> (String, Vec<Quoted>) {
    let text = Text::of(html);
    let heads = headers(&text);
    let Some(first) = heads.first() else { return (html.to_string(), Vec::new()) };
    let own = html[..text.at(first.start)].to_string();
    let mut out = Vec::new();
    for (i, h) in heads.iter().enumerate() {
        let from = text.at(h.end);
        let to = heads.get(i + 1).map_or(html.len(), |n| text.at(n.start));
        let mut q = h.quoted.clone();
        q.html = html[from..to.max(from)].to_string();
        out.push(q);
    }
    (own, out)
}

/// The text of some HTML, each character with the byte it came from;
/// blocks and line breaks become '\n'.
struct Text {
    chars: Vec<char>,
    at: Vec<usize>,
    len: usize,
}

impl Text {
    fn of(html: &str) -> Text {
        const BLOCKS: [&str; 17] = ["br", "p", "div", "tr", "li", "hr", "blockquote", "table", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "pre"];
        let (mut chars, mut at) = (Vec::new(), Vec::new());
        let b = html.as_bytes();
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'<' => {
                    let end = html[i..].find('>').map_or(b.len(), |e| i + e + 1);
                    let tag = &html[i + 1..end.saturating_sub(1).max(i + 1)];
                    let closing = tag.starts_with('/');
                    let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
                    if !closing && matches!(name.as_str(), "style" | "script" | "head" | "title") {
                        let close = format!("</{name}");
                        i = html[end..].to_ascii_lowercase().find(&close).map_or(b.len(), |c| html[end + c..].find('>').map_or(b.len(), |e| end + c + e + 1));
                        continue;
                    }
                    if BLOCKS.contains(&name.as_str()) {
                        chars.push('\n');
                        at.push(i);
                    }
                    i = end;
                }
                b'&' => {
                    let semi = html[i..].char_indices().take(10).find(|(_, c)| *c == ';').map(|(n, _)| i + n);
                    let decoded = semi.and_then(|s| entity(&html[i + 1..s]));
                    match (semi, decoded) {
                        (Some(s), Some(c)) => {
                            chars.push(c);
                            at.push(i);
                            i = s + 1;
                        }
                        _ => {
                            chars.push('&');
                            at.push(i);
                            i += 1;
                        }
                    }
                }
                _ => {
                    let c = html[i..].chars().next().unwrap_or(' ');
                    chars.push(if c.is_whitespace() { ' ' } else { c });
                    at.push(i);
                    i += c.len_utf8();
                }
            }
        }
        Text { chars, at, len: html.len() }
    }

    /// The byte where character `n` came from (the end, past the last).
    fn at(&self, n: usize) -> usize {
        self.at.get(n).copied().unwrap_or(self.len)
    }

    /// The lines: (first character, one past the last, text trimmed).
    fn lines(&self) -> Vec<(usize, usize, String)> {
        let mut out = Vec::new();
        let mut start = 0;
        for (n, c) in self.chars.iter().enumerate().chain(std::iter::once((self.chars.len(), &'\n'))) {
            if *c == '\n' {
                let s: String = self.chars[start..n].iter().collect();
                let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
                out.push((start, n, s));
                start = n + 1;
            }
        }
        out
    }
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "nbsp" => ' ',
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let n = name.strip_prefix('#')?;
            let code = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

struct Header {
    /// the header's first character and one past its last
    start: usize,
    end: usize,
    quoted: Quoted,
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    From,
    Sent,
    To,
    Cc,
    Subject,
}

/// "Enviado: segunda…" → the field and what follows its label.
fn label(line: &str) -> Option<(Field, &str)> {
    let (l, rest) = line.split_once(':')?;
    let f = match l.trim().to_lowercase().as_str() {
        "de" | "from" | "von" => Field::From,
        "enviado" | "enviada" | "enviado em" | "enviada em" | "enviado el" | "sent" | "date" | "data" | "fecha" | "gesendet" => Field::Sent,
        "para" | "to" | "an" => Field::To,
        "cc" | "cco" | "bcc" => Field::Cc,
        "assunto" | "subject" | "asunto" | "betreff" => Field::Subject,
        _ => return None,
    };
    Some((f, rest.trim()))
}

fn headers(text: &Text) -> Vec<Header> {
    let lines = text.lines();
    let mut out = Vec::new();
    let mut k = 0;
    while k < lines.len() {
        if let Some(h) = outlook_header(&lines, k).or_else(|| gmail_header(&lines, k)) {
            let (h, next) = h;
            out.push(h);
            k = next;
        } else {
            k += 1;
        }
    }
    out
}

/// "De: … / Enviado: … / Para: … / Cc: … / Assunto: …" from line `k`.
fn outlook_header(lines: &[(usize, usize, String)], k: usize) -> Option<(Header, usize)> {
    let (Field::From, from) = label(&lines[k].2)? else { return None };
    let mut q = Quoted { from: address(from), ..Default::default() };
    let (mut sent, mut last) = (false, Field::From);
    let mut j = k + 1;
    while j < lines.len() && j <= k + 12 {
        let line = &lines[j].2;
        match label(line) {
            Some((Field::From, _)) => return None,
            Some((f, v)) => {
                last = f;
                match f {
                    Field::Sent => {
                        sent = true;
                        q.sent = when(v);
                    }
                    Field::To => q.to = addresses(v),
                    Field::Cc => q.cc.extend(addresses(v)),
                    Field::Subject => {
                        q.subject = v.to_string();
                        if !sent {
                            return None;
                        }
                        return Some((Header { start: lines[k].0, end: lines[j].1, quoted: q }, j + 1));
                    }
                    Field::From => {}
                }
            }
            // a long "Para:" going on in the next line
            None if !line.is_empty() => match last {
                Field::To => q.to.extend(addresses(line)),
                Field::Cc => q.cc.extend(addresses(line)),
                _ => return None,
            },
            None => {}
        }
        j += 1;
    }
    None
}

const WROTE: [&str; 6] = ["escreveu:", "wrote:", "escribió:", "a écrit :", "a écrit:", "schrieb:"];

/// "Em seg., 15 de dez. de 2026 às 10:13, Ana <ana@x> escreveu:" (in one
/// line or two).
fn gmail_header(lines: &[(usize, usize, String)], k: usize) -> Option<(Header, usize)> {
    let first = &lines[k].2;
    if !["Em ", "On ", "El ", "Le ", "Am "].iter().any(|p| first.starts_with(p)) {
        return None;
    }
    let (line, last) = if WROTE.iter().any(|w| first.ends_with(w)) {
        (first.clone(), k)
    } else {
        let next = lines.get(k + 1)?;
        if !WROTE.iter().any(|w| next.2.ends_with(w)) {
            return None;
        }
        (format!("{first} {}", next.2), k + 1)
    };
    let body = WROTE.iter().find_map(|w| line.strip_suffix(w))?.trim_end();
    let body = &body[3..];
    // the name comes after the time ("10:13" or "10:13 AM"), then a comma
    let colon = body.find(':')?;
    let after = body[colon..].trim_start_matches(|c: char| c.is_ascii_digit() || c == ':').trim_start();
    let after = ["AM", "PM", "am", "pm", "a.m.", "p.m."].iter().find_map(|p| after.strip_prefix(p)).unwrap_or(after);
    let date = &body[..body.len() - after.len()];
    let who = after.trim_start_matches([',', ' ']).trim();
    if who.is_empty() {
        return None;
    }
    let q = Quoted { from: address(who), sent: when(date), ..Default::default() };
    Some((Header { start: lines[k].0, end: lines[last].1, quoted: q }, last + 1))
}

/// "Ana Souza <ana@x.com>", "Ana Souza [mailto:ana@x.com]", "ana@x.com",
/// "Ana Souza".
fn address(s: &str) -> Address {
    let s = s.trim().trim_end_matches(';').trim();
    let inside = |open: &str, close: char| {
        let i = s.rfind(open)?;
        let rest = &s[i + open.len()..];
        let email = rest.split(close).next()?.trim();
        email.contains('@').then(|| (s[..i].trim(), email))
    };
    let (name, email) = inside("[mailto:", ']').or_else(|| inside("<", '>')).unwrap_or_else(|| if s.contains('@') && !s.contains(' ') { ("", s) } else { (s, "") });
    let name = name.trim_matches(['"', '\'', ' ']);
    Address { name: if name.is_empty() { email.to_string() } else { name.to_string() }, email: email.to_string() }
}

fn addresses(s: &str) -> Vec<Address> {
    let parts: Vec<&str> = if s.contains(';') {
        s.split(';').collect()
    } else if s.matches('>').count() > 1 {
        s.split_inclusive('>').map(|p| p.trim_start_matches([',', ' '])).collect()
    } else {
        vec![s]
    };
    parts.into_iter().map(str::trim).filter(|p| !p.is_empty()).map(address).collect()
}

/// "segunda-feira, 15 de dezembro de 2026 10:13", "Monday, December 15,
/// 2026 10:13 AM", "seg., 15 de dez. de 2026 às 10:13", "15/12/2026 10:13";
/// in this computer's time zone.
pub fn when(s: &str) -> Option<DateTime<Utc>> {
    const MONTHS: [(&str, u32); 22] = [
        ("jan", 1), ("ene", 1), ("fev", 2), ("feb", 2), ("mar", 3), ("abr", 4), ("apr", 4), ("mai", 5), ("may", 5), ("jun", 6), ("jul", 7),
        ("ago", 8), ("aug", 8), ("set", 9), ("sep", 9), ("out", 10), ("oct", 10), ("nov", 11), ("dez", 12), ("dec", 12), ("dic", 12), ("okt", 10),
    ];
    let s = s.to_lowercase().replace([',', '.'], " ");
    let (mut day, mut month, mut year, mut hm, mut pm) = (None, None, None, None, None);
    for tok in s.split_whitespace() {
        if let Some((h, m)) = tok.split_once(':') {
            let m = m.split(':').next()?;
            hm = Some((h.parse::<u32>().ok()?, m.parse::<u32>().ok()?));
        } else if tok.matches('/').count() == 2 {
            let n: Vec<u32> = tok.split('/').filter_map(|x| x.parse().ok()).collect();
            if n.len() == 3 {
                let (d, m) = if n[1] > 12 { (n[1], n[0]) } else { (n[0], n[1]) };
                (day, month, year) = (Some(d), Some(m), Some(if n[2] < 100 { 2000 + n[2] as i32 } else { n[2] as i32 }));
            }
        } else if let Ok(n) = tok.parse::<u32>() {
            if tok.len() == 4 {
                year = Some(n as i32);
            } else if day.is_none() && (1..=31).contains(&n) {
                day = Some(n);
            }
        } else if tok == "am" || tok == "pm" {
            pm = Some(tok == "pm");
        } else if month.is_none() && tok.chars().count() >= 3 {
            let head: String = tok.chars().take(3).collect();
            if let Some((_, m)) = MONTHS.iter().find(|(p, _)| *p == head) {
                // "mar" is March, "março" too; "marți"… is not ours
                month = Some(*m);
            }
        }
    }
    let (mut h, m) = hm.unwrap_or((0, 0));
    match pm {
        Some(true) if h < 12 => h += 12,
        Some(false) if h == 12 => h = 0,
        _ => {}
    }
    let naive = NaiveDate::from_ymd_opt(year?, month?, day?)?.and_hms_opt(h, m, 0)?;
    Some(Local.from_local_datetime(&naive).earliest()?.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        Local.from_local_datetime(&NaiveDate::from_ymd_opt(y, mo, d).unwrap().and_hms_opt(h, mi, 0).unwrap()).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn dates_in_the_ways_mail_writes_them() {
        assert_eq!(when("segunda-feira, 15 de dezembro de 2026 10:13"), Some(local(2026, 12, 15, 10, 13)));
        assert_eq!(when("Monday, December 15, 2026 1:05 PM"), Some(local(2026, 12, 15, 13, 5)));
        assert_eq!(when("seg., 15 de dez. de 2026 às 10:13"), Some(local(2026, 12, 15, 10, 13)));
        assert_eq!(when("15/12/2026 10:13"), Some(local(2026, 12, 15, 10, 13)));
        assert_eq!(when("sexta-feira, 3 de março de 2026 08:00"), Some(local(2026, 3, 3, 8, 0)));
        assert_eq!(when("whenever"), None);
    }

    #[test]
    fn addresses_as_headers_write_them() {
        assert_eq!(address("Ana Souza <ana@x.com>"), Address { name: "Ana Souza".into(), email: "ana@x.com".into() });
        assert_eq!(address("Ana Souza [mailto:ana@x.com]"), Address { name: "Ana Souza".into(), email: "ana@x.com".into() });
        assert_eq!(address("\"Souza, Ana\" <ana@x.com>").name, "Souza, Ana");
        assert_eq!(address("ana@x.com"), Address { name: "ana@x.com".into(), email: "ana@x.com".into() });
        assert_eq!(address("Ana Souza"), Address { name: "Ana Souza".into(), email: "".into() });
        assert_eq!(addresses("Ana Souza <a@x>; Bia Rocha <b@x>").len(), 2);
        assert_eq!(addresses("Ana <a@x>, Bia <b@x>").len(), 2);
    }

    #[test]
    fn outlook_web_history_in_pieces() {
        let html = r#"<div>Combinado!</div><div id="appendonsend"></div><hr style="display:inline-block;width:98%"><div id="divRplyFwdMsg" dir="ltr"><font face="Calibri"><b>De:</b> Bia Rocha &lt;bia@x.com&gt;<br><b>Enviado:</b> segunda-feira, 15 de dezembro de 2026 10:13<br><b>Para:</b> Ana Souza &lt;ana@x.com&gt;; Caio Lima &lt;caio@x.com&gt;<br><b>Cc:</b> Mia Prado &lt;mia@x.com&gt;<br><b>Assunto:</b> RE: Orçamento</font><div>&nbsp;</div></div><div>Pode ser amanhã?</div><hr><div id="divRplyFwdMsg"><b>From:</b> Ana Souza &lt;ana@x.com&gt;<br><b>Sent:</b> Monday, December 15, 2026 9:00 AM<br><b>To:</b> Bia Rocha &lt;bia@x.com&gt;<br><b>Subject:</b> Orçamento</div><div>Segue o orçamento.</div>"#;
        let (own, q) = split(html);
        assert!(own.starts_with("<div>Combinado!</div>") && !own.contains("Bia"));
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].from.email, "bia@x.com");
        assert_eq!(q[0].sent, Some(local(2026, 12, 15, 10, 13)));
        assert_eq!(q[0].to.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Ana Souza", "Caio Lima"]);
        assert_eq!(q[0].cc[0].name, "Mia Prado");
        assert_eq!(q[0].subject, "RE: Orçamento");
        assert!(q[0].html.contains("Pode ser amanhã?") && !q[0].html.contains("Segue"));
        assert_eq!(q[1].from.name, "Ana Souza");
        assert_eq!(q[1].sent, Some(local(2026, 12, 15, 9, 0)));
        assert!(q[1].html.contains("Segue o orçamento."));
    }

    #[test]
    fn outlook_desktop_history_with_spans_and_mailto() {
        let html = r#"<p class="MsoNormal">Ok<o:p></o:p></p><div style="border:none;border-top:solid #E1E1E1 1.0pt"><p class="MsoNormal"><b><span lang="PT-BR">De:</span></b><span lang="PT-BR"> Caio Lima [mailto:caio@x.com] <br><b>Enviada em:</b> terça-feira, 16 de dezembro de 2026 14:30<br><b>Para:</b> Ana Souza<br><b>Assunto:</b> Visita</span></p></div><p class="MsoNormal">Quinta às 14h?</p>"#;
        let (own, q) = split(html);
        assert!(own.contains("Ok") && !own.contains("Caio"));
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].from, Address { name: "Caio Lima".into(), email: "caio@x.com".into() });
        assert_eq!(q[0].sent, Some(local(2026, 12, 16, 14, 30)));
        assert!(q[0].html.contains("Quinta às 14h?"));
    }

    #[test]
    fn gmail_history_nested() {
        let html = r#"<div dir="ltr">Fechado.</div><br><div class="gmail_quote"><div dir="ltr" class="gmail_attr">Em ter., 16 de dez. de 2026 às 09:20, Ana Souza &lt;<a href="mailto:ana@x.com">ana@x.com</a>&gt; escreveu:<br></div><blockquote class="gmail_quote"><div dir="ltr">Topa sexta?</div><br><div class="gmail_quote"><div dir="ltr" class="gmail_attr">On Mon, Dec 15, 2026 at 6:02 PM Bia Rocha &lt;bia@x.com&gt; wrote:<br></div><blockquote class="gmail_quote">Bora marcar?</blockquote></div></blockquote></div>"#;
        let (own, q) = split(html);
        assert!(own.contains("Fechado.") && !own.contains("Topa"));
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].from, Address { name: "Ana Souza".into(), email: "ana@x.com".into() });
        assert_eq!(q[0].sent, Some(local(2026, 12, 16, 9, 20)));
        assert!(q[0].html.contains("Topa sexta?") && !q[0].html.contains("Bora"));
        assert_eq!(q[1].from.name, "Bia Rocha");
        assert_eq!(q[1].sent, Some(local(2026, 12, 15, 18, 2)));
        assert!(q[1].html.contains("Bora marcar?"));
    }

    #[test]
    fn a_body_that_only_says_de_is_left_alone() {
        let html = "<p>De: 10h às 12h</p><p>Para: o time todo</p><p>Até!</p>";
        let (own, q) = split(html);
        assert_eq!((own.as_str(), q.len()), (html, 0));
    }
}
