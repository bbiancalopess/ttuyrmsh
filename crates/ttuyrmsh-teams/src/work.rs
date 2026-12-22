//! Lists of Jira issues and GitHub issues and pull requests, each from a
//! filter the user pastes: Jira's JQL or GitHub's issues filter, or the
//! address of the page that shows them (it carries the site or the repo).
//!
//! Jira Cloud: `GET {site}/rest/api/3/search/jql` with an API token
//! (Basic, e-mail and token). GitHub: `GET /search/issues` with a token.

use anyhow::{bail, Context, Result};
use base64::Engine;
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Jira,
    Github,
}

impl Source {
    pub fn parse(s: &str) -> Option<Source> {
        match s {
            "jira" => Some(Source::Jira),
            "github" => Some(Source::Github),
            _ => None,
        }
    }
}

/// A list's filter, read: Jira's site (from its address, else the one set)
/// and its JQL; GitHub's search.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub source: Source,
    /// Jira's address ("https://acme.atlassian.net"); none for GitHub
    pub site: Option<String>,
    /// the JQL, or GitHub's search (with the repo of the page it came from)
    pub filter: String,
    /// GitHub's order ("updated", "created", "comments"), and descending
    pub sort: Option<(String, bool)>,
}

/// `text` as pasted: a filter, or the address of the page with it.
pub fn query(source: Source, text: &str) -> Result<Query> {
    let text = text.trim();
    if text.is_empty() {
        bail!("paste a filter or the address of the page");
    }
    let url = url::Url::parse(text).ok().filter(|u| u.scheme().starts_with("http"));
    match source {
        Source::Jira => {
            let Some(u) = url else { return Ok(Query { source, site: None, filter: text.to_string(), sort: None }) };
            let param = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.to_string());
            let site = format!("{}://{}", u.scheme(), u.host_str().context("an address without its site")?);
            // a saved filter (`?filter=10042`) is one in JQL too
            let filter = param("jql").filter(|j| !j.trim().is_empty()).or_else(|| param("filter").filter(|f| f.chars().all(|c| c.is_ascii_digit())).map(|f| format!("filter = {f}")));
            let filter = filter.context("that page has no filter in its address (?jql= or ?filter=)")?;
            Ok(Query { source, site: Some(site), filter, sort: None })
        }
        Source::Github => {
            let (q, repo, kind) = match &url {
                Some(u) => {
                    let q = u.query_pairs().find(|(n, _)| n == "q").map(|(_, v)| v.to_string());
                    let parts: Vec<&str> = u.path_segments().map(|s| s.filter(|p| !p.is_empty()).collect()).unwrap_or_default();
                    match parts.as_slice() {
                        // github.com/issues, github.com/pulls: yours, anywhere
                        [kind] if *kind == "issues" || *kind == "pulls" => (q, None, Some(*kind)),
                        [owner, repo, kind, ..] if *kind == "issues" || *kind == "pulls" => (q, Some(format!("{owner}/{repo}")), Some(*kind)),
                        [owner, repo] => (q, Some(format!("{owner}/{repo}")), None),
                        _ => bail!("that isn't a GitHub page of issues or pull requests"),
                    }
                }
                None => (Some(text.to_string()), None, None),
            };
            // a page without a filter shows the open ones
            let mut q = q.filter(|q| !q.trim().is_empty()).unwrap_or_else(|| if kind == Some("pulls") { "is:pr is:open".into() } else { "is:issue is:open".into() });
            if let Some(repo) = repo {
                q = with_repo(&q, &repo);
            }
            // the page's order is a parameter of the search, not a word in it
            let mut sort = None;
            let words: Vec<&str> = q
                .split_whitespace()
                .filter(|w| match w.strip_prefix("sort:") {
                    Some(s) => {
                        let (by, desc) = s.rsplit_once('-').map_or((s, true), |(by, o)| (by, o != "asc"));
                        sort = Some((by.to_string(), desc));
                        false
                    }
                    None => true,
                })
                .collect();
            Ok(Query { source, site: None, filter: words.join(" "), sort })
        }
    }
}

/// GitHub's search `q` in `repo`, unless it names one: an OR wrapped
/// first, or the repo would bind to its last side only.
pub fn with_repo(q: &str, repo: &str) -> String {
    let q = q.trim();
    if repo.is_empty() || q.split_whitespace().any(|w| w.starts_with("repo:")) {
        return q.to_string();
    }
    // its order stays a word of its own, after
    let (sorts, rest): (Vec<&str>, Vec<&str>) = q.split_whitespace().partition(|w| w.starts_with("sort:"));
    let rest = rest.join(" ");
    let q = if rest.split_whitespace().any(|w| w == "OR") { format!("({rest}) repo:{repo}") } else { format!("{rest} repo:{repo}") };
    sorts.iter().fold(q, |q, s| format!("{q} {s}"))
}

