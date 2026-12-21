//! More of someone's profile than Teams' short one, from the directory
//! (Graph), as Teams' own card shows it: where they work, their phones,
//! their working hours and time zone, who they report to up to the top,
//! and how many report to each.

use anyhow::Result;
use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Value};

const GRAPH: &str = "https://graph.microsoft.com/v1.0";

#[derive(Serialize, Default, Debug)]
pub struct More {
    /// "Work location" (officeLocation)
    pub office: Option<String>,
    /// "Business address": their city, state
    pub city: Option<String>,
    pub phones: Vec<String>,
    pub mobile: Option<String>,
    pub hours: Option<Hours>,
    /// who they report to, the top first
    pub chain: Vec<Boss>,
    /// how many report to them
    pub reports: Option<u64>,
}

#[derive(Serialize, Debug)]
pub struct Hours {
    /// "08:00"
    pub start: String,
    pub end: String,
    /// "monday"…
    pub days: Vec<String>,
    /// the IANA zone when known ("America/Sao_Paulo"), else Windows' name
    pub zone: String,
}

#[derive(Serialize, Debug)]
pub struct Boss {
    pub mri: String,
    pub name: String,
    pub job: Option<String>,
    pub department: Option<String>,
    pub reports: Option<u64>,
}

async fn get(http: &Client, token: &str, url: &str) -> Option<Value> {
    let r = crate::graph::send(http.get(url).bearer_auth(token).header("ConsistencyLevel", "eventual")).await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    r.json().await.ok()
}

async fn reports_of(http: &Client, token: &str, id: &str) -> Option<u64> {
    get(http, token, &format!("{GRAPH}/users/{id}/directReports/$count")).await?.as_u64()
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// Someone of your organization by their MRI ("8:orgid:<id>"); `email`
/// for their working hours. What can't be read stays out (people of
/// other organizations are not in your directory).
pub async fn more(http: &Client, token: &str, mri: &str, email: Option<&str>) -> Result<More> {
    let id = mri.strip_prefix("8:orgid:").unwrap_or(mri).to_string();
    let user = format!("{GRAPH}/users/{id}?$select=officeLocation,city,state,businessPhones,mobilePhone&$expand=manager($levels=max;$select=id,displayName,jobTitle,department)");
    let hours = async {
        let email = email?;
        let r = crate::graph::send(http.post(format!("{GRAPH}/me/calendar/getSchedule")).bearer_auth(token).json(&json!({
            "schedules": [email],
            "startTime": { "dateTime": chrono::Utc::now().format("%Y-%m-%dT%H:00:00").to_string(), "timeZone": "UTC" },
            "endTime": { "dateTime": (chrono::Utc::now() + chrono::Duration::hours(1)).format("%Y-%m-%dT%H:00:00").to_string(), "timeZone": "UTC" },
            "availabilityViewInterval": 60
        })))
        .await
        .ok()?;
        let v: Value = r.json().await.ok()?;
        hours_of(&v["value"][0]["workingHours"])
    };
    let (u, hours, reports) = tokio::join!(get(http, token, &user), hours, reports_of(http, token, &id));
    let mut out = More { hours, reports, ..More::default() };
    let Some(u) = u else { return Ok(out) };
    out.office = text(&u["officeLocation"]);
    out.city = [text(&u["city"]), text(&u["state"])].into_iter().flatten().reduce(|a, b| format!("{a}, {b}"));
    out.phones = u["businessPhones"].as_array().into_iter().flatten().filter_map(text).collect();
    out.mobile = text(&u["mobilePhone"]);
    let mut bosses = Vec::new();
    let mut m = &u["manager"];
    while let Some(bid) = m["id"].as_str() {
        bosses.push((bid.to_string(), m.clone()));
        m = &m["manager"];
    }
    let counts = futures_util::future::join_all(bosses.iter().map(|(bid, _)| reports_of(http, token, bid))).await;
    out.chain = bosses
        .into_iter()
        .zip(counts)
        .rev()
        .map(|((bid, b), reports)| Boss {
            mri: format!("8:orgid:{bid}"),
            name: text(&b["displayName"]).unwrap_or_default(),
            job: text(&b["jobTitle"]),
            department: text(&b["department"]),
            reports,
        })
        .collect();
    Ok(out)
}

fn hours_of(w: &Value) -> Option<Hours> {
    let hm = |v: &Value| v.as_str().map(|s| s.get(..5).unwrap_or(s).to_string());
    let zone = w["timeZone"]["name"].as_str().unwrap_or("");
    Some(Hours {
        start: hm(&w["startTime"])?,
        end: hm(&w["endTime"])?,
        days: w["daysOfWeek"].as_array().into_iter().flatten().filter_map(|d| d.as_str().map(str::to_string)).collect(),
        zone: iana(zone).unwrap_or(zone).to_string(),
    })
}

/// Windows' name of a time zone (as Exchange gives it) as IANA's, for the
/// zones most of us meet; the rest stay as they are.
fn iana(windows: &str) -> Option<&'static str> {
    Some(match windows {
        "E. South America Standard Time" => "America/Sao_Paulo",
        "SA Eastern Standard Time" => "America/Cayenne",
        "Argentina Standard Time" => "America/Buenos_Aires",
        "SA Pacific Standard Time" => "America/Bogota",
        "SA Western Standard Time" => "America/La_Paz",
        "Pacific SA Standard Time" => "America/Santiago",
        "Central Brazilian Standard Time" => "America/Cuiaba",
        "Tocantins Standard Time" => "America/Araguaina",
        "Bahia Standard Time" => "America/Bahia",
        "Eastern Standard Time" => "America/New_York",
        "Central Standard Time" => "America/Chicago",
        "Mountain Standard Time" => "America/Denver",
        "Pacific Standard Time" => "America/Los_Angeles",
        "Central Standard Time (Mexico)" => "America/Mexico_City",
        "GMT Standard Time" => "Europe/London",
        "W. Europe Standard Time" => "Europe/Berlin",
        "Romance Standard Time" => "Europe/Paris",
        "Central Europe Standard Time" => "Europe/Budapest",
        "GTB Standard Time" => "Europe/Bucharest",
        "India Standard Time" => "Asia/Kolkata",
        "China Standard Time" => "Asia/Shanghai",
        "Tokyo Standard Time" => "Asia/Tokyo",
        "UTC" => "UTC",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn working_hours_as_exchange_gives_them() {
        let h = hours_of(&json!({"daysOfWeek":["monday","friday"],"startTime":"08:00:00.0000000","endTime":"17:00:00.0000000","timeZone":{"name":"E. South America Standard Time"}})).unwrap();
        assert_eq!((h.start.as_str(), h.end.as_str(), h.zone.as_str(), h.days.len()), ("08:00", "17:00", "America/Sao_Paulo", 2));
    }
}
