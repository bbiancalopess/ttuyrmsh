//! Outlook web's own API, as Outlook web calls it: `owa/service.svc`
//! actions (EWS's operations as JSON: FindFolder, FindItem,
//! SyncFolderItems, GetConversationItems, CreateItem, UpdateItem,
//! MoveItem…) and the Substrate search, with the Outlook token the Teams
//! login gets (`OWA.AccessAsUser.All`). Mail goes through here, not Graph:
//! no Graph app limits (MailboxConcurrency), the same doors Outlook web
//! uses. Ids are kept in Graph's (URL-safe) form outside this module.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

const SERVICE: &str = "https://outlook.office.com/owa/service.svc";
const SEARCH: &str = "https://outlook.office.com/search/api/v2/query";

/// A few requests at once, as Outlook web makes them.
static GATE: Semaphore = Semaphore::const_new(4);

fn header() -> Value {
    json!({
        "__type": "JsonRequestHeaders:#Exchange",
        "RequestServerVersion": "V2018_01_08",
        "TimeZoneContext": { "__type": "TimeZoneContext:#Exchange", "TimeZoneDefinition": { "__type": "TimeZoneDefinitionType:#Exchange", "Id": "UTC" } }
    })
}

async fn post(http: &Client, token: &str, url: &str, action: Option<&str>, body: &Value) -> Result<Value> {
    let anchor = crate::mail::anchor(token)?;
    let what = action.unwrap_or("search");
    let _turn = GATE.acquire().await.context("the request queue closed")?;
    for attempt in 0..5u64 {
        let mut req = http.post(url).bearer_auth(token).header("X-AnchorMailbox", &anchor).json(body);
        if let Some(a) = action {
            req = req.header("Action", a);
        }
        let resp = req.send().await.with_context(|| what.to_string())?;
        let status = resp.status();
        // busy: again after what it asks (or a moment)
        if (status.as_u16() == 429 || status.as_u16() == 503) && attempt < 4 {
            let wait = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(1 + attempt).min(10);
            tokio::time::sleep(Duration::from_secs(wait)).await;
            continue;
        }
        let text = resp.text().await.with_context(|| what.to_string())?;
        if !status.is_success() {
            bail!("{what}: {status} {}", text.chars().take(300).collect::<String>());
        }
        return serde_json::from_str(&text).with_context(|| what.to_string());
    }
    bail!("{what}: Outlook stayed busy")
}

/// One action of `service.svc`: `body` is its request's Body (with its
/// `__type`). Returns the response's Body.
pub async fn call(http: &Client, token: &str, action: &str, body: Value) -> Result<Value> {
    let req = json!({ "__type": format!("{action}JsonRequest:#Exchange"), "Header": header(), "Body": body });
    let v = post(http, token, &format!("{SERVICE}?action={action}&app=Mail"), Some(action), &req).await?;
    Ok(v["Body"].clone())
}

/// One of the options' actions (GetInboxRule, GetMailboxAutoReplyConfiguration…):
/// these take their fields beside the Header, not in a Body, and answer
/// whole, saying `WasSuccessful`. `req`: the fields; `{}` for none.
/// Outlook fails these (ExAssertException) for a client without a
/// browser's User-Agent: `http` must be [`crate::chatsvc::http_client`]'s.
pub async fn ask(http: &Client, token: &str, action: &str, mut req: Value) -> Result<Value> {
    if req.as_object().is_some_and(|o| !o.is_empty()) {
        req["Header"] = header();
    }
    let v = post(http, token, &format!("{SERVICE}?action={action}&app=Mail"), Some(action), &req).await?;
    if v["WasSuccessful"] == false {
        bail!("{action}: {} {}", v["ErrorCode"], v["ErrorMessage"].as_str().unwrap_or(""));
    }
    Ok(v)
}

