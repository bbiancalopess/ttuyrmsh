//! Your Teams settings that Teams keeps for your account, not per device:
//! read receipts, the chat list's previews and the messages' density.
//! They are your user's properties in the chat service, as Teams web
//! reads and writes them (docs/settings-sync.md): a change made in Teams
//! shows here and one made here shows in Teams.

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

use crate::chatsvc::ChatClient;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct TeamsSettings {
    /// others see when you read their messages (and you theirs)
    pub read_receipts: bool,
    /// the chat list shows each chat's last message
    pub previews: bool,
    /// compact messages (Teams' "Compact"), else comfy
    pub compact: bool,
}

const PROPERTIES: &str = "/v1/users/ME/properties";
/// the new Teams' list options: one JSON text, written whole
const LIST: &str = "simpleCollabUserSettings";

fn parse(p: &Value) -> TeamsSettings {
    let list: Value = p[LIST].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
    TeamsSettings {
        // Teams' default, when you never changed it, is on
        read_receipts: p["readReceiptsEnabled"].as_str() != Some("false") && p["readReceiptsEnabled"] != false,
        previews: list["hasUserEnabledMessagePreviews"].as_bool().unwrap_or(false),
        compact: p["messageDensity"].as_str().is_some_and(|d| d.eq_ignore_ascii_case("compact")),
    }
}

impl ChatClient {
    pub async fn teams_settings(&self) -> Result<TeamsSettings> {
        Ok(parse(&self.get_json(PROPERTIES).await?))
    }

    /// Changes one: `key` read_receipts, previews or compact.
    pub async fn set_teams_setting(&self, key: &str, on: bool) -> Result<()> {
        let (name, value) = match key {
            "read_receipts" => ("readReceiptsEnabled", Value::from(on.to_string())),
            "compact" => ("messageDensity", Value::from(if on { "COMPACT" } else { "COMFY" })),
            "previews" => {
                // the rest of that text stays as Teams has it
                let p = self.get_json(PROPERTIES).await?;
                let mut list: Value = p[LIST].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| json!({}));
                list.as_object_mut().context("Teams' list options")?.insert("hasUserEnabledMessagePreviews".into(), Value::from(on));
                (LIST, Value::from(serde_json::to_string(&list)?))
            }
            _ => bail!("not a Teams setting we change: {key}"),
        };
        self.put_ok(&format!("{PROPERTIES}?name={name}"), &json!({ name: value }), key).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_teams_keeps_them() {
        let s = parse(&json!({ "readReceiptsEnabled": "false", "messageDensity": "COMPACT", "simpleCollabUserSettings": "{\"hasUserEnabledMessagePreviews\":true,\"id\":\"x\"}" }));
        assert_eq!(s, TeamsSettings { read_receipts: false, previews: true, compact: true });
        // never changed: Teams' defaults
        assert_eq!(parse(&json!({})), TeamsSettings { read_receipts: true, previews: false, compact: false });
    }
}
