//! Lists of your own of Jira issues and GitHub issues and pull requests,
//! each a section of the chat list (`ui/work.js`), from a filter you paste
//! (`ttuyrmsh_core::work`). The lists and the accounts are kept in the
//! cache's own values (the file only you can read).

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use ttuyrmsh_core::work::{self, Source};

use crate::live::err;
use crate::App;

const LIST: &str = "worklist";
const ACCOUNT: &str = "workaccount";
/// rows a list shows
const MAX: usize = 50;

fn http() -> &'static ttuyrmsh_core::reqwest::Client {
    static HTTP: OnceLock<ttuyrmsh_core::reqwest::Client> = OnceLock::new();
    HTTP.get_or_init(ttuyrmsh_core::chatsvc::http_client)
}

/// One list: a section of its own.
#[derive(Serialize, Deserialize, Clone)]
pub struct WorkList {
    id: String,
    name: String,
    /// "jira" or "github"
    source: String,
    /// as pasted: a filter or a page's address
    filter: String,
    /// GitHub's: the repo it is about ("owner/repo"), if the filter doesn't say
    #[serde(default)]
    repo: String,
}

impl WorkList {
    /// The filter as searched: GitHub's with its repo.
    fn text(&self) -> String {
        let repo = repo_name(&self.repo);
        if self.source != "github" || repo.is_empty() || self.filter.contains("repo:") || self.filter.trim_start().starts_with("http") {
            return self.filter.clone();
        }
        let filter = if self.filter.trim().is_empty() { "is:open" } else { self.filter.trim() };
        format!("{filter} repo:{repo}")
    }
}

/// "owner/repo" from that or GitHub's address of it.
fn repo_name(s: &str) -> String {
    let s = s.trim().trim_end_matches('/').trim_end_matches(".git");
    let s = s.strip_prefix("https://github.com/").or_else(|| s.strip_prefix("github.com/")).unwrap_or(s);
    s.split('/').take(2).collect::<Vec<_>>().join("/")
}

/// Your accounts, without their tokens: what Settings shows.
#[derive(Serialize, Default)]
pub struct Accounts {
    jira_site: String,
    jira_email: String,
    jira_token: bool,
    github_token: bool,
    /// no token of its own, but the gh program's
    github_gh: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct Jira {
    site: String,
    email: String,
    token: String,
}

fn get<T: for<'a> Deserialize<'a>>(app: &App, kind: &str, key: &str) -> Option<T> {
    let all = app.cache.own(kind).ok()?;
    all.into_iter().find(|(k, _)| k == key).and_then(|(_, v)| serde_json::from_str(&v).ok())
}

fn put<T: Serialize>(app: &App, kind: &str, key: &str, v: Option<&T>) -> Result<(), String> {
    let values: Vec<String> = v.map(|v| serde_json::to_string(v).unwrap_or_default()).into_iter().collect();
    app.cache.set_own(kind, key, &values).map_err(err)
}

fn jira(app: &App) -> Option<Jira> {
    get::<Jira>(app, ACCOUNT, "jira").filter(|j| !j.token.is_empty())
}

/// Your own GitHub token, else the gh program's (`gh auth token`).
fn github(app: &App) -> Option<String> {
    get::<String>(app, ACCOUNT, "github").filter(|t| !t.is_empty()).or_else(gh_token)
}

fn gh_token() -> Option<String> {
    let out = std::process::Command::new("gh").args(["auth", "token"]).output().ok()?;
    let t = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !t.is_empty()).then_some(t)
}

#[tauri::command]
pub fn work_lists(h: AppHandle) -> Vec<WorkList> {
    let app = h.state::<App>();
    let mut lists: Vec<WorkList> = app.cache.own(LIST).unwrap_or_default().into_iter().filter_map(|(_, v)| serde_json::from_str(&v).ok()).collect();
    lists.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    lists
}

/// A list made or changed (no id: a new one); its id.
#[tauri::command]
pub fn work_save_list(h: AppHandle, id: Option<String>, name: String, source: String, filter: String, repo: Option<String>) -> Result<String, String> {
    let src = Source::parse(&source).ok_or("a list is of Jira or GitHub")?;
    let repo = repo.map(|r| repo_name(&r)).unwrap_or_default();
    if !repo.is_empty() && !repo.contains('/') {
        return Err("the repository as owner/name".into());
    }
    let name = name.trim();
    if name.is_empty() {
        return Err("name the list".into());
    }
    let id = id.unwrap_or_else(|| format!("{source}-{}", chrono::Utc::now().timestamp_millis()));
    let list = WorkList { id: id.clone(), name: name.to_string(), source, filter: filter.trim().to_string(), repo };
    // read now: a filter that can't be read is said at once
    work::query(src, &list.text()).map_err(err)?;
    put(&h.state::<App>(), LIST, &id, Some(&list))?;
    Ok(id)
}

