use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Key {
    /// Literal, case-sensitive key, up to 128 characters.
    pub key: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Set {
    /// Literal, case-sensitive key, up to 128 characters.
    pub key: String,
    /// Complete JSON value. Use config_unset to remove a setting.
    pub value: Value,
}

#[derive(Serialize, JsonSchema)]
pub struct Setting {
    pub key: String,
    /// Omitted for an unset key. A stored JSON null is returned as null.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

pub fn get(db: &Connection, remote: &str, key: String) -> Result<Setting> {
    super::check_key(&key)?;
    let json: Option<String> = db
        .query_row(
            "SELECT value FROM project_config WHERE remote_url=?1 AND key=?2",
            [remote, &key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(Setting {
        key,
        value: json.as_deref().map(serde_json::from_str).transpose()?,
    })
}

pub fn set(db: &Connection, remote: &str, Set { key, value }: Set) -> Result<Setting> {
    super::check_key(&key)?;
    db.execute(
        "INSERT INTO project_config (remote_url, key, value) VALUES (?1, ?2, ?3)
         ON CONFLICT (remote_url, key) DO UPDATE SET value=excluded.value",
        params![remote, key, serde_json::to_string(&value)?],
    )?;
    Ok(Setting {
        key,
        value: Some(value),
    })
}

pub fn unset(db: &Connection, remote: &str, key: String) -> Result<Setting> {
    super::check_key(&key)?;
    db.execute(
        "DELETE FROM project_config WHERE remote_url=?1 AND key=?2",
        [remote, &key],
    )?;
    Ok(Setting { key, value: None })
}
