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
    /// GitHub's: whose account reads it (a login); empty: the first
    #[serde(default)]
    account: String,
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
    /// Jira's accounts, one per site and e-mail
    jira: Vec<JiraAccount>,
    /// GitHub's accounts, each a token
    github: Vec<GithubAccount>,
    /// Claude: an API key set, and whether the claude program is there
    claude_key: bool,
    claude_found: bool,
}

#[derive(Serialize, Clone)]
pub struct GithubAccount {
    login: String,
    /// "token" (pasted in Settings) or "gh" (the gh program's login, when
    /// that login has no token here)
    from: &'static str,
}

#[derive(Serialize, Clone)]
pub struct JiraAccount {
    /// how a list names it
    key: String,
    site: String,
    email: String,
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

/// Jira's accounts with their tokens, by key.
fn jiras(app: &App) -> Vec<(String, Jira)> {
    // the one account of before: under its own key now
    if let Some(old) = get::<Jira>(app, ACCOUNT, "jira") {
        let host = old.site.rsplit('/').next().unwrap_or(&old.site).to_lowercase();
        let key = format!("jira:{host}:{}", old.email.to_lowercase());
        if !old.token.is_empty() && put(app, ACCOUNT, &key, Some(&old)).is_ok() {
            let _ = put::<Jira>(app, ACCOUNT, "jira", None);
        }
    }
    app.cache
        .own(ACCOUNT)
        .unwrap_or_default()
        .into_iter()
        .filter(|(k, _)| k.starts_with("jira:"))
        .filter_map(|(k, v)| Some((k, serde_json::from_str::<Jira>(&v).ok()?)))
        .filter(|(_, j)| !j.token.is_empty())
        .collect()
}

/// A list's Jira account: the one it names, else the one for its site,
/// else the first.
fn jira(app: &App, key: &str, site: Option<&str>) -> Option<Jira> {
    let all = jiras(app);
    let host = |s: &str| s.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_lowercase();
    let at = all.iter().position(|(k, _)| k == key).or_else(|| site.and_then(|s| all.iter().position(|(_, j)| host(&j.site) == host(s)))).unwrap_or(0);
    all.into_iter().nth(at).map(|(_, j)| j)
}

/// GitHub's accounts: the tokens pasted in Settings.
/// GitHub's accounts: the tokens pasted in Settings, then the gh program's
/// logins without one (as Claude without a key runs on claude's login).
fn github_accounts(app: &App) -> Vec<GithubAccount> {
    let mut out: Vec<GithubAccount> = app.cache.own(ACCOUNT).unwrap_or_default().into_iter().filter_map(|(k, _)| k.strip_prefix("github:").map(|l| GithubAccount { login: l.to_string(), from: "token" })).collect();
    let listed: serde_json::Value = gh(&["auth", "status", "--json", "hosts"]).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    for a in listed["hosts"]["github.com"].as_array().into_iter().flatten() {
        if let Some(login) = a["login"].as_str() {
            if !out.iter().any(|x| x.login.eq_ignore_ascii_case(login)) {
                out.push(GithubAccount { login: login.to_string(), from: "gh" });
            }
        }
    }
    out
}

/// The gh program, as you'd run it: its own logins, not a token the
/// environment gives it.
fn gh(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("gh").args(args).env_remove("GH_TOKEN").env_remove("GITHUB_TOKEN").output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

/// Account `login`'s token (empty: the first account's): the one pasted,
/// else gh's for that login.
fn github(app: &App, login: &str) -> Option<String> {
    let login = if login.is_empty() { github_accounts(app).into_iter().next()?.login } else { login.to_string() };
    get::<String>(app, ACCOUNT, &format!("github:{login}")).filter(|t| !t.is_empty()).or_else(|| gh(&["auth", "token", "--user", &login]))
}

async fn github_get(token: &str, path: &str, query: &[(&str, &str)]) -> Result<serde_json::Value, String> {
    let r = http()
        .get(format!("https://api.github.com{path}"))
        .query(query)
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "ttuyrmsh")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = r.status();
    let body: serde_json::Value = r.json().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("GitHub: HTTP {}: {}", status.as_u16(), body["message"].as_str().unwrap_or("")));
    }
    Ok(body)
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
pub fn work_save_list(h: AppHandle, id: Option<String>, name: String, source: String, filter: String, repo: Option<String>, account: Option<String>) -> Result<String, String> {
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
    let list = WorkList { id: id.clone(), name: name.to_string(), source, filter: filter.trim().to_string(), repo, account: account.unwrap_or_default() };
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
    let j = if src == Source::Jira { jira(&app, &list.account, q.site.as_deref()) } else { None };
    let gh = if src == Source::Github { github(&app, &list.account) } else { None };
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
pub async fn work_github_repos(h: AppHandle, account: Option<String>) -> Result<Vec<String>, String> {
    let token = github(&h.state::<App>(), account.as_deref().unwrap_or("")).ok_or("set your GitHub token first")?;
    let body = github_get(&token, "/user/repos", &[("per_page", "100"), ("sort", "pushed")]).await?;
    Ok(body.as_array().into_iter().flatten().filter_map(|r| r["full_name"].as_str().map(str::to_string)).collect())
}

#[tauri::command]
pub fn work_accounts(h: AppHandle) -> Accounts {
    let app = h.state::<App>();
    let jira = jiras(&app).into_iter().map(|(key, j)| JiraAccount { key, site: j.site, email: j.email }).collect();
    let claude_key = get::<String>(&app, ACCOUNT, "claude").is_some_and(|k| !k.is_empty());
    let claude_found = std::process::Command::new("sh").args(["-lc", "command -v claude"]).output().is_ok_and(|o| o.status.success());
    Accounts { jira, github: github_accounts(&app), claude_key, claude_found }
}

/// A Jira account: its site, your e-mail and an API token, checked with
/// Jira; its key.
#[tauri::command]
pub async fn work_add_jira(h: AppHandle, site: String, email: String, token: String) -> Result<String, String> {
    let site = site.trim().trim_end_matches('/');
    let site = if site.starts_with("http") { site.to_string() } else { format!("https://{site}") };
    let (email, token) = (email.trim().to_string(), token.trim().to_string());
    if site.len() <= "https://".len() || email.is_empty() || token.is_empty() {
        return Err("the site, your e-mail and the token".into());
    }
    let basic = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, format!("{email}:{token}"));
    let r = http()
        .get(format!("{site}/rest/api/3/myself"))
        .header("Authorization", format!("Basic {basic}"))
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("Jira didn't take it (HTTP {}): check the site, the e-mail and the token", r.status().as_u16()));
    }
    let host = site.rsplit('/').next().unwrap_or(&site).to_lowercase();
    let key = format!("jira:{host}:{}", email.to_lowercase());
    put(&h.state::<App>(), ACCOUNT, &key, Some(&Jira { site, email, token }))?;
    Ok(key)
}

