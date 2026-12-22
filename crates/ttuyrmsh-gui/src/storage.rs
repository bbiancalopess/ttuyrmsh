//! Settings › Storage: what this computer keeps and how much room it takes
//! (the cache, by what holds it; the login browser; pictures), how long
//! the chats' messages and the e-mails are kept, whether the chats' history
//! is read in the background, and giving the room back. The choice lives
//! in the cache (`ttuyrmsh_core::keep`): the TUI and the MCP follow it too.

use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Manager};
use ttuyrmsh_core::keep::{self, Keep, Pruned};

use crate::live::err;
use crate::App;

/// How often what is older than you keep is dropped, after a first time
/// a minute after start.
const PRUNE_EVERY: Duration = Duration::from_secs(6 * 3600);

#[derive(Serialize)]
pub struct Storage {
    keep: Keep,
    /// the cache file and its write-ahead log
    file: u64,
    /// the cache by what holds it ("chats", "mail", "calendar", "other",
    /// "free": dropped, not given back yet)
    parts: Vec<(&'static str, u64)>,
    /// the login browser's profile, and what of it is caches
    browser: u64,
    browser_cache: u64,
    /// people's photos and the emoji pictures
    pictures: u64,
    /// the chats' and the e-mails' days, for the picture of what a limit
    /// keeps (what each holds, and what it held once it went)
    chats: History,
    mail: History,
}

#[derive(Serialize)]
pub struct History {
    /// [day since 1970, bytes held, bytes known], oldest first
    days: Vec<(i64, u64, u64)>,
    /// disk bytes per stored byte (indexes, search)
    scale: f64,
}

fn history(cache: &ttuyrmsh_core::cache::Cache, kind: &str) -> Result<History, String> {
    let days = cache.sizes(kind).map_err(err)?;
    let scale = keep::scale(cache, kind, &days);
    Ok(History { days: days.into_iter().map(|d| (d.day, d.held, d.known)).collect(), scale })
}

fn size_of(p: &std::path::Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(p) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| size_of(&e.path())).sum()).unwrap_or(0)
}

#[tauri::command]
pub async fn storage(h: AppHandle) -> Result<Storage, String> {
    let cache = h.state::<App>().cache.clone();
    tokio::task::spawn_blocking(move || {
        let path = ttuyrmsh_core::cache::default_path().map_err(err)?;
        let wal = path.with_extension("db-wal");
        let (browser, browser_cache) = ttuyrmsh_core::browser::profile_size();
        let pics = ttuyrmsh_core::session::cache_dir().map(|d| size_of(&d.join("photos")) + size_of(&d.join("emoji"))).unwrap_or(0);
        Ok(Storage {
            keep: Keep::read(&cache),
            file: size_of(&path) + size_of(&wal),
            parts: cache.usage().map_err(err)?,
            browser,
            browser_cache,
            pictures: pics,
            chats: history(&cache, "chats")?,
            mail: history(&cache, "mail")?,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Your choice saved, and what it no longer keeps dropped now.
#[tauri::command]
pub async fn storage_keep(h: AppHandle, keep: Keep) -> Result<Pruned, String> {
    let cache = h.state::<App>().cache.clone();
    // e-mail kept longer: the folders read again from nothing, the mail
    // dropped coming back (and what is still too old going again)
    let was = Keep::read(&cache);
    let wider = |new: u32, old: u32| old > 0 && (new == 0 || new > old);
    if wider(keep.mail_days, was.mail_days) || wider(keep.mail_mb, was.mail_mb) {
        cache.del_meta_prefix("owa_sync:").map_err(err)?;
    }
    keep.save(&cache).map_err(err)?;
    tokio::task::spawn_blocking(move || keep::prune(&cache, chrono::Utc::now().timestamp_millis()))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)
}

/// What is older than you keep dropped, and the room given back to the
/// disk: the bytes the cache file shrank by.
#[tauri::command]
pub async fn storage_compact(h: AppHandle) -> Result<u64, String> {
    let cache = h.state::<App>().cache.clone();
    tokio::task::spawn_blocking(move || {
        let path = ttuyrmsh_core::cache::default_path().map_err(err)?;
        let before = size_of(&path);
        keep::prune(&cache, chrono::Utc::now().timestamp_millis()).map_err(err)?;
        cache.compact().map_err(err)?;
        Ok(before.saturating_sub(size_of(&path)))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The login browser's caches emptied (you stay logged in): the bytes.
#[tauri::command]
pub async fn storage_clear_browser() -> Result<u64, String> {
    tokio::task::spawn_blocking(ttuyrmsh_core::browser::clear_caches).await.map_err(|e| e.to_string())?.map_err(err)
}

/// Drops what is older than you keep, now and then.
pub fn start(h: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        loop {
            let cache = h.state::<App>().cache.clone();
            match tokio::task::spawn_blocking(move || keep::prune(&cache, chrono::Utc::now().timestamp_millis())).await {
                Ok(Ok(p)) if p.messages + p.mails > 0 => eprintln!("ttuyrmsh-gui: storage: dropped {} messages, {} e-mails", p.messages, p.mails),
                Ok(Err(e)) => eprintln!("ttuyrmsh-gui: storage: {e:#}"),
                _ => {}
            }
            tokio::time::sleep(PRUNE_EVERY).await;
        }
    });
}