/// The answers of an action (one an item asked), the first error said.
pub fn answers<'a>(body: &'a Value, action: &str) -> Result<Vec<&'a Value>> {
    let items: Vec<&Value> = body["ResponseMessages"]["Items"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    if items.is_empty() {
        // some answer in the body itself (FindPeople)
        if body["ResponseClass"] == "Error" || body.get("ResponseCode").is_some_and(|c| c != "NoError") {
            bail!("{action}: {} {}", body["ResponseCode"].as_str().unwrap_or(""), body["MessageText"].as_str().unwrap_or(""));
        }
        return Ok(vec![body]);
    }
    if let Some(bad) = items.iter().find(|i| i["ResponseClass"] == "Error") {
        bail!("{action}: {} {}", bad["ResponseCode"].as_str().unwrap_or(""), bad["MessageText"].as_str().unwrap_or(""));
    }
    Ok(items)
}

/// The first answer of an action.
pub fn first<'a>(body: &'a Value, action: &str) -> Result<&'a Value> {
    answers(body, action)?.into_iter().next().with_context(|| format!("{action}: no answer"))
}

/// The Substrate search Outlook web's search box uses: mail with these
/// words in every folder, by relevance; each result's `Source`.
pub async fn search(http: &Client, token: &str, q: &str, size: usize) -> Result<Vec<Value>> {
    let body = json!({
        "EntityRequests": [{
            "EntityType": "Message",
            "ContentSources": ["Exchange"],
            "Query": { "QueryString": q },
            "From": 0,
            "Size": size,
        }],
        "Cvid": crate::mail::new_uuid(),
        "Scenario": { "Name": "owa.react" },
    });
    let v = post(http, token, SEARCH, None, &body).await?;
    Ok(v["EntitySets"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|s| s["ResultSets"].as_array().into_iter().flatten())
        .flat_map(|r| r["Results"].as_array().into_iter().flatten())
        .map(|r| r["Source"].clone())
        .collect())
}

pub fn prop(uri: &str) -> Value {
    json!({ "__type": "PropertyUri:#Exchange", "FieldURI": uri })
}

/// A folder by id (Graph's form) or by Outlook's name for it ("inbox").
pub fn folder_ref(id: &str) -> Value {
    if crate::mail::WELL_KNOWN.contains(&id) || matches!(id, "msgfolderroot" | "calendar") {
        json!({ "__type": "DistinguishedFolderId:#Exchange", "Id": id })
    } else {
        json!({ "__type": "FolderId:#Exchange", "Id": crate::mail::owa_id(id) })
    }
}

pub fn item_ref(id: &str) -> Value {
    json!({ "__type": "ItemId:#Exchange", "Id": crate::mail::owa_id(id) })
}

pub fn target(id: &str) -> Value {
    json!({ "__type": "TargetFolderId:#Exchange", "BaseFolderId": folder_ref(id) })
}

pub fn page(offset: usize, n: usize) -> Value {
    json!({ "__type": "IndexedPageView:#Exchange", "BasePoint": "Beginning", "Offset": offset, "MaxEntriesReturned": n })
}

/// Who a message goes to, as EWS writes them.
pub fn mailboxes(list: &[crate::mail::Address]) -> Value {
    json!(list.iter().map(|a| json!({ "__type": "EmailAddress:#Exchange", "Name": a.name, "EmailAddress": a.email, "RoutingType": "SMTP" })).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_said_and_answers_found() {
        let ok = json!({ "ResponseMessages": { "Items": [{ "ResponseClass": "Success", "ResponseCode": "NoError", "x": 1 }] } });
        assert_eq!(first(&ok, "A").unwrap()["x"], 1);
        let bad = json!({ "ResponseMessages": { "Items": [{ "ResponseClass": "Error", "ResponseCode": "ErrorItemNotFound", "MessageText": "gone" }] } });
        assert!(first(&bad, "A").unwrap_err().to_string().contains("ErrorItemNotFound"));
        assert_eq!(folder_ref("inbox")["__type"], "DistinguishedFolderId:#Exchange");
        assert_eq!(folder_ref("AA-B_C=")["Id"], "AA+B/C=");
    }
}