#[tauri::command]
pub fn work_remove_jira(h: AppHandle, key: String) -> Result<(), String> {
    if !key.starts_with("jira:") {
        return Err("not a Jira account".into());
    }
    put::<Jira>(&h.state::<App>(), ACCOUNT, &key, None)
}

/// A GitHub account by its token: kept under its login, which it returns.
#[tauri::command]
pub async fn work_add_github(h: AppHandle, token: String) -> Result<String, String> {
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err("paste the token".into());
    }
    let me = github_get(&token, "/user", &[]).await?;
    let login = me["login"].as_str().ok_or("GitHub didn't say whose token that is")?.to_string();
    put(&h.state::<App>(), ACCOUNT, &format!("github:{login}"), Some(&token))?;
    Ok(login)
}

/// Claude's Anthropic API key (console.anthropic.com); empty: the claude
/// program's own login again.
#[tauri::command]
pub fn work_set_claude(h: AppHandle, key: String) -> Result<(), String> {
    let key = key.trim().to_string();
    if !key.is_empty() && !key.starts_with("sk-ant-") {
        return Err("that isn't an Anthropic API key (sk-ant-…)".into());
    }
    put(&h.state::<App>(), ACCOUNT, "claude", (!key.is_empty()).then_some(&key))?;
    ttuyrmsh_core::ai::set_api_key((!key.is_empty()).then_some(key));
    Ok(())
}

/// At start: Claude runs with the key set, if one is.
pub(crate) fn load_claude_key(app: &App) {
    ttuyrmsh_core::ai::set_api_key(get::<String>(app, ACCOUNT, "claude"));
}

/// A GitHub account's token, forgotten.
#[tauri::command]
pub fn work_remove_github(h: AppHandle, login: String) -> Result<(), String> {
    put::<String>(&h.state::<App>(), ACCOUNT, &format!("github:{login}"), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_github_list_searches_its_repo() {
        let l = |filter: &str, repo: &str| WorkList { id: "x".into(), name: "x".into(), source: "github".into(), filter: filter.into(), repo: repo_name(repo), account: String::new() };
        assert_eq!(l("is:pr is:open", "https://github.com/acme/app").text(), "is:pr is:open repo:acme/app");
        assert_eq!(l("", "acme/app").text(), "is:open repo:acme/app");
        assert_eq!(l("is:pr repo:acme/web", "acme/app").text(), "is:pr repo:acme/web");
        assert_eq!(l("is:pr", "").text(), "is:pr");
    }
}
