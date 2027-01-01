use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

pub const ANKI_CONNECT_VERSION: u8 = 6;
pub const DEFAULT_URL: &str = "http://127.0.0.1:8765";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointUrl(String);

impl EndpointUrl {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.chars().any(char::is_whitespace) {
            return Err(format!(
                "invalid AnkiConnect URL '{raw}': URL cannot contain whitespace"
            ));
        }
        let rest = trimmed
            .strip_prefix("http://")
            .ok_or_else(|| format!("invalid AnkiConnect URL '{raw}': expected an http:// URL"))?;
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = if let Some(after_bracket) = authority.strip_prefix('[') {
            after_bracket
                .split_once(']')
                .map(|(h, _)| h)
                .ok_or_else(|| format!("invalid AnkiConnect URL '{raw}': unclosed IPv6 host"))?
        } else {
            authority.split(':').next().unwrap_or("")
        };
        if host.is_empty() {
            return Err(format!("invalid AnkiConnect URL '{raw}': missing host"));
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for EndpointUrl {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for EndpointUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct NonEmpty(String);

impl NonEmpty {
    pub fn parse(raw: &str, label: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(format!("{label} cannot be empty"));
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for NonEmpty {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s, "value")
    }
}

impl fmt::Display for NonEmpty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct TagName(String);

impl TagName {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("tag cannot be empty".to_string());
        }
        if trimmed.chars().any(char::is_whitespace) {
            return Err(format!(
                "invalid tag '{raw}': Anki tags cannot contain whitespace"
            ));
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for TagName {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl<'de> Deserialize<'de> for TagName {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldArg {
    pub name: String,
    pub value: String,
}

impl FromStr for FieldArg {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (name, value) = s
            .split_once('=')
            .ok_or_else(|| format!("invalid field '{s}': expected Name=Value"))?;
        let name = name.trim();
        if name.is_empty() {
            return Err(format!("invalid field '{s}': field name cannot be empty"));
        }
        Ok(Self {
            name: name.to_string(),
            value: value.to_string(),
        })
    }
}

pub fn fields_to_map(fields: Vec<FieldArg>) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for field in fields {
        if map.insert(field.name.clone(), field.value).is_some() {
            return Err(format!("duplicate field '{}'", field.name));
        }
    }
    if map.is_empty() {
        return Err("fields cannot be empty".to_string());
    }
    Ok(map)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawNoteDraft")]
pub struct NoteDraft {
    pub deck: NonEmpty,
    pub model: NonEmpty,
    pub fields: BTreeMap<String, String>,
    pub tags: Vec<TagName>,
    pub allow_duplicate: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNoteDraft {
    #[serde(alias = "deckName")]
    deck: String,
    #[serde(alias = "modelName")]
    model: String,
    fields: BTreeMap<String, String>,
    #[serde(default)]
    tags: Vec<TagName>,
    #[serde(default, rename = "allowDuplicate", alias = "allow_duplicate")]
    allow_duplicate: bool,
}

impl NoteDraft {
    pub fn new(
        deck: NonEmpty,
        model: NonEmpty,
        fields: BTreeMap<String, String>,
        tags: Vec<TagName>,
        allow_duplicate: bool,
    ) -> Result<Self, String> {
        let normalized = normalize_fields(fields)?;
        Ok(Self {
            deck,
            model,
            fields: normalized,
            tags,
            allow_duplicate,
        })
    }
}

impl TryFrom<RawNoteDraft> for NoteDraft {
    type Error = String;

    fn try_from(raw: RawNoteDraft) -> Result<Self, Self::Error> {
        let deck = NonEmpty::parse(&raw.deck, "deck")?;
        let model = NonEmpty::parse(&raw.model, "model")?;
        Self::new(deck, model, raw.fields, raw.tags, raw.allow_duplicate)
    }
}

fn normalize_fields(fields: BTreeMap<String, String>) -> Result<BTreeMap<String, String>, String> {
    if fields.is_empty() {
        return Err("fields cannot be empty".to_string());
    }
    let mut normalized = BTreeMap::new();
    for (key, value) in fields {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Err("field name cannot be empty".to_string());
        }
        if normalized.insert(trimmed.to_string(), value).is_some() {
            return Err(format!("duplicate field '{trimmed}'"));
        }
    }
    Ok(normalized)
}

pub fn parse_batch_json(raw: &str) -> Result<Vec<NoteDraft>, String> {
    let items: Vec<serde_json::Value> =
        serde_json::from_str(raw).map_err(|e| format!("failed to parse note batch JSON: {e}"))?;
    if items.is_empty() {
        return Err("note batch cannot be empty".to_string());
    }
    items
        .into_iter()
        .enumerate()
        .map(|(idx, item)| {
            serde_json::from_value::<NoteDraft>(item)
                .map_err(|e| format!("note[{idx}] is invalid: {e}"))
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct DeckStat {
    pub deck_id: i64,
    pub name: String,
    pub new_count: u64,
    pub learn_count: u64,
    pub review_count: u64,
    pub total_in_deck: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CardTemplate {
    #[serde(alias = "Front")]
    pub front: String,
    #[serde(alias = "Back")]
    pub back: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NoteField {
    pub value: String,
    pub order: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NoteInfo {
    pub note_id: i64,
    pub model_name: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub fields: BTreeMap<String, NoteField>,
    #[serde(default)]
    pub cards: Vec<i64>,
}

impl NoteInfo {
    pub fn ordered_fields(&self) -> Vec<(&str, &str)> {
        let mut entries: Vec<(&str, &NoteField)> = self
            .fields
            .iter()
            .map(|(name, field)| (name.as_str(), field))
            .collect();
        entries.sort_by_key(|(name, field)| (field.order, *name));
        entries
            .into_iter()
            .map(|(name, field)| (name, field.value.as_str()))
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CanAddDetail {
    pub can_add: bool,
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_arg_parses_values_with_equals_and_newlines() {
        let parsed: FieldArg = "Front=a = b\nc = d".parse().unwrap();
        assert_eq!(parsed.name, "Front");
        assert_eq!(parsed.value, "a = b\nc = d");
    }

    #[test]
    fn field_arg_rejects_missing_separator_or_empty_name() {
        assert!("Front".parse::<FieldArg>().is_err());
        assert!("=value".parse::<FieldArg>().is_err());
        assert!("   =value".parse::<FieldArg>().is_err());
    }

    #[test]
    fn fields_to_map_rejects_duplicates() {
        let args = vec![
            "Front=A".parse::<FieldArg>().unwrap(),
            "Front=B".parse::<FieldArg>().unwrap(),
        ];
        assert!(fields_to_map(args).unwrap_err().contains("duplicate field"));
    }

    #[test]
    fn tag_name_trims_and_rejects_empty_or_internal_whitespace() {
        assert_eq!(TagName::parse("  rust  ").unwrap().as_str(), "rust");
        assert!(TagName::parse("").is_err());
        assert!(TagName::parse("   ").is_err());
        assert!(TagName::parse("rust async").is_err());
    }

    #[test]
    fn endpoint_url_validates_scheme_host_and_whitespace() {
        assert_eq!(
            EndpointUrl::parse("http://127.0.0.1:8765")
                .unwrap()
                .as_str(),
            "http://127.0.0.1:8765"
        );
        assert_eq!(
            EndpointUrl::parse("http://[::1]:8765").unwrap().as_str(),
            "http://[::1]:8765"
        );
        assert!(EndpointUrl::parse("https://example.com").is_err());
        assert!(EndpointUrl::parse("http://").is_err());
        assert!(EndpointUrl::parse("http://:8765").is_err());
        assert!(EndpointUrl::parse("http://?foo").is_err());
        assert!(EndpointUrl::parse("http://127.0.0.1 8765").is_err());
        assert!(EndpointUrl::parse("http://[::1").is_err());
    }

    #[test]
    fn batch_json_normalizes_trimmed_values_and_supports_aliases() {
        let raw = r#"[
            {"deck": " Rust ", "model": " Basic ", "fields": {" Front ": "Q1", "Back": "A1"}, "tags": [" rust "]},
            {"deckName": "Rust", "modelName": "Cloze", "fields": {"Text": "{{c1::Pin}}"}, "tags": ["async"], "allowDuplicate": true}
        ]"#;
        let drafts = parse_batch_json(raw).unwrap();
        assert_eq!(drafts.len(), 2);
        assert_eq!(drafts[0].deck.as_str(), "Rust");
        assert_eq!(drafts[0].model.as_str(), "Basic");
        assert_eq!(
            drafts[0].fields.get("Front").map(String::as_str),
            Some("Q1")
        );
        assert_eq!(drafts[0].tags[0].as_str(), "rust");
        assert!(!drafts[0].allow_duplicate);
        assert!(drafts[1].allow_duplicate);
    }

    #[test]
    fn batch_json_rejects_unknown_fields_and_invalid_entries() {
        assert!(parse_batch_json("[]").is_err());

        let typo = r#"[{"deck": "D", "model": "Basic", "fields": {"Front": "Q"}, "allowDuplicates": true}]"#;
        let err = parse_batch_json(typo).unwrap_err();
        assert!(err.contains("note[0]"));
        assert!(err.contains("unknown field"));

        let bad_deck = r#"[{"deck": "   ", "model": "Basic", "fields": {"Front": "Q"}}]"#;
        assert!(parse_batch_json(bad_deck).unwrap_err().contains("note[0]"));

        let bad_tag =
            r#"[{"deck": "D", "model": "Basic", "fields": {"Front": "Q"}, "tags": ["bad tag"]}]"#;
        assert!(parse_batch_json(bad_tag).is_err());
    }
}