/// Where the user sees the same list: Jira's or GitHub's page.
pub fn web_page(q: &Query, site: Option<&str>) -> Option<String> {
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    match q.source {
        Source::Jira => Some(format!("{}/issues/?jql={}", q.site.as_deref().or(site)?.trim_end_matches('/'), enc(&q.filter))),
        Source::Github => Some(format!("https://github.com/issues?q={}", enc(&q.filter))),
    }
}

/// One issue or pull request, as a list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// "ABC-12", "owner/repo#34"
    pub key: String,
    pub title: String,
    pub url: String,
    /// its status's name ("Em andamento"), "open", "merged"…
    pub status: String,
    /// what kind of status: "todo", "doing", "done", "open", "draft", "merged", "closed"
    pub state: String,
    /// who has it (Jira's assignee) or opened it (GitHub)
    pub who: String,
    pub updated: DateTime<Utc>,
    /// Jira's issue type ("Bug") or "pr", "issue"
    pub kind: String,
}

/// Jira's account: the e-mail and an API token (id.atlassian.com).
pub struct JiraAuth<'a> {
    pub site: &'a str,
    pub email: &'a str,
    pub token: &'a str,
}

/// At most `max` of the list, the service's order.
pub async fn items(http: &Client, q: &Query, jira: Option<JiraAuth<'_>>, github: Option<&str>, max: usize) -> Result<Vec<Item>> {
    match q.source {
        Source::Jira => {
            let auth = jira.context("set your Jira account first")?;
            let site = q.site.as_deref().unwrap_or(auth.site).trim_end_matches('/');
            if site.is_empty() {
                bail!("which Jira? Paste the page's address, or set the site with your account");
            }
            let basic = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", auth.email, auth.token));
            let r = http
                .get(format!("{site}/rest/api/3/search/jql"))
                .query(&[("jql", q.filter.as_str()), ("maxResults", &max.to_string()), ("fields", "summary,status,assignee,updated,issuetype")])
                .header("Authorization", format!("Basic {basic}"))
                .header("Accept", "application/json")
                .send()
                .await
                .context("asking Jira")?;
            let status = r.status();
            let body: Value = r.json().await.unwrap_or(Value::Null);
            if !status.is_success() {
                bail!("Jira: HTTP {}: {}", status.as_u16(), jira_error(&body));
            }
            Ok(body["issues"].as_array().into_iter().flatten().filter_map(|i| jira_item(i, site)).collect())
        }
        Source::Github => {
            let token = github.context("set your GitHub token first")?;
            // the advanced search, as GitHub's own page: AND, OR and parentheses
            let mut query = vec![("q", q.filter.clone()), ("per_page", max.min(100).to_string()), ("advanced_search", "true".into())];
            if let Some((by, desc)) = &q.sort {
                query.push(("sort", by.clone()));
                query.push(("order", if *desc { "desc" } else { "asc" }.into()));
            }
            let r = http
                .get("https://api.github.com/search/issues")
                .query(&query)
                .bearer_auth(token)
                .header("Accept", "application/vnd.github+json")
                .header("User-Agent", "ttuyrmsh")
                .send()
                .await
                .context("asking GitHub")?;
            let status = r.status();
            let body: Value = r.json().await.unwrap_or(Value::Null);
            if !status.is_success() {
                // what it didn't take, in its words ("The listed users cannot be searched…")
                let why = body["errors"].as_array().into_iter().flatten().filter_map(|e| e["message"].as_str()).collect::<Vec<_>>().join("; ");
                bail!("GitHub: HTTP {}: {}{}", status.as_u16(), body["message"].as_str().unwrap_or(""), if why.is_empty() { String::new() } else { format!(": {why}") });
            }
            Ok(body["items"].as_array().into_iter().flatten().filter_map(github_item).collect())
        }
    }
}

