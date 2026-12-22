//! The disk cache: conversations and messages as the service sent them,
//! in SQLite, so memory only needs what is on screen.
//!
//! - `~/.local/share/ttuyrmsh/cache.db`, mode 0600: it holds work chats.
//! - Raw JSON, deflate-compressed with a fixed dictionary of the service's
//!   field names: a field read later is a re-parse, not a new download. A
//!   few columns (ids, version, sender, type) for queries; conversations
//!   by number (`convs`), not by their long ids, in the big tables.
//! - Every version the sync sees is kept: when a message changes, the
//!   previous raw JSON moves to `message_versions` (edit history, deleted
//!   content).
//! - Small page cache, no mmap: the cache must not cost RAM.
//!
//! Writes never break the app: callers ignore errors (worst case, data is
//! fetched again).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, Context, Result};
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

pub use crate::chatsvc::Chain;
use crate::chatsvc::{Conversation, Message, Store};

pub struct Cache {
    conn: Mutex<Connection>,
    /// conversation id -> its number in `convs`, as looked up so far
    nums: Mutex<HashMap<String, i64>>,
}


const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS conversations (
    id      TEXT PRIMARY KEY,
    last_ms INTEGER NOT NULL,
    raw     BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS convs (
    n  INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS messages (
    conv    INTEGER NOT NULL,
    id      INTEGER NOT NULL,
    version INTEGER NOT NULL,
    sender  TEXT,
    type    TEXT,
    raw     BLOB NOT NULL
);
-- rowid tables: WITHOUT ROWID keeps the blobs in the key's b-tree, which
-- tripled the file size
CREATE UNIQUE INDEX IF NOT EXISTS messages_key ON messages (conv, id);
CREATE TABLE IF NOT EXISTS chains (
    conv  TEXT PRIMARY KEY,
    floor INTEGER NOT NULL,
    link  TEXT
);
CREATE TABLE IF NOT EXISTS message_versions (
    conv    INTEGER NOT NULL,
    id      INTEGER NOT NULL,
    version INTEGER NOT NULL,
    raw     BLOB NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS message_versions_key ON message_versions (conv, id, version);
";

/// Full-text search over message text: contentless (the text is in `raw`
/// already), rowids of `messages`, accents ignored. Made when missing,
/// filled as messages are stored and, for older ones, by `index_some`.
const SEARCH_SCHEMA: &str = "
CREATE VIRTUAL TABLE IF NOT EXISTS search USING fts5(
    text, content = '', contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 2'
);";

/// Calendar events (Graph's JSON, packed), by when they start: the agenda
/// reads the days it shows from here. Made when missing.
const EVENTS_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
    id    TEXT PRIMARY KEY,
    start INTEGER NOT NULL,
    end   INTEGER NOT NULL,
    raw   BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS events_start ON events (start);";

/// E-mail as Outlook has it, folder by folder: each message's list fields
/// (Graph's JSON), kept up to date by its folder's changes (delta, its
/// link in `meta` as "mail_delta:<folder>"). The list reads from here a
/// page at a time. A folder by its number in `mail_folders` (Outlook's
/// folder ids are ~120 characters: on every row and in the index, they
/// were a third of the mail's space); `thread` is a hash of its
/// conversation (`thread_of`), so that a page of threads is read without
/// opening the folder's every message. Made when missing.
const MAIL_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS mail_folders (
    n  INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS mail (
    id       TEXT PRIMARY KEY,
    folder   INTEGER NOT NULL,
    received INTEGER NOT NULL,
    thread   INTEGER NOT NULL,
    raw      BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS mail_folder ON mail (folder, thread, received);";

/// What only you see, by chat: your talkback lines to Claude ("me"),
/// Claude's ("claude") and replies drafted for you ("draft"), from the TUI
/// or from an agent through `ttuyrmsh mcp`. Never sent. Made when missing.
/// A frame is a session with Claude about some of the chat's messages
/// (`first` to `last`, their ids), its lines in `private` with its id in
/// `frame`; `sent` is the span Claude last saw ("first-last").
const PRIVATE_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS private (
    id   INTEGER PRIMARY KEY,
    conv TEXT NOT NULL,
    ts   INTEGER NOT NULL,
    role TEXT NOT NULL,
    text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS private_conv ON private (conv, ts);
CREATE TABLE IF NOT EXISTS frames (
    id      INTEGER PRIMARY KEY,
    conv    TEXT NOT NULL,
    first   INTEGER NOT NULL,
    last    INTEGER NOT NULL,
    session TEXT NOT NULL DEFAULT '',
    sent    TEXT NOT NULL DEFAULT '',
    created INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS frames_conv ON frames (conv);";

/// Our own layer on top of Teams, only here: a nickname ("nick") for a
/// person (MRI) or a chat (id), tags ("tag", several a key) on them, a due
/// date ("due", YYYY-MM-DD) on a saved message ("conv/id"). Made when
/// missing.
const OWN_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS own (
    kind  TEXT NOT NULL,
    key   TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (kind, key, value)
) WITHOUT ROWID;";

/// How much each day's chat messages and e-mails take ("chats" | "mail",
/// day since the epoch, bytes stored): the most ever seen, kept after the
/// day itself was dropped (how long you keep), so that keeping more can be
/// told what it would take. Made when missing.
const SIZES_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sizes (
    kind  TEXT NOT NULL,
    day   INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    PRIMARY KEY (kind, day)
) WITHOUT ROWID;";

/// A day of a kind in `Cache::sizes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct DaySize {
    /// days since 1970-01-01 (UTC)
    pub day: i64,
    /// bytes stored now
    pub held: u64,
    /// the most ever stored for it (`held` or, once dropped, what it was)
    pub known: u64,
}

/// A line only you see (see `PRIVATE_SCHEMA`).
#[derive(Debug, Clone, PartialEq)]
pub struct Private {
    pub id: i64,
    pub conv: String,
    /// the frame it belongs to, if any
    pub frame: Option<i64>,
    /// ms: where it sits among the chat's messages
    pub ts: i64,
    pub role: String,
    /// Markdown
    pub text: String,
}

/// A session with Claude about some of a chat's messages (see
/// `PRIVATE_SCHEMA`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Frame {
    pub id: i64,
    pub conv: String,
    /// the first and last message it takes in (ids)
    pub first: u64,
    pub last: u64,
    /// its Claude Code session ("" before the first question)
    pub session: String,
    /// the span Claude last saw, "first-last"
    pub sent: String,
    pub created: i64,
}

impl Frame {
    pub fn span(&self) -> String {
        format!("{}-{}", self.first, self.last)
    }
}

/// Bumped when the tables or `DICT` change. Version 2 is converted (it
/// can hold hours of backfill); anything older is dropped and filled again.
const SCHEMA_VERSION: i32 = 3;

/// The deflate dictionary: what most stored JSON repeats (field names, the
/// service's fixed values and markup), most common last. Made up from the
/// field inventory, no message data. Changing it means a new
/// `SCHEMA_VERSION` and a conversion.
const DICT: &[u8] = concat!(
    r#""conversationid":"19:"id":""#,
    r#"<a href="https://"#,
    r#"rel="noreferrer noopener" target="_blank" title="https://"#,
    r#"<img itemtype="http://schema.skype.com/Emoji" "#,
    r#"<span itemtype="http://schema.skype.com/Mention" itemscope="" itemid=""#,
    r#"<blockquote itemscope="" itemtype="http://schema.skype.com/Reply" itemid=""#,
    r#"itemprop="mri"itemprop="preview"<strong></strong><br><div></div><p></p>"#,
    r#""annotationsSummary":{"emotions":{"like":1,"heart":1}}"languageStamp":"languages="#,
    r#""formatVariant":"TEAMS""cards":"[]""mentions":"[]""links":"[]""files":"[]""deltaEmotions":["#,
    r#""emotions":[{"key":"like","users":[{"mri":"8:orgid:","time":,"value":""properties":{"#,
    r#""amsreferences":[],"imdisplayname":""clientmessageid":"T12:00:00.000Z""originalarrivaltime":"20"#,
    r#""composetime":"20"sequenceId":"type":"Message","version":""#,
    r#"@unq.gbl.spaces"fromDisplayNameInToken":""fromGivenNameInToken":""fromFamilyNameInToken":""#,
    r#""from":"https://ng.msg.teams.microsoft.com/v1/users/ME/contacts/8:orgid:"#,
    r#""conversationLink":"https://ng.msg.teams.microsoft.com/v1/users/ME/conversations/19:@thread.v2""#,
    r#""messagetype":"Text","messagetype":"RichText/Html","contenttype":"text","content":"<p>"#,
)
.as_bytes();

/// The default cache, shared, or `None` (with a warning on stderr) when it
/// cannot be opened: every front-end works without it, only slower.
pub fn open_or_warn() -> Option<std::sync::Arc<Cache>> {
    match Cache::open_default() {
        Ok(c) => Some(std::sync::Arc::new(c)),
        Err(e) => {
            eprintln!("warning: no disk cache: {e:#}");
            None
        }
    }
}

/// Where the cache lives: `$XDG_DATA_HOME/ttuyrmsh/cache.db` (on Windows
/// the local AppData, not the one that roams between computers).
pub fn default_path() -> Result<PathBuf> {
    Ok(dirs::data_local_dir().ok_or_else(|| anyhow!("no data dir"))?.join("ttuyrmsh").join("cache.db"))
}

fn pack(v: &Value) -> Vec<u8> {
    deflate(&serde_json::to_vec(v).unwrap_or_default(), Some(DICT))
}

fn unpack(b: &[u8]) -> Result<Vec<u8>> {
    inflate(b, Some(DICT))
}

/// Raw deflate, with a preset dictionary or none.
fn deflate(data: &[u8], dict: Option<&[u8]>) -> Vec<u8> {
    let mut c = Compress::new(Compression::new(5), false);
    if let Some(d) = dict {
        // only fails on a stream already started
        let _ = c.set_dictionary(d);
    }
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    loop {
        let used = c.total_in() as usize;
        match c.compress_vec(&data[used..], &mut out, FlushCompress::Finish) {
            Ok(Status::StreamEnd) | Err(_) => break,
            Ok(_) => out.reserve(out.capacity().max(64)),
        }
    }
    out
}

fn inflate(data: &[u8], dict: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut d = Decompress::new(false);
    if let Some(dict) = dict {
        d.set_dictionary(dict)?;
    }
    let mut out = Vec::with_capacity(data.len() * 3);
    loop {
        let used = d.total_in() as usize;
        let before = (d.total_in(), d.total_out());
        match d.decompress_vec(&data[used..], &mut out, FlushDecompress::Finish)? {
            Status::StreamEnd => return Ok(out),
            _ if out.len() < out.capacity() && before == (d.total_in(), d.total_out()) => {
                anyhow::bail!("truncated cache entry")
            }
            _ => out.reserve(out.capacity().max(256)),
        }
    }
}

/// A time or id in ms, as SQLite stores integers (i64: ms fit for ages).
fn ms(v: &Value) -> Option<i64> {
    match v {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

impl Cache {
    /// Opens (or creates) the cache at the default place.
    pub fn open_default() -> Result<Self> {
        Self::open(&default_path()?)
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        // create the file 0600 first: SQLite gives its -wal and -shm files
        // the database's permissions
        {
            let mut opts = std::fs::OpenOptions::new();
            opts.create(true).append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            opts.open(path).with_context(|| format!("cache {}", path.display()))?;
        }
        Self::setup(Connection::open(path)?)
    }

    /// A cache that lives in memory only (tests).
    pub fn in_memory() -> Result<Self> {
        Self::setup(Connection::open_in_memory()?)
    }

    fn setup(conn: Connection) -> Result<Self> {
        // WAL: an `ttuyrmsh mcp` process can read while the TUI writes.
        // 256 KiB of page cache and no mmap: RAM first.
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA cache_size = -256;
             PRAGMA mmap_size = 0;
             PRAGMA busy_timeout = 2000;",
        )?;
        let mut conn = conn;
        let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version == 2 {
            from_v2(&mut conn)?;
        } else if version != SCHEMA_VERSION {
            conn.execute_batch(
                "DROP TABLE IF EXISTS meta; DROP TABLE IF EXISTS conversations;
                 DROP TABLE IF EXISTS chains; DROP TABLE IF EXISTS messages;
                 DROP TABLE IF EXISTS message_versions; DROP TABLE IF EXISTS convs;",
            )?;
            conn.execute_batch(SCHEMA)?;
            conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}; VACUUM;"))?;
        }
        conn.execute_batch(SEARCH_SCHEMA)?;
        conn.execute_batch(EVENTS_SCHEMA)?;
        mail_by_number(&mut conn)?;
        conn.execute_batch(MAIL_SCHEMA)?;
        conn.execute_batch(PRIVATE_SCHEMA)?;
        // frames came after the private lines
        let has_frame: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('private') WHERE name = 'frame'", [], |r| r.get::<_, i64>(0))? > 0;
        if !has_frame {
            conn.execute_batch("ALTER TABLE private ADD COLUMN frame INTEGER;")?;
        }
        conn.execute_batch(OWN_SCHEMA)?;
        conn.execute_batch(SIZES_SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn), nums: Mutex::new(HashMap::new()) })
    }

    /// The number of conversation `id`: `None` when it has none yet and
    /// `create` is false (then it has no messages either).
    fn num(&self, conn: &Connection, id: &str, create: bool) -> Result<Option<i64>> {
        let mut nums = self.nums.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = nums.get(id) {
            return Ok(Some(*n));
        }
        if create {
            conn.prepare_cached("INSERT OR IGNORE INTO convs (id) VALUES (?1)")?.execute([id])?;
        }
        let n: Option<i64> =
            conn.prepare_cached("SELECT n FROM convs WHERE id = ?1")?.query_row([id], |r| r.get(0)).optional()?;
        if let Some(n) = n {
            nums.insert(id.to_string(), n);
        }
        Ok(n)
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        // a panic while holding it leaves the data as SQLite left it: usable
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Stores messages as the service sent them. A newer version replaces
    /// the stored one, which moves to `message_versions`; an older or equal
    /// one is ignored.
    pub fn put_messages(&self, raws: &[Value]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut get = tx.prepare_cached("SELECT version, raw FROM messages WHERE conv = ?1 AND id = ?2")?;
            let mut keep = tx.prepare_cached(
                "INSERT OR IGNORE INTO message_versions (conv, id, version, raw) VALUES (?1, ?2, ?3, ?4)",
            )?;
            let mut put = tx.prepare_cached(
                "INSERT INTO messages (conv, id, version, sender, type, raw) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (conv, id) DO UPDATE SET version = ?3, sender = ?4, type = ?5, raw = ?6
                 RETURNING rowid",
            )?;
            for raw in raws {
                let (Some(conv_id), Some(id)) = (raw["conversationid"].as_str(), ms(&raw["id"])) else {
                    continue;
                };
                let Some(conv) = self.num(&tx, conv_id, true)? else { continue };
                let version = ms(&raw["version"]).unwrap_or(id);
                let old: Option<(i64, Vec<u8>)> =
                    get.query_row(params![conv, id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
                if let Some((old_version, old_raw)) = old {
                    if old_version >= version {
                        continue;
                    }
                    keep.execute(params![conv, id, old_version, old_raw])?;
                }
                let sender = raw["from"].as_str().and_then(|f| f.rsplit('/').next());
                let rowid: i64 =
                    put.query_row(params![conv, id, version, sender, raw["messagetype"].as_str(), pack(raw)], |r| r.get(0))?;
                index(&tx, rowid, raw)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Stores conversations as the service sent them (latest state wins).
    /// The events of `[from, to)` (ms) as the calendar has them now: the
    /// ones stored for that range are replaced.
    pub fn put_events(&self, from: i64, to: i64, events: &[(String, i64, i64, Value)]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM events WHERE start < ?2 AND end > ?1", rusqlite::params![from, to])?;
        for (id, start, end, raw) in events {
            tx.execute("INSERT OR REPLACE INTO events (id, start, end, raw) VALUES (?1, ?2, ?3, ?4)", rusqlite::params![id, start, end, pack(raw)])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Every (key, value) of a kind of our own layer (see `OWN_SCHEMA`).
    pub fn own(&self, kind: &str) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut st = conn.prepare("SELECT key, value FROM own WHERE kind = ?1 ORDER BY key, value")?;
        let rows = st.query_map(params![kind], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// `key`'s values of a kind become `values` (none: it has none).
    pub fn set_own(&self, kind: &str, key: &str, values: &[String]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM own WHERE kind = ?1 AND key = ?2", params![kind, key])?;
        for v in values.iter().map(|v| v.trim()).filter(|v| !v.is_empty()) {
            tx.execute("INSERT OR IGNORE INTO own (kind, key, value) VALUES (?1, ?2, ?3)", params![kind, key, v])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Keeps a private line for chat `conv`, now (a millisecond after the
    /// chat's last one, so two never share a time).
    pub fn add_private(&self, conv: &str, role: &str, text: &str) -> Result<Private> {
        self.add_line(conv, None, role, text)
    }

    fn add_line(&self, conv: &str, frame: Option<i64>, role: &str, text: &str) -> Result<Private> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let now = chrono::Utc::now().timestamp_millis();
        let last: Option<i64> = conn.query_row("SELECT MAX(ts) FROM private WHERE conv = ?1", params![conv], |r| r.get(0))?;
        let ts = last.map_or(now, |l| now.max(l + 1));
        conn.execute("INSERT INTO private (conv, ts, role, text, frame) VALUES (?1, ?2, ?3, ?4, ?5)", params![conv, ts, role, text, frame])?;
        Ok(Private { id: conn.last_insert_rowid(), conv: conv.to_string(), frame, ts, role: role.to_string(), text: text.to_string() })
    }

    /// Chat `conv`'s private lines, oldest first.
    pub fn privates(&self, conv: &str) -> Result<Vec<Private>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut st = conn.prepare("SELECT id, conv, ts, role, text, frame FROM private WHERE conv = ?1 ORDER BY ts")?;
        let rows = st.query_map(params![conv], |r| Ok(Private { id: r.get(0)?, conv: r.get(1)?, ts: r.get(2)?, role: r.get(3)?, text: r.get(4)?, frame: r.get(5)? }))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// A new frame in chat `conv` around message `msg` alone.
    pub fn open_frame(&self, conv: &str, msg: u64) -> Result<Frame> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let created = chrono::Utc::now().timestamp_millis();
        conn.execute("INSERT INTO frames (conv, first, last, created) VALUES (?1, ?2, ?2, ?3)", params![conv, msg as i64, created])?;
        Ok(Frame { id: conn.last_insert_rowid(), conv: conv.to_string(), first: msg, last: msg, session: String::new(), sent: String::new(), created })
    }

    fn frame_row(r: &rusqlite::Row) -> rusqlite::Result<Frame> {
        Ok(Frame {
            id: r.get(0)?,
            conv: r.get(1)?,
            first: r.get::<_, i64>(2)? as u64,
            last: r.get::<_, i64>(3)? as u64,
            session: r.get(4)?,
            sent: r.get(5)?,
            created: r.get(6)?,
        })
    }

    /// Chat `conv`'s frames, oldest first.
    pub fn frames(&self, conv: &str) -> Result<Vec<Frame>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut st = conn.prepare("SELECT id, conv, first, last, session, sent, created FROM frames WHERE conv = ?1 ORDER BY id")?;
        let rows = st.query_map(params![conv], Self::frame_row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn frame(&self, id: i64) -> Result<Option<Frame>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row("SELECT id, conv, first, last, session, sent, created FROM frames WHERE id = ?1", params![id], Self::frame_row).optional()?)
    }

    /// The messages frame `id` takes in (their ids, either way round).
    pub fn set_frame_span(&self, id: i64, first: u64, last: u64) -> Result<()> {
        let (first, last) = (first.min(last), first.max(last));
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("UPDATE frames SET first = ?2, last = ?3 WHERE id = ?1", params![id, first as i64, last as i64])?;
        Ok(())
    }

    /// Frame `id`'s Claude Code session, and the span it last saw.
    pub fn set_frame_session(&self, id: i64, session: &str, sent: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("UPDATE frames SET session = ?2, sent = ?3 WHERE id = ?1", params![id, session, sent])?;
        Ok(())
    }

    /// A line in frame `frame` (its chat's, as any private line).
    pub fn add_frame_line(&self, frame: &Frame, role: &str, text: &str) -> Result<Private> {
        self.add_line(&frame.conv, Some(frame.id), role, text)
    }

    /// Closes frame `id`: it and its lines go.
    pub fn close_frame(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM private WHERE frame = ?1", params![id])?;
        conn.execute("DELETE FROM frames WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Ends every conversation with Claude in chat `conv`: its frames and
    /// all its private lines (summaries, drafts) go. The frames it had.
    pub fn end_claude(&self, conv: &str) -> Result<Vec<i64>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let ids: Vec<i64> = conn.prepare("SELECT id FROM frames WHERE conv = ?1")?.query_map(params![conv], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
        conn.execute("DELETE FROM private WHERE conv = ?1", params![conv])?;
        conn.execute("DELETE FROM frames WHERE conv = ?1", params![conv])?;
        Ok(ids)
    }

    pub fn remove_private(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM private WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Chats with private lines: (has a talkback, has a draft) each.
    pub fn private_marks(&self) -> Result<HashMap<String, (bool, bool)>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut st = conn.prepare("SELECT conv, MAX(role != 'draft'), MAX(role = 'draft') FROM private GROUP BY conv")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)? != 0, r.get::<_, i64>(2)? != 0))))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Mail messages as Graph sent them: (id, folder, received ms, JSON);
    /// the latest wins (a message moved is in its new folder).
    pub fn put_mail(&self, mails: &[(String, String, i64, Value)]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for (id, folder, received, raw) in mails {
            let Some(n) = folder_num(&tx, folder, true)? else { continue };
            tx.prepare_cached("INSERT OR REPLACE INTO mail (id, folder, received, thread, raw) VALUES (?1, ?2, ?3, ?4, ?5)")?
                .execute(params![id, n, received, thread_of(id, raw), pack(raw)])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// These messages are gone from `folder` (deleted, or moved away).
    pub fn drop_mail(&self, folder: &str, ids: &[String]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(n) = folder_num(&tx, folder, false)? {
            for id in ids {
                tx.prepare_cached("DELETE FROM mail WHERE id = ?1 AND folder = ?2")?.execute(params![id, n])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// A stored message read or unread elsewhere (its JSON's `IsRead`).
    pub fn set_mail_read(&self, id: &str, read: bool) -> Result<()> {
        let conn = self.conn();
        let raw: Option<Vec<u8>> = conn.query_row("SELECT raw FROM mail WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        if let Some(raw) = raw {
            let mut v: Value = serde_json::from_slice(&unpack(&raw)?)?;
            v["IsRead"] = Value::Bool(read);
            conn.execute("UPDATE mail SET raw = ?2 WHERE id = ?1", params![id, pack(&v)])?;
        }
        Ok(())
    }

    /// A folder forgotten: read again from nothing.
    pub fn forget_mail(&self, folder: &str) -> Result<()> {
        let conn = self.conn();
        if let Some(n) = folder_num(&conn, folder, false)? {
            conn.execute("DELETE FROM mail WHERE folder = ?1", [n])?;
        }
        Ok(())
    }

    /// A folder's stored messages, the newest first.
    pub fn mail_in(&self, folder: &str) -> Result<Vec<Value>> {
        let conn = self.conn();
        let Some(n) = folder_num(&conn, folder, false)? else { return Ok(Vec::new()) };
        let mut st = conn.prepare("SELECT raw FROM mail WHERE folder = ?1 ORDER BY received DESC")?;
        let rows = st.query_map([n], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            out.push(serde_json::from_slice(&unpack(&raw?)?)?);
        }
        Ok(out)
    }

    /// A page of a folder's threads, the newest first (by their newest
    /// message): every stored message of the `top` threads after the
    /// first `skip`, in any order. Only those are opened.
    pub fn mail_page(&self, folder: &str, skip: usize, top: usize) -> Result<Vec<Value>> {
        let conn = self.conn();
        let Some(n) = folder_num(&conn, folder, false)? else { return Ok(Vec::new()) };
        let threads: Vec<i64> = conn
            .prepare_cached(
                "SELECT thread FROM mail WHERE folder = ?1 GROUP BY thread
                 ORDER BY MAX(received) DESC, thread LIMIT ?2 OFFSET ?3",
            )?
            .query_map(params![n, top as i64, skip as i64], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        let mut st = conn.prepare_cached("SELECT raw FROM mail WHERE folder = ?1 AND thread = ?2")?;
        let mut out = Vec::new();
        for t in threads {
            for raw in st.query_map(params![n, t], |r| r.get::<_, Vec<u8>>(0))? {
                out.push(serde_json::from_slice(&unpack(&raw?)?)?);
            }
        }
        Ok(out)
    }

    /// Chat messages older than `before` (ms) forgotten, with their search
    /// rows and old versions; your own chats ("48:": notes, saved…) keep
    /// theirs. A chat's chain that went below is cut there (`chatsvc::CUT`):
    /// paging past it reads Teams again. A few thousand at a time, so the
    /// apps reading the cache meanwhile don't wait. How many went.
    pub fn prune_messages(&self, before: u64) -> Result<usize> {
        const OWN: &str = "SELECT n FROM convs WHERE id LIKE '48:%'";
        let before = before as i64;
        let mut gone = 0;
        loop {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            let rows: Vec<i64> = tx
                .prepare_cached(&format!("SELECT rowid FROM messages WHERE id < ?1 AND conv NOT IN ({OWN}) LIMIT 5000"))?
                .query_map([before], |r| r.get(0))?
                .collect::<std::result::Result<_, _>>()?;
            for rowid in &rows {
                tx.prepare_cached("DELETE FROM search WHERE rowid = ?1")?.execute([rowid])?;
                tx.prepare_cached("DELETE FROM messages WHERE rowid = ?1")?.execute([rowid])?;
            }
            tx.commit()?;
            gone += rows.len();
            if rows.len() < 5000 {
                break;
            }
        }
        let conn = self.conn();
        conn.execute(&format!("DELETE FROM message_versions WHERE id < ?1 AND conv NOT IN ({OWN})"), [before])?;
        conn.execute(
            "UPDATE chains SET floor = ?1, link = ?2 WHERE floor < ?1 AND conv NOT LIKE '48:%'",
            params![before, crate::chatsvc::CUT],
        )?;
        Ok(gone)
    }

    /// E-mails received before `before` (ms) forgotten. How many.
    pub fn prune_mail(&self, before: i64) -> Result<usize> {
        Ok(self.conn().execute("DELETE FROM mail WHERE received < ?1", [before])?)
    }

    /// The file's space by what holds it: ("chats" | "mail" | "calendar" |
    /// "other" | "free", bytes), the free pages being what was dropped and
    /// not yet given back (`compact`).
    pub fn usage(&self) -> Result<Vec<(&'static str, u64)>> {
        let conn = self.conn();
        let mut out: Vec<(&'static str, u64)> = vec![("chats", 0), ("mail", 0), ("calendar", 0), ("other", 0)];
        let mut st = conn.prepare("SELECT name, SUM(pgsize) FROM dbstat GROUP BY name")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (name, bytes) = row?;
            let name = name.strip_prefix("sqlite_autoindex_").unwrap_or(&name);
            let kind = if ["messages", "message_versions", "search", "conversations", "convs", "chains"].iter().any(|t| name.starts_with(t)) {
                0
            } else if name.starts_with("mail") {
                1
            } else if name.starts_with("events") {
                2
            } else {
                3
            };
            out[kind].1 += bytes as u64;
        }
        let free: i64 = conn.query_row("SELECT freelist_count * page_size FROM pragma_freelist_count, pragma_page_size", [], |r| r.get(0))?;
        out.push(("free", free as u64));
        Ok(out)
    }

    /// The space dropped given back to the disk (the file is written again:
    /// about a second for 300 MB).
    pub fn compact(&self) -> Result<()> {
        self.conn().execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    /// The stored events that overlap `[from, to)` (ms), by start.
    pub fn events(&self, from: i64, to: i64) -> Result<Vec<Value>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut st = conn.prepare("SELECT raw FROM events WHERE start < ?2 AND end > ?1 ORDER BY start")?;
        let rows = st.query_map(rusqlite::params![from, to], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            out.push(serde_json::from_slice(&unpack(&raw?)?)?);
        }
        Ok(out)
    }

    pub fn put_conversations(&self, raws: &[Value]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut put =
                tx.prepare_cached("INSERT OR REPLACE INTO conversations (id, last_ms, raw) VALUES (?1, ?2, ?3)")?;
            for raw in raws {
                let Some(id) = raw["id"].as_str() else { continue };
                let last = ms(&raw["lastMessage"]["id"]).unwrap_or(0);
                put.execute(params![id, last, pack(raw)])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Sets one property of a stored conversation, as the service will have
    /// it after a change made here (mute, hide), so the list shows it now.
    pub fn set_conversation_property(&self, id: &str, name: &str, value: Value) -> Result<()> {
        let conn = self.conn();
        let raw: Option<Vec<u8>> =
            conn.query_row("SELECT raw FROM conversations WHERE id = ?1", params![id], |r| r.get(0)).optional()?;
        let Some(raw) = raw else { return Ok(()) };
        let mut v: Value = serde_json::from_slice(&unpack(&raw)?)?;
        if !v["properties"].is_object() {
            v["properties"] = Value::Object(Default::default());
        }
        v["properties"][name] = value;
        conn.execute("UPDATE conversations SET raw = ?2 WHERE id = ?1", params![id, pack(&v)])?;
        Ok(())
    }

    /// One stored conversation.
    pub fn conversation(&self, id: &str) -> Result<Option<Conversation>> {
        let raw: Option<Vec<u8>> =
            self.conn().query_row("SELECT raw FROM conversations WHERE id = ?1", params![id], |r| r.get(0)).optional()?;
        raw.map(|r| Ok(serde_json::from_slice(&unpack(&r)?)?)).transpose()
    }

    /// The `limit` most recently active stored conversations, newest first.
    pub fn conversations(&self, limit: u32) -> Result<Vec<Conversation>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached("SELECT raw FROM conversations ORDER BY last_ms DESC LIMIT ?1")?;
        let rows = q.query_map([limit], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            if let Ok(c) = serde_json::from_slice(&unpack(&raw?)?) {
                out.push(c);
            }
        }
        Ok(out)
    }

    /// Up to `limit` stored messages of `conv` older than `before` (all
    /// when `None`), the newest ones; returned oldest first.
    pub fn messages_before(&self, conv: &str, before: Option<u64>, limit: u32) -> Result<Vec<Message>> {
        let conn = self.conn();
        let Some(conv) = self.num(&conn, conv, false)? else { return Ok(Vec::new()) };
        let mut q = conn.prepare_cached(
            "SELECT raw FROM messages WHERE conv = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3",
        )?;
        let before = before.map_or(i64::MAX, |b| b as i64);
        let rows = q.query_map(params![conv, before, limit], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            if let Ok(m) = serde_json::from_slice(&unpack(&raw?)?) {
                out.push(m);
            }
        }
        out.reverse();
        Ok(out)
    }

    /// Up to `limit` stored messages of `conv` newer than `after`, the
    /// oldest ones; returned oldest first. For a front-end that lets go of
    /// what scrolled away and reads it back on the way down.
    pub fn messages_after(&self, conv: &str, after: u64, limit: u32) -> Result<Vec<Message>> {
        let conn = self.conn();
        let Some(conv) = self.num(&conn, conv, false)? else { return Ok(Vec::new()) };
        let mut q = conn.prepare_cached(
            "SELECT raw FROM messages WHERE conv = ?1 AND id > ?2 ORDER BY id LIMIT ?3",
        )?;
        let rows = q.query_map(params![conv, after as i64, limit], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            if let Ok(m) = serde_json::from_slice(&unpack(&raw?)?) {
                out.push(m);
            }
        }
        Ok(out)
    }

    /// Earlier versions of a message, oldest first (not the current one).
    pub fn versions(&self, conv: &str, id: u64) -> Result<Vec<Message>> {
        let id = id as i64;
        let conn = self.conn();
        let Some(conv) = self.num(&conn, conv, false)? else { return Ok(Vec::new()) };
        let mut q = conn.prepare_cached(
            "SELECT raw FROM message_versions WHERE conv = ?1 AND id = ?2 ORDER BY version",
        )?;
        let rows = q.query_map(params![conv, id], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            if let Ok(m) = serde_json::from_slice(&unpack(&raw?)?) {
                out.push(m);
            }
        }
        Ok(out)
    }

    /// Keeps `m` (as this client shows it) among the earlier versions of
    /// its message: an edit made before the sync saw the message would
    /// otherwise have no history. A version already kept is left alone.
    pub fn keep_version(&self, conv: &str, m: &crate::chatsvc::Message) -> Result<()> {
        let Some(id) = m.id.as_deref().and_then(|i| i.parse::<i64>().ok()) else { return Ok(()) };
        let prop = |k: &str| m.properties.get(k).and_then(|v| v.as_str()).and_then(|v| v.parse::<i64>().ok());
        // a local edit keeps the version it was made from: its edit time
        // tells the versions apart
        let version = prop("edittime").or_else(|| m.version.as_deref().and_then(|v| v.parse().ok())).unwrap_or(id);
        let mut properties = m.properties.clone();
        if let Some(p) = properties.as_object_mut() {
            p.remove("ttuyrmsh");
        }
        let raw = serde_json::json!({
            "id": id.to_string(),
            "conversationid": conv,
            "version": version.to_string(),
            "messagetype": m.messagetype,
            "content": m.content,
            "from": m.from,
            "imdisplayname": m.imdisplayname,
            "originalarrivaltime": m.originalarrivaltime,
            "composetime": m.composetime,
            "clientmessageid": m.clientmessageid,
            "properties": properties,
        });
        let conn = self.conn();
        let Some(conv) = self.num(&conn, conv, true)? else { return Ok(()) };
        conn.execute(
            "INSERT OR IGNORE INTO message_versions (conv, id, version, raw) VALUES (?1, ?2, ?3, ?4)",
            params![conv, id, version, pack(&raw)],
        )?;
        Ok(())
    }

    /// Id of the newest stored message of `conv`.
    pub fn newest_id(&self, conv: &str) -> Result<Option<u64>> {
        let conn = self.conn();
        let Some(conv) = self.num(&conn, conv, false)? else { return Ok(None) };
        let id: Option<i64> = conn.query_row("SELECT max(id) FROM messages WHERE conv = ?1", [conv], |r| r.get(0))?;
        Ok(id.map(|i| i as u64))
    }

    pub fn chain(&self, conv: &str) -> Result<Option<Chain>> {
        Ok(self
            .conn()
            .query_row("SELECT floor, link FROM chains WHERE conv = ?1", [conv], |r| {
                Ok(Chain { floor: r.get::<_, i64>(0)? as u64, link: r.get(1)? })
            })
            .optional()?)
    }

    pub fn set_chain(&self, conv: &str, chain: &Chain) -> Result<()> {
        self.conn().execute(
            "INSERT OR REPLACE INTO chains (conv, floor, link) VALUES (?1, ?2, ?3)",
            params![conv, chain.floor as i64, chain.link],
        )?;
        Ok(())
    }

    /// Forget that `conv` is complete down to some point (a hole may have
    /// opened above it); the next latest page starts a new chain.
    pub fn break_chain(&self, conv: &str) -> Result<()> {
        self.conn().execute("DELETE FROM chains WHERE conv = ?1", [conv])?;
        Ok(())
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    /// Every meta key that starts with `prefix` gone.
    pub fn del_meta_prefix(&self, prefix: &str) -> Result<()> {
        self.conn().execute("DELETE FROM meta WHERE substr(key, 1, length(?1)) = ?1", [prefix])?;
        Ok(())
    }

    /// Chat messages ("chats") or e-mails ("mail") by day, oldest first:
    /// what each day holds now, and the most it ever held (remembered
    /// here as it is read). Bytes as stored (compressed), without indexes.
    pub fn sizes(&self, kind: &str) -> Result<Vec<DaySize>> {
        let now: Vec<(i64, i64)> = {
            let conn = self.conn();
            let sql = match kind {
                "chats" => "SELECT id / 86400000, SUM(length(raw)) FROM messages WHERE id > 1000000000000 GROUP BY 1",
                "mail" => "SELECT received / 86400000, SUM(length(raw)) FROM mail WHERE received > 0 GROUP BY 1",
                _ => return Err(anyhow!("no such kind: {kind}")),
            };
            let mut st = conn.prepare(sql)?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
            rows
        };
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for (day, bytes) in &now {
            tx.prepare_cached(
                "INSERT INTO sizes (kind, day, bytes) VALUES (?1, ?2, ?3)
                 ON CONFLICT (kind, day) DO UPDATE SET bytes = MAX(bytes, excluded.bytes)",
            )?
            .execute(params![kind, day, bytes])?;
        }
        let held: HashMap<i64, i64> = now.into_iter().collect();
        let out = tx
            .prepare("SELECT day, bytes FROM sizes WHERE kind = ?1 ORDER BY day")?
            .query_map([kind], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
            .map(|r| r.map(|(day, known)| DaySize { day, held: held.get(&day).copied().unwrap_or(0) as u64, known: known as u64 }))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        tx.commit()?;
        Ok(out)
    }

    pub fn del_meta(&self, key: &str) -> Result<()> {
        self.conn().execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn()
            .execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", [key, value])?;
        Ok(())
    }

    /// Indexes up to `n` stored messages past the last one indexed this way
    /// (stored before the index, or by an older ttuyrmsh); false once none
    /// are left.
    pub fn index_some(&self, n: u32) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let mark: i64 = tx
            .query_row("SELECT value FROM meta WHERE key = 'search_mark'", [], |r| r.get::<_, String>(0))
            .optional()?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let rows: Vec<(i64, Vec<u8>)> = tx
            .prepare_cached("SELECT rowid, raw FROM messages WHERE rowid > ?1 ORDER BY rowid LIMIT ?2")?
            .query_map(params![mark, n], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let Some(&(next, _)) = rows.last() else { return Ok(false) };
        for (rowid, raw) in &rows {
            if let Ok(v) = serde_json::from_slice::<Value>(&unpack(raw)?) {
                index(&tx, *rowid, &v)?;
            }
        }
        tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('search_mark', ?1)", [next.to_string()])?;
        tx.commit()?;
        Ok(true)
    }

    /// Messages whose text has every word of `query` (each as a word start,
    /// accents and case ignored), newest first, with their conversation.
    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<(String, Message)>> {
        self.search_in(query, None, limit)
    }

    /// `search`, in one conversation when `conv` is given.
    pub fn search_in(&self, query: &str, conv: Option<&str>, limit: u32) -> Result<Vec<(String, Message)>> {
        let words: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(|w| format!("\"{w}\"*"))
            .collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT c.id, m.raw FROM search JOIN messages m ON m.rowid = search.rowid JOIN convs c ON c.n = m.conv
             WHERE search MATCH ?1 AND (?3 IS NULL OR c.id = ?3) ORDER BY m.id DESC LIMIT ?2",
        )?;
        let rows = q.query_map(params![words.join(" "), limit, conv], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (conv, raw) = row?;
            if let Ok(m) = serde_json::from_slice(&unpack(&raw)?) {
                out.push((conv, m));
            }
        }
        Ok(out)
    }

    /// (conversations, messages, earlier versions) stored.
    pub fn counts(&self) -> Result<(u64, u64, u64)> {
        let conn = self.conn();
        let n = |t: &str| -> Result<u64> {
            let n: i64 = conn.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))?;
            Ok(n as u64)
        };
        Ok((n("conversations")?, n("messages")?, n("message_versions")?))
    }
}

/// What search finds of a message: its text, a card's text, file names.
/// Deleted and system messages: nothing.
fn search_text(raw: &Value) -> String {
    let Ok(m) = serde_json::from_value::<Message>(raw.clone()) else { return String::new() };
    if !m.is_chat() {
        return String::new();
    }
    // a card's HTML has the message's text in it already
    let mut text = match m.card_html() {
        Some(card) if !m.is_card() => crate::html::to_plain(&card),
        Some(card) => format!("{}\n{}", crate::html::to_plain(m.content.as_deref().unwrap_or("")), crate::html::to_plain(&card)),
        None => crate::html::to_plain(m.content.as_deref().unwrap_or("")),
    };
    for f in m.files() {
        text.push('\n');
        text.push_str(&f.name);
    }
    text
}

/// (Re)indexes one stored message.
fn index(conn: &Connection, rowid: i64, raw: &Value) -> Result<()> {
    conn.prepare_cached("DELETE FROM search WHERE rowid = ?1")?.execute([rowid])?;
    let text = search_text(raw);
    if !text.trim().is_empty() {
        conn.prepare_cached("INSERT INTO search (rowid, text) VALUES (?1, ?2)")?.execute(params![rowid, text])?;
    }
    Ok(())
}

/// Version 2 -> 3: conversations by number, blobs with the dictionary.
/// One transaction; the file is compacted after.
fn from_v2(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute_batch(
        "CREATE TABLE convs (n INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE);
         INSERT OR IGNORE INTO convs (id) SELECT DISTINCT conv FROM messages;
         INSERT OR IGNORE INTO convs (id) SELECT DISTINCT conv FROM message_versions;
         ALTER TABLE messages RENAME TO messages_v2;
         ALTER TABLE message_versions RENAME TO message_versions_v2;
         DROP INDEX IF EXISTS messages_key;
         DROP INDEX IF EXISTS message_versions_key;",
    )?;
    tx.execute_batch(SCHEMA)?;
    let again = |b: Vec<u8>| -> Vec<u8> {
        match inflate(&b, None) {
            Ok(json) => deflate(&json, Some(DICT)),
            Err(_) => b,
        }
    };
    {
        let mut read = tx.prepare(
            "SELECT c.n, m.id, m.version, m.sender, m.type, m.raw FROM messages_v2 m JOIN convs c ON c.id = m.conv",
        )?;
        let mut write =
            tx.prepare("INSERT OR IGNORE INTO messages (conv, id, version, sender, type, raw) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
        let mut rows = read.query([])?;
        while let Some(r) = rows.next()? {
            let (n, id, v, s, t): (i64, i64, i64, Option<String>, Option<String>) =
                (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
            write.execute(params![n, id, v, s, t, again(r.get(5)?)])?;
        }
        let mut read = tx.prepare(
            "SELECT c.n, m.id, m.version, m.raw FROM message_versions_v2 m JOIN convs c ON c.id = m.conv",
        )?;
        let mut write = tx.prepare("INSERT OR IGNORE INTO message_versions (conv, id, version, raw) VALUES (?1, ?2, ?3, ?4)")?;
        let mut rows = read.query([])?;
        while let Some(r) = rows.next()? {
            let (n, id, v): (i64, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
            write.execute(params![n, id, v, again(r.get(3)?)])?;
        }
        let mut read = tx.prepare("SELECT id, raw FROM conversations")?;
        let mut write = tx.prepare("UPDATE conversations SET raw = ?2 WHERE id = ?1")?;
        let all: Vec<(String, Vec<u8>)> = read.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        for (id, raw) in all {
            write.execute(params![id, again(raw)])?;
        }
    }
    tx.execute_batch(&format!(
        "DROP TABLE messages_v2; DROP TABLE message_versions_v2; PRAGMA user_version = {SCHEMA_VERSION};"
    ))?;
    tx.commit()?;
    conn.execute_batch("VACUUM;")?;
    Ok(())
}

/// The number of mail folder `id` (`create`: make one when it has none).
fn folder_num(conn: &Connection, id: &str, create: bool) -> Result<Option<i64>> {
    if create {
        conn.prepare_cached("INSERT OR IGNORE INTO mail_folders (id) VALUES (?1)")?.execute([id])?;
    }
    Ok(conn.prepare_cached("SELECT n FROM mail_folders WHERE id = ?1")?.query_row([id], |r| r.get(0)).optional()?)
}

/// A message's thread, as the list groups them (`mail::threads`): its
/// conversation, or the message alone without one. FNV-1a: the same on
/// every computer and version, unlike std's hasher.
fn thread_of(id: &str, raw: &Value) -> i64 {
    let key = raw["ConversationId"]["Id"].as_str().filter(|c| !c.is_empty()).map_or_else(|| format!("m:{id}"), |c| format!("c:{c}"));
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h as i64
}

/// Mail kept by folder id (text) -> by folder number: one transaction,
/// nothing read again from Outlook; then compacted, to give the space
/// back (about a second for 300 MB; skipped when another app holds the
/// file: what was freed is then reused by what comes).
fn mail_by_number(conn: &mut Connection) -> Result<()> {
    let text: bool = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('mail') WHERE name = 'folder' AND type = 'TEXT'",
        [],
        |r| r.get::<_, i64>(0),
    )? > 0;
    if !text {
        return Ok(());
    }
    let tx = conn.transaction()?;
    tx.execute_batch(
        "ALTER TABLE mail RENAME TO mail_text;
         DROP INDEX IF EXISTS mail_folder;",
    )?;
    tx.execute_batch(MAIL_SCHEMA)?;
    tx.execute_batch("INSERT OR IGNORE INTO mail_folders (id) SELECT DISTINCT folder FROM mail_text;")?;
    {
        let mut read = tx.prepare("SELECT m.id, f.n, m.received, m.raw FROM mail_text m JOIN mail_folders f ON f.id = m.folder")?;
        let mut write = tx.prepare("INSERT OR REPLACE INTO mail (id, folder, received, thread, raw) VALUES (?1, ?2, ?3, ?4, ?5)")?;
        let mut rows = read.query([])?;
        while let Some(r) = rows.next()? {
            let (id, n, at, raw): (String, i64, i64, Vec<u8>) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
            let v: Value = serde_json::from_slice(&unpack(&raw)?).unwrap_or(Value::Null);
            write.execute(params![id, n, at, thread_of(&id, &v), raw])?;
        }
    }
    tx.execute_batch("DROP TABLE mail_text;")?;
    tx.commit()?;
    // in WAL mode the file is written again through the log: emptied after,
    // or it keeps the size of the whole cache
    let _ = conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);");
    Ok(())
}

/// Compressed size of one value, for measuring.
pub fn packed_len(v: &Value) -> usize {
    pack(v).len()
}


/// What the chat client keeps of what the service sends.
impl Store for Cache {
    fn put_messages(&self, raws: &[Value]) -> Result<()> {
        Cache::put_messages(self, raws)
    }
    fn put_conversations(&self, raws: &[Value]) -> Result<()> {
        Cache::put_conversations(self, raws)
    }
    fn newest_id(&self, conv: &str) -> Result<Option<u64>> {
        Cache::newest_id(self, conv)
    }
    fn chain(&self, conv: &str) -> Result<Option<Chain>> {
        Cache::chain(self, conv)
    }
    fn set_chain(&self, conv: &str, chain: &Chain) -> Result<()> {
        Cache::set_chain(self, conv, chain)
    }
    fn break_chain(&self, conv: &str) -> Result<()> {
        Cache::break_chain(self, conv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_layer() {
        let c = Cache::in_memory().unwrap();
        c.set_own("nick", "8:orgid:ana", &["Aninha".into()]).unwrap();
        c.set_own("tag", "8:orgid:ana", &["billing".into(), "backend".into(), " ".into()]).unwrap();
        c.set_own("tag", "19:g", &["billing".into()]).unwrap();
        assert_eq!(c.own("tag").unwrap().len(), 3);
        c.set_own("tag", "8:orgid:ana", &["backend".into()]).unwrap();
        assert_eq!(c.own("tag").unwrap(), [("19:g".to_string(), "billing".to_string()), ("8:orgid:ana".into(), "backend".into())]);
        c.set_own("nick", "8:orgid:ana", &[]).unwrap();
        assert!(c.own("nick").unwrap().is_empty());
    }

    #[test]
    fn private_lines_by_chat() {
        let c = Cache::in_memory().unwrap();
        let a = c.add_private("19:a", "me", "is the deploy safe?").unwrap();
        let b = c.add_private("19:a", "claude", "yes").unwrap();
        c.add_private("19:b", "draft", "ok!").unwrap();
        assert!(b.ts > a.ts);
        assert_eq!(c.privates("19:a").unwrap().iter().map(|p| p.role.as_str()).collect::<Vec<_>>(), ["me", "claude"]);
        let marks = c.private_marks().unwrap();
        assert_eq!((marks["19:a"], marks["19:b"]), ((true, false), (false, true)));
        c.remove_private(a.id).unwrap();
        assert_eq!(c.privates("19:a").unwrap().len(), 1);
        assert_eq!(b.frame, None);

        // a frame: a span of messages, its own lines; closing takes them
        let f = c.open_frame("19:a", 500).unwrap();
        c.set_frame_span(f.id, 700, 300).unwrap();
        let line = c.add_frame_line(&f, "me", "what changed here?").unwrap();
        assert_eq!(line.frame, Some(f.id));
        let got = c.frame(f.id).unwrap().unwrap();
        assert_eq!((got.first, got.last, got.span()), (300, 700, "300-700".to_string()));
        c.set_frame_session(f.id, "s-1", "300-700").unwrap();
        assert_eq!(c.frames("19:a").unwrap()[0].session, "s-1");
        assert_eq!(c.privates("19:a").unwrap().len(), 2);
        c.close_frame(f.id).unwrap();
        assert!(c.frames("19:a").unwrap().is_empty() && c.privates("19:a").unwrap().len() == 1);
    }
    use serde_json::json;

    fn raw(conv: &str, id: u64, version: u64, text: &str) -> Value {
        json!({
            "conversationid": conv, "id": id.to_string(), "version": version.to_string(),
            "messagetype": "RichText/Html", "content": text,
            "from": "https://x/v1/users/ME/contacts/8:orgid:a",
            "properties": { "somethingNew": { "kept": true } },
        })
    }

    fn texts(v: &[Message]) -> Vec<String> {
        v.iter().map(|m| m.content.clone().unwrap_or_default()).collect()
    }

    fn found(c: &Cache, q: &str) -> Vec<Message> {
        c.search(q, 10).unwrap().into_iter().map(|(_, m)| m).collect()
    }

    #[test]
    fn search_words_accents_edits() {
        let c = Cache::in_memory().unwrap();
        c.put_messages(&[
            raw("19:a", 1, 1, "<p>Relatório de ação pronto</p>"),
            raw("19:b", 2, 2, "<p>o relatorio sai amanhã</p>"),
            raw("19:a", 3, 3, "<p>nada a ver</p>"),
        ])
        .unwrap();
        // every word, as a word start, accents ignored; newest first
        assert_eq!(texts(&found(&c, "relat")), ["<p>o relatorio sai amanhã</p>", "<p>Relatório de ação pronto</p>"]);
        assert_eq!(texts(&found(&c, "acao RELATORIO")), ["<p>Relatório de ação pronto</p>"]);
        assert_eq!(c.search("amanha", 10).unwrap()[0].0, "19:b");
        assert!(c.search("  \"*( ", 10).unwrap().is_empty());
        // an edit replaces what is found; a deletion finds nothing
        c.put_messages(&[raw("19:a", 1, 5, "<p>planilha nova</p>")]).unwrap();
        assert!(c.search("acao", 10).unwrap().is_empty());
        assert_eq!(c.search("planilha", 10).unwrap().len(), 1);
        c.put_messages(&[raw("19:a", 1, 6, "")]).unwrap();
        assert!(c.search("planilha", 10).unwrap().is_empty());
        // messages from before the index: filled in steps
        c.conn().execute_batch("DELETE FROM search").unwrap();
        assert!(c.search("relatorio", 10).unwrap().is_empty());
        while c.index_some(1).unwrap() {}
        assert_eq!(c.search("relatorio", 10).unwrap().len(), 1);
        assert!(!c.index_some(1).unwrap());
    }

    #[test]
    fn shared_between_tasks() {
        fn f<T: Send + Sync>() {}
        f::<Cache>();
    }

    #[test]
    fn messages_page_backwards() {
        let c = Cache::in_memory().unwrap();
        let all: Vec<Value> = (1..=10).map(|i| raw("a", i, i, &format!("m{i}"))).collect();
        c.put_messages(&all).unwrap();
        c.put_messages(&[raw("b", 5, 5, "other chat")]).unwrap();
        assert_eq!(texts(&c.messages_before("a", None, 3).unwrap()), ["m8", "m9", "m10"]);
        assert_eq!(texts(&c.messages_before("a", Some(8), 3).unwrap()), ["m5", "m6", "m7"]);
        assert_eq!(texts(&c.messages_before("a", Some(2), 3).unwrap()), ["m1"]);
        assert_eq!(texts(&c.messages_after("a", 4, 3).unwrap()), ["m5", "m6", "m7"]);
        assert_eq!(texts(&c.messages_after("a", 9, 3).unwrap()), ["m10"]);
        assert!(c.messages_after("a", 10, 3).unwrap().is_empty());
        assert_eq!(c.counts().unwrap(), (0, 11, 0));
    }

    #[test]
    fn newer_versions_replace_and_keep_the_old_one() {
        let c = Cache::in_memory().unwrap();
        c.put_messages(&[raw("a", 1, 1, "first")]).unwrap();
        c.put_messages(&[raw("a", 1, 5, "edited")]).unwrap();
        // an older copy arriving late changes nothing
        c.put_messages(&[raw("a", 1, 3, "stale")]).unwrap();
        c.put_messages(&[raw("a", 1, 5, "edited")]).unwrap();
        assert_eq!(texts(&c.messages_before("a", None, 10).unwrap()), ["edited"]);
        assert_eq!(texts(&c.versions("a", 1).unwrap()), ["first"]);
    }

    #[test]
    fn edits_made_before_the_sync_keep_history() {
        let c = Cache::in_memory().unwrap();
        // what this client sent and shows; the sync never saw it
        let sent: crate::chatsvc::Message = serde_json::from_value(raw("19:a", 1000, 1000, "first")).unwrap();
        c.keep_version("19:a", &sent).unwrap();
        // the edited copy arrives from the server
        c.put_messages(&[raw("19:a", 1000, 2000, "second")]).unwrap();
        let v = c.versions("19:a", 1000).unwrap();
        assert_eq!(v.len(), 1);
        assert!(v[0].content.as_deref().unwrap().contains("first"));
        // kept twice, or seen by the sync too: still one
        c.keep_version("19:a", &sent).unwrap();
        assert_eq!(c.versions("19:a", 1000).unwrap().len(), 1);
    }

    #[test]
    fn raw_json_survives() {
        let c = Cache::in_memory().unwrap();
        let r = raw("a", 1, 1, "x");
        c.put_messages(std::slice::from_ref(&r)).unwrap();
        let m = &c.messages_before("a", None, 1).unwrap()[0];
        assert_eq!(m.properties["somethingNew"]["kept"], true);
        assert!(packed_len(&r) < r.to_string().len());
    }

    #[test]
    fn chains() {
        let c = Cache::in_memory().unwrap();
        assert_eq!(c.chain("a").unwrap(), None);
        assert_eq!(c.newest_id("a").unwrap(), None);
        c.put_messages(&[raw("a", 7, 7, "x"), raw("a", 9, 9, "y")]).unwrap();
        assert_eq!(c.newest_id("a").unwrap(), Some(9));
        let ch = Chain { floor: 7, link: Some("https://x/older".into()) };
        c.set_chain("a", &ch).unwrap();
        assert_eq!(c.chain("a").unwrap(), Some(ch));
        c.break_chain("a").unwrap();
        assert_eq!(c.chain("a").unwrap(), None);
    }

    #[test]
    fn conversations_and_meta() {
        let c = Cache::in_memory().unwrap();
        c.put_conversations(&[
            json!({ "id": "old", "lastMessage": { "id": "100" } }),
            json!({ "id": "new", "lastMessage": { "id": "200" } }),
        ])
        .unwrap();
        let ids: Vec<String> = c.conversations(10).unwrap().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["new", "old"]);
        assert_eq!(c.conversations(1).unwrap().len(), 1);
        c.set_conversation_property("old", "alerts", json!("false")).unwrap();
        c.set_conversation_property("gone", "alerts", json!("false")).unwrap();
        assert!(c.conversations(10).unwrap()[1].is_muted());
        assert!(!c.conversations(10).unwrap()[0].is_muted());
        assert_eq!(c.meta("cursor").unwrap(), None);
        c.set_meta("cursor", "42").unwrap();
        assert_eq!(c.meta("cursor").unwrap().as_deref(), Some("42"));
    }

    #[test]
    fn version_2_is_converted() {
        let dir = std::env::temp_dir().join(format!("ttuyrmsh-cache-v2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cache.db");
        {
            // a version 2 file: text conversation keys, no dictionary
            let conn = Connection::open(&path).unwrap();
            let v2 = SCHEMA.replace("conv    INTEGER", "conv    TEXT");
            let v2 = v2.split("CREATE TABLE IF NOT EXISTS messages").collect::<Vec<_>>();
            let v2 = format!("CREATE TABLE IF NOT EXISTS messages{}", v2[1]);
            conn.execute_batch(&format!("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE conversations (id TEXT PRIMARY KEY, last_ms INTEGER NOT NULL, raw BLOB NOT NULL);
                {v2} PRAGMA user_version = 2;")).unwrap();
            let old = |v: &Value| deflate(&serde_json::to_vec(v).unwrap(), None);
            conn.execute("INSERT INTO messages VALUES ('a', 1, 2, 's', 'Text', ?1)", [old(&raw("a", 1, 2, "now"))]).unwrap();
            conn.execute("INSERT INTO message_versions VALUES ('a', 1, 1, ?1)", [old(&raw("a", 1, 1, "before"))]).unwrap();
            conn.execute("INSERT INTO conversations VALUES ('a', 1, ?1)", [old(&json!({ "id": "a" }))]).unwrap();
            conn.execute("INSERT INTO chains VALUES ('a', 1, NULL)", []).unwrap();
        }
        let c = Cache::open(&path).unwrap();
        assert_eq!(texts(&c.messages_before("a", None, 10).unwrap()), ["now"]);
        assert_eq!(texts(&c.versions("a", 1).unwrap()), ["before"]);
        assert_eq!(c.conversations(10).unwrap()[0].id, "a");
        assert_eq!(c.chain("a").unwrap(), Some(Chain { floor: 1, link: None }));
        c.put_messages(&[raw("a", 3, 3, "new")]).unwrap();
        assert_eq!(texts(&c.messages_before("a", None, 10).unwrap()), ["now", "new"]);
        drop(c);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Converts a copy of a real version 2 cache and reads it all back:
    /// `TTUYRMSH_CACHE_COPY=/path/copy.db cargo test --release -p
    /// ttuyrmsh-core -- --ignored converts_a_copy --nocapture`
    #[test]
    #[ignore]
    fn converts_a_copy() {
        let path = std::path::PathBuf::from(std::env::var("TTUYRMSH_CACHE_COPY").unwrap());
        let before = std::fs::metadata(&path).unwrap().len();
        let t = std::time::Instant::now();
        let c = Cache::open(&path).unwrap();
        let took = t.elapsed();
        let (convs, msgs, versions) = c.counts().unwrap();
        let mut read = 0;
        for conv in c.conversations(100_000).unwrap() {
            read += c.messages_before(&conv.id, None, 1_000_000).unwrap().len();
        }
        let after = std::fs::metadata(&path).unwrap().len();
        eprintln!(
            "converted in {took:.1?}: {convs} chats, {msgs} messages ({read} read back), {versions} versions; {:.1} -> {:.1} MB",
            before as f64 / 1e6,
            after as f64 / 1e6
        );
    }

    #[test]
    fn dictionary_round_trip() {
        let v = raw("19:x@thread.v2", 1, 1, "<p>oi</p>");
        let packed = pack(&v);
        assert!(packed.len() < deflate(&serde_json::to_vec(&v).unwrap(), None).len());
        assert_eq!(serde_json::from_slice::<Value>(&unpack(&packed).unwrap()).unwrap(), v);
        let big = json!({ "content": "x".repeat(100_000) });
        assert_eq!(serde_json::from_slice::<Value>(&unpack(&pack(&big)).unwrap()).unwrap(), big);
    }

    #[test]
    fn file_is_private() {
        let dir = std::env::temp_dir().join(format!("ttuyrmsh-cache-test-{}", std::process::id()));
        let path = dir.join("cache.db");
        let c = Cache::open(&path).unwrap();
        c.put_messages(&[raw("a", 1, 1, "x")]).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        }
        drop(c);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mail_is_kept_by_folder_the_newest_first() {
        let dir = std::env::temp_dir().join(format!("ttuyrmsh-mail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let c = Cache::open(&dir.join("c.db")).unwrap();
        let m = |id: &str| serde_json::json!({ "id": id });
        c.put_mail(&[("a".into(), "F".into(), 1, m("a")), ("b".into(), "F".into(), 3, m("b")), ("c".into(), "G".into(), 2, m("c"))]).unwrap();
        let ids = |f: &str| c.mail_in(f).unwrap().iter().map(|v| v["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(ids("F"), ["b", "a"]);
        // moved: in its new folder only
        c.put_mail(&[("a".into(), "G".into(), 1, m("a"))]).unwrap();
        assert_eq!(ids("F"), ["b"]);
        c.drop_mail("G", &["c".into()]).unwrap();
        assert_eq!(ids("G"), ["a"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pruning_keeps_what_is_recent_and_cuts_the_chain() {
        let c = Cache::in_memory().unwrap();
        let m = |conv: &str, id: u64| serde_json::json!({ "conversationid": conv, "id": id.to_string(), "messagetype": "Text", "content": format!("palavra{id}") });
        c.put_messages(&[m("19:a@thread.v2", 100), m("19:a@thread.v2", 300), m("48:notes", 50)]).unwrap();
        c.set_chain("19:a@thread.v2", &Chain { floor: 100, link: None }).unwrap();
        assert_eq!(c.prune_messages(200).unwrap(), 1);
        let ids = |conv: &str| c.messages_before(conv, None, 10).unwrap().iter().map(|m| m.sort_key().0).collect::<Vec<_>>();
        assert_eq!(ids("19:a@thread.v2"), [300]);
        assert_eq!(ids("48:notes"), [50], "your own notes stay");
        assert_eq!(c.chain("19:a@thread.v2").unwrap(), Some(Chain { floor: 200, link: Some(crate::chatsvc::CUT.into()) }));
        let found: i64 = c.conn().query_row("SELECT COUNT(*) FROM search WHERE search MATCH 'palavra100'", [], |r| r.get(0)).unwrap();
        assert_eq!(found, 0, "its search row went with it");
        c.put_mail(&[("x".into(), "F".into(), 1, serde_json::json!({})), ("y".into(), "F".into(), 9, serde_json::json!({}))]).unwrap();
        assert_eq!(c.prune_mail(5).unwrap(), 1);
        let usage = c.usage().unwrap();
        assert!(usage.iter().any(|(k, b)| *k == "chats" && *b > 0));
        c.compact().unwrap();
    }

    #[test]
    fn a_day_s_size_is_remembered_after_it_went() {
        let c = Cache::in_memory().unwrap();
        let day = 20_000_i64; // 2024-10-03
        let at = |d: i64| (d * 86_400_000 + 3_600_000) as u64;
        let m = |id: u64| serde_json::json!({ "conversationid": "19:a@thread.v2", "id": id.to_string(), "messagetype": "Text", "content": "oi" });
        c.put_messages(&[m(at(day)), m(at(day + 1))]).unwrap();
        let before = c.sizes("chats").unwrap();
        assert_eq!(before.iter().map(|d| d.day).collect::<Vec<_>>(), [day, day + 1]);
        assert!(before.iter().all(|d| d.held > 0 && d.held == d.known));
        c.prune_messages(((day + 1) * 86_400_000) as u64).unwrap();
        let after = c.sizes("chats").unwrap();
        assert_eq!(after[0], DaySize { day, held: 0, known: before[0].known });
        assert_eq!(after[1], before[1]);
    }

    #[test]
    fn mail_kept_by_folder_id_moves_to_folder_numbers() {
        let dir = std::env::temp_dir().join(format!("ttuyrmsh-mailnum-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.db");
        drop(Cache::open(&path).unwrap());
        {
            // as it was: the folder's id on every row
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "DROP TABLE mail; DROP TABLE mail_folders;
                 CREATE TABLE mail (id TEXT PRIMARY KEY, folder TEXT NOT NULL, received INTEGER NOT NULL, raw BLOB NOT NULL);
                 CREATE INDEX mail_folder ON mail (folder, received);",
            )
            .unwrap();
            for (id, folder, at) in [("a", "F", 1), ("b", "F", 3), ("c", "G", 2)] {
                conn.execute("INSERT INTO mail VALUES (?1, ?2, ?3, ?4)", params![id, folder, at, pack(&serde_json::json!({ "id": id }))]).unwrap();
            }
        }
        let c = Cache::open(&path).unwrap();
        let ids = |f: &str| c.mail_in(f).unwrap().iter().map(|v| v["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(ids("F"), ["b", "a"]);
        assert_eq!(ids("G"), ["c"]);
        assert!(ids("H").is_empty());
        let kind: String = c.conn().query_row("SELECT type FROM pragma_table_info('mail') WHERE name = 'folder'", [], |r| r.get(0)).unwrap();
        assert_eq!(kind, "INTEGER");
        // a page of threads: the newest thread first, with all its messages
        c.put_mail(&[("d".into(), "G".into(), 9, serde_json::json!({ "id": "d", "ConversationId": { "Id": "T" } })), ("e".into(), "G".into(), 4, serde_json::json!({ "id": "e", "ConversationId": { "Id": "T" } }))]).unwrap();
        let page = |skip, top| c.mail_page("G", skip, top).unwrap().iter().map(|v| v["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let mut first = page(0, 1);
        first.sort();
        assert_eq!(first, ["d", "e"]);
        assert_eq!(page(1, 5), ["c"]);
        assert!(page(2, 5).is_empty());
        c.forget_mail("F").unwrap();
        assert!(ids("F").is_empty());
        assert_eq!(ids("G"), ["d", "e", "c"]);
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