#[tauri::command]
pub fn work_remove_list(h: AppHandle, id: String) -> Result<(), String> {
    put::<WorkList>(&h.state::<App>(), LIST, &id, None)
}

/// A row of a list.
#[derive(Serialize)]
pub struct ItemRow {
    key: String,
    title: String,
    url: String,
    status: String,
    state: String,
    who: String,
    ms: i64,
    kind: String,
}

/// List `id`'s issues or pull requests now, and where the same list is on
/// the web.
#[tauri::command]
pub async fn work_items(h: AppHandle, id: String) -> Result<(Vec<ItemRow>, Option<String>), String> {
    let app = h.state::<App>();
    let list = get::<WorkList>(&app, LIST, &id).ok_or("that list is gone")?;
    let src = Source::parse(&list.source).ok_or("a list is of Jira or GitHub")?;
    let q = work::query(src, &list.text()).map_err(err)?;
    let j = jira(&app);
    let gh = if src == Source::Github { github(&app) } else { None };
    let auth = j.as_ref().map(|j| work::JiraAuth { site: &j.site, email: &j.email, token: &j.token });
    let items = work::items(http(), &q, auth, gh.as_deref(), MAX).await.map_err(err)?;
    let page = work::web_page(&q, j.as_ref().map(|j| j.site.as_str()));
    let rows = items
        .into_iter()
        .map(|i| ItemRow { key: i.key, title: i.title, url: i.url, status: i.status, state: i.state, who: i.who, ms: i.updated.timestamp_millis(), kind: i.kind })
        .collect();
    Ok((rows, page))
}

/// Your GitHub repositories ("owner/repo"), the latest pushed first: to
/// pick a list's.
#[tauri::command]
pub async fn work_github_repos(h: AppHandle) -> Result<Vec<String>, String> {
    let token = github(&h.state::<App>()).ok_or("set your GitHub token first")?;
    let r = http()
        .get("https://api.github.com/user/repos")
        .query(&[("per_page", "100"), ("sort", "pushed")])
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "ttuyrmsh")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let body: serde_json::Value = r.json().await.map_err(|e| e.to_string())?;
    Ok(body.as_array().into_iter().flatten().filter_map(|r| r["full_name"].as_str().map(str::to_string)).collect())
}

#[tauri::command]
pub fn work_accounts(h: AppHandle) -> Accounts {
    let app = h.state::<App>();
    let j = get::<Jira>(&app, ACCOUNT, "jira").unwrap_or_default();
    let own = get::<String>(&app, ACCOUNT, "github").is_some_and(|t| !t.is_empty());
    Accounts { jira_site: j.site, jira_email: j.email, jira_token: !j.token.is_empty(), github_token: own, github_gh: !own && gh_token().is_some() }
}

/// Jira's account; an empty token keeps the one set.
#[tauri::command]
pub fn work_set_jira(h: AppHandle, site: String, email: String, token: String) -> Result<(), String> {
    let app = h.state::<App>();
    let site = site.trim().trim_end_matches('/');
    let site = if site.is_empty() || site.starts_with("http") { site.to_string() } else { format!("https://{site}") };
    let token = if token.trim().is_empty() { get::<Jira>(&app, ACCOUNT, "jira").map(|j| j.token).unwrap_or_default() } else { token.trim().to_string() };
    put(&app, ACCOUNT, "jira", Some(&Jira { site, email: email.trim().to_string(), token }))
}

/// Your GitHub token; empty: the gh program's again.
#[tauri::command]
pub fn work_set_github(h: AppHandle, token: String) -> Result<(), String> {
    let token = token.trim().to_string();
    put(&h.state::<App>(), ACCOUNT, "github", (!token.is_empty()).then_some(&token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_github_list_searches_its_repo() {
        let l = |filter: &str, repo: &str| WorkList { id: "x".into(), name: "x".into(), source: "github".into(), filter: filter.into(), repo: repo_name(repo) };
        assert_eq!(l("is:pr is:open", "https://github.com/acme/app").text(), "is:pr is:open repo:acme/app");
        assert_eq!(l("", "acme/app").text(), "is:open repo:acme/app");
        assert_eq!(l("is:pr repo:acme/web", "acme/app").text(), "is:pr repo:acme/web");
        assert_eq!(l("is:pr", "").text(), "is:pr");
    }
}