fn jira_error(body: &Value) -> String {
    let msgs: Vec<&str> = body["errorMessages"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if msgs.is_empty() {
        body["message"].as_str().unwrap_or("").to_string()
    } else {
        msgs.join("; ")
    }
}

fn jira_item(i: &Value, site: &str) -> Option<Item> {
    let f = &i["fields"];
    let key = i["key"].as_str()?.to_string();
    // "2026-01-02T10:00:00.000-0300"
    let updated = f["updated"].as_str().and_then(|t| DateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S%.3f%z").ok()).map(|t| t.with_timezone(&Utc)).unwrap_or_default();
    Some(Item {
        url: format!("{site}/browse/{key}"),
        title: f["summary"].as_str().unwrap_or("").to_string(),
        status: f["status"]["name"].as_str().unwrap_or("").to_string(),
        state: match f["status"]["statusCategory"]["key"].as_str() {
            Some("done") => "done",
            Some("indeterminate") => "doing",
            _ => "todo",
        }
        .into(),
        who: f["assignee"]["displayName"].as_str().unwrap_or("").to_string(),
        updated,
        kind: f["issuetype"]["name"].as_str().unwrap_or("").to_string(),
        key,
    })
}

fn github_item(i: &Value) -> Option<Item> {
    let repo = i["repository_url"].as_str()?.rsplitn(3, '/').take(2).collect::<Vec<_>>();
    let repo = format!("{}/{}", repo.get(1)?, repo.first()?);
    let pr = i["pull_request"].is_object();
    let state = match (i["state"].as_str(), pr) {
        (Some("open"), true) if i["draft"].as_bool() == Some(true) => "draft",
        (Some("open"), _) => "open",
        (_, true) if i["pull_request"]["merged_at"].is_string() => "merged",
        _ => "closed",
    };
    Some(Item {
        key: format!("{repo}#{}", i["number"].as_u64()?),
        title: i["title"].as_str().unwrap_or("").to_string(),
        url: i["html_url"].as_str()?.to_string(),
        status: state.to_string(),
        state: state.to_string(),
        who: i["user"]["login"].as_str().unwrap_or("").to_string(),
        updated: i["updated_at"].as_str().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc)).unwrap_or_default(),
        kind: if pr { "pr" } else { "issue" }.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_jira_page_gives_its_site_and_filter() {
        let q = query(Source::Jira, "https://acme.atlassian.net/issues/?jql=assignee%20%3D%20currentUser()%20ORDER%20BY%20updated").unwrap();
        assert_eq!((q.site.as_deref(), q.filter.as_str()), (Some("https://acme.atlassian.net"), "assignee = currentUser() ORDER BY updated"));
        let q = query(Source::Jira, "https://acme.atlassian.net/issues/?filter=10042").unwrap();
        assert_eq!(q.filter, "filter = 10042");
        let q = query(Source::Jira, "project = ABC AND status != Done").unwrap();
        assert_eq!((q.site, q.filter.as_str()), (None, "project = ABC AND status != Done"));
        assert!(query(Source::Jira, "https://acme.atlassian.net/browse/ABC-1").is_err());
    }

    #[test]
    fn a_github_page_gives_its_search_with_its_repo() {
        let q = query(Source::Github, "https://github.com/acme/app/issues?q=is%3Aissue+state%3Aopen+label%3Abug+sort%3Aupdated-desc").unwrap();
        assert_eq!(q.filter, "is:issue state:open label:bug repo:acme/app");
        assert_eq!(q.sort, Some(("updated".into(), true)));
        assert_eq!(query(Source::Github, "https://github.com/acme/app/pulls").unwrap().filter, "is:pr is:open repo:acme/app");
        assert_eq!(query(Source::Github, "https://github.com/pulls?q=is%3Aopen+is%3Apr+review-requested%3A%40me").unwrap().filter, "is:open is:pr review-requested:@me");
        assert_eq!(query(Source::Github, "is:pr author:@me").unwrap().filter, "is:pr author:@me");
        let q = query(Source::Github, "https://github.com/acme/app/issues?q=is%3Apr+(label%3A%22%E2%8F%B3+Aguardando%22+OR+author%3A%40me)+sort%3Aupdated-asc").unwrap();
        assert_eq!(q.filter, "(is:pr (label:\"⏳ Aguardando\" OR author:@me)) repo:acme/app");
        assert_eq!(q.sort, Some(("updated".into(), false)));
        assert_eq!(web_page(&query(Source::Github, "is:pr author:@me").unwrap(), None).unwrap(), "https://github.com/issues?q=is%3Apr+author%3A%40me");
    }

    #[test]
    fn items_as_each_service_has_them() {
        let j = json!({ "key": "ABC-7", "fields": { "summary": "Corrigir login", "status": { "name": "Em andamento", "statusCategory": { "key": "indeterminate" } }, "assignee": { "displayName": "Ana Souza" }, "updated": "2026-01-02T10:00:00.000-0300", "issuetype": { "name": "Bug" } } });
        let i = jira_item(&j, "https://acme.atlassian.net").unwrap();
        assert_eq!((i.url.as_str(), i.state.as_str(), i.updated.to_rfc3339().as_str()), ("https://acme.atlassian.net/browse/ABC-7", "doing", "2026-01-02T13:00:00+00:00"));
        let g = json!({ "number": 34, "title": "Nova tela", "html_url": "https://github.com/acme/app/pull/34", "state": "closed", "pull_request": { "merged_at": "2026-01-02T10:00:00Z" }, "user": { "login": "bia" }, "updated_at": "2026-01-02T10:00:00Z", "repository_url": "https://api.github.com/repos/acme/app" });
        let i = github_item(&g).unwrap();
        assert_eq!((i.key.as_str(), i.state.as_str(), i.kind.as_str()), ("acme/app#34", "merged", "pr"));
    }
}
