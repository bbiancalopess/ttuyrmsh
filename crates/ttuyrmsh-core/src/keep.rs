//! How much the cache keeps, as you chose it (the GUI's Settings ›
//! Storage): the chats' messages and the e-mails of the last so many days
//! (0: all of them), and whether the chats' history is read in the
//! background. Kept in the cache itself, so that every face (GUI, TUI,
//! MCP) follows the same choice.

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::cache::Cache;

const DAY_MS: i64 = 86_400_000;
const CHAT_DAYS: &str = "keep_chat_days";
const MAIL_DAYS: &str = "keep_mail_days";
const HISTORY: &str = "keep_history";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keep {
    /// the chats' messages of the last so many days; 0: all
    pub chat_days: u32,
    /// the e-mails received in the last so many days; 0: all
    pub mail_days: u32,
    /// every chat's history read in the background (`backfill`)
    pub history: bool,
}

impl Default for Keep {
    fn default() -> Self {
        Keep { chat_days: 0, mail_days: 0, history: true }
    }
}

impl Keep {
    pub fn read(cache: &Cache) -> Keep {
        let num = |k: &str| cache.meta(k).ok().flatten().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        Keep {
            chat_days: num(CHAT_DAYS),
            mail_days: num(MAIL_DAYS),
            history: cache.meta(HISTORY).ok().flatten().is_none_or(|v| v != "0"),
        }
    }

    pub fn save(&self, cache: &Cache) -> Result<()> {
        cache.set_meta(CHAT_DAYS, &self.chat_days.to_string())?;
        cache.set_meta(MAIL_DAYS, &self.mail_days.to_string())?;
        cache.set_meta(HISTORY, if self.history { "1" } else { "0" })
    }

    /// The oldest chat message kept (ms), if not all are.
    pub fn chat_floor(&self, now_ms: i64) -> Option<u64> {
        (self.chat_days > 0).then(|| (now_ms - self.chat_days as i64 * DAY_MS).max(0) as u64)
    }

    /// The oldest e-mail kept (ms received), if not all are.
    pub fn mail_floor(&self, now_ms: i64) -> Option<i64> {
        (self.mail_days > 0).then(|| now_ms - self.mail_days as i64 * DAY_MS)
    }
}

/// What a `prune` dropped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Pruned {
    pub messages: usize,
    pub mails: usize,
}

/// Drops what is older than you keep. Run now and then, and when the
/// choice changes; the space goes back to the disk only on `Cache::compact`
/// (meanwhile what comes reuses it).
pub fn prune(cache: &Cache, now_ms: i64) -> Result<Pruned> {
    let keep = Keep::read(cache);
    let messages = match keep.chat_floor(now_ms) {
        Some(f) => cache.prune_messages(f)?,
        None => 0,
    };
    let mails = match keep.mail_floor(now_ms) {
        Some(f) => cache.prune_mail(f)?,
        None => 0,
    };
    Ok(Pruned { messages, mails })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_by_default_and_as_saved() {
        let c = Cache::in_memory().unwrap();
        assert_eq!(Keep::read(&c), Keep::default());
        assert_eq!(Keep::default().chat_floor(10 * DAY_MS), None);
        let k = Keep { chat_days: 3, mail_days: 1, history: false };
        k.save(&c).unwrap();
        assert_eq!(Keep::read(&c), k);
        assert_eq!(k.chat_floor(10 * DAY_MS), Some(7 * DAY_MS as u64));
        assert_eq!(k.mail_floor(10 * DAY_MS), Some(9 * DAY_MS));
    }
}
