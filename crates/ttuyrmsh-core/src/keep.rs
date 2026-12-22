//! How much the cache keeps, as you chose it (the GUI's Settings ›
//! Storage): the chats' messages and the e-mails of the last so many days,
//! or up to so many MB (the newest; 0: no limit), and whether the chats'
//! history is read in the background. Kept in the cache itself, so that every face (GUI, TUI,
//! MCP) follows the same choice.

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::cache::{Cache, DaySize};

const DAY_MS: i64 = 86_400_000;
const CHAT_DAYS: &str = "keep_chat_days";
const MAIL_DAYS: &str = "keep_mail_days";
const HISTORY: &str = "keep_history";
const CHAT_MB: &str = "keep_chat_mb";
const MAIL_MB: &str = "keep_mail_mb";
/// where the last `prune` cut the chats by size (ms), for the backfill
const CHAT_CUT: &str = "keep_chat_cut";
const MB: u64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keep {
    /// the chats' messages of the last so many days; 0: all
    pub chat_days: u32,
    /// the e-mails received in the last so many days; 0: all
    pub mail_days: u32,
    /// every chat's history read in the background (`backfill`)
    pub history: bool,
    /// the newest chat messages up to so many MB on the disk; 0: no limit
    #[serde(default)]
    pub chat_mb: u32,
    /// the newest e-mails up to so many MB on the disk; 0: no limit
    #[serde(default)]
    pub mail_mb: u32,
}

impl Default for Keep {
    fn default() -> Self {
        Keep { chat_days: 0, mail_days: 0, history: true, chat_mb: 0, mail_mb: 0 }
    }
}

impl Keep {
    pub fn read(cache: &Cache) -> Keep {
        let num = |k: &str| cache.meta(k).ok().flatten().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        Keep {
            chat_days: num(CHAT_DAYS),
            mail_days: num(MAIL_DAYS),
            history: cache.meta(HISTORY).ok().flatten().is_none_or(|v| v != "0"),
            chat_mb: num(CHAT_MB),
            mail_mb: num(MAIL_MB),
        }
    }

    pub fn save(&self, cache: &Cache) -> Result<()> {
        cache.set_meta(CHAT_DAYS, &self.chat_days.to_string())?;
        cache.set_meta(MAIL_DAYS, &self.mail_days.to_string())?;
        cache.set_meta(CHAT_MB, &self.chat_mb.to_string())?;
        cache.set_meta(MAIL_MB, &self.mail_mb.to_string())?;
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

/// Where a size limit cuts: walking back from today, the newest days kept
/// while their bytes (as known, times `scale`: stored to on the disk) fit
/// in `limit`; the first day kept (ms), `None` when all fit.
pub fn size_floor(days: &[DaySize], limit: u64, scale: f64) -> Option<i64> {
    let mut sum = 0.0;
    for d in days.iter().rev() {
        sum += d.known as f64 * scale;
        if sum > limit as f64 {
            return Some((d.day + 1) * DAY_MS);
        }
    }
    None
}

/// Disk bytes per stored byte of a kind ("chats" | "mail"): its tables
/// and indexes (search's too) over its messages' own bytes.
pub fn scale(cache: &Cache, kind: &str, days: &[DaySize]) -> f64 {
    let held: u64 = days.iter().map(|d| d.held).sum();
    let disk = cache.usage().ok().and_then(|u| u.into_iter().find(|(k, _)| *k == kind)).map_or(0, |(_, b)| b);
    if held == 0 || disk == 0 { 1.0 } else { disk as f64 / held as f64 }
}

/// The oldest chat message kept (ms), by time and by size (the size's as
/// the last `prune` found it).
pub fn chat_cut(cache: &Cache, now_ms: i64) -> Option<u64> {
    let keep = Keep::read(cache);
    let by_size = (keep.chat_mb > 0).then(|| cache.meta(CHAT_CUT).ok().flatten().and_then(|v| v.parse::<u64>().ok())).flatten();
    keep.chat_floor(now_ms).max(by_size)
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
    let by_size = |kind: &str, mb: u32| -> Result<Option<i64>> {
        if mb == 0 {
            return Ok(None);
        }
        let days = cache.sizes(kind)?;
        Ok(size_floor(&days, mb as u64 * MB, scale(cache, kind, &days)))
    };
    let chat_size = by_size("chats", keep.chat_mb)?;
    match chat_size {
        Some(f) => cache.set_meta(CHAT_CUT, &f.to_string())?,
        None => cache.del_meta(CHAT_CUT)?,
    }
    let messages = match keep.chat_floor(now_ms).max(chat_size.map(|f| f as u64)) {
        Some(f) => cache.prune_messages(f)?,
        None => 0,
    };
    let mails = match keep.mail_floor(now_ms).max(by_size("mail", keep.mail_mb)?) {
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
        let k = Keep { chat_days: 3, mail_days: 1, history: false, chat_mb: 0, mail_mb: 250 };
        k.save(&c).unwrap();
        assert_eq!(Keep::read(&c), k);
        assert_eq!(k.chat_floor(10 * DAY_MS), Some(7 * DAY_MS as u64));
        assert_eq!(k.mail_floor(10 * DAY_MS), Some(9 * DAY_MS));
    }

    #[test]
    fn a_size_keeps_the_newest_days_that_fit() {
        let d = |day, known| DaySize { day, held: known, known };
        let days = [d(1, 50), d(2, 30), d(3, 20)];
        assert_eq!(size_floor(&days, 100, 1.0), None);
        assert_eq!(size_floor(&days, 60, 1.0), Some(2 * DAY_MS), "days 3 and 2 fit, day 1 does not");
        assert_eq!(size_floor(&days, 60, 2.0), Some(3 * DAY_MS), "on the disk it is twice: day 3 only");
    }
}
