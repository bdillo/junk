use crate::types::{
    CanAddDetail, CardTemplate, DeckStat, EndpointUrl, NoteDraft, NoteInfo, TagName,
    ANKI_CONNECT_VERSION,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const SYNC_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug)]
pub enum ClientError {
    Unreachable { url: String, message: String },
    Timeout { url: String, action: String },
    HttpStatus(u16),
    AnkiConnect(String),
    Protocol(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable { url, message } => write!(
                f,
                "could not connect to AnkiConnect at {url} ({message}). Is Anki Desktop open with AnkiConnect installed?"
            ),
            Self::Timeout { url, action } => {
                write!(f, "AnkiConnect action '{action}' timed out at {url}")
            }
            Self::HttpStatus(status) => write!(f, "AnkiConnect returned HTTP {status}"),
            Self::AnkiConnect(msg) => write!(f, "AnkiConnect error: {msg}"),
            Self::Protocol(msg) => write!(f, "protocol error: {msg}"),
        }
    }
}

impl std::error::Error for ClientError {}

pub struct AnkiClient {
    url: EndpointUrl,
    api_key: Option<String>,
    agent: ureq::Agent,
    sync_agent: ureq::Agent,
}

impl AnkiClient {
    pub fn new(url: EndpointUrl, api_key: Option<String>) -> Self {
        Self::with_timeouts(url, api_key, DEFAULT_TIMEOUT, SYNC_TIMEOUT)
    }

    pub fn with_timeouts(
        url: EndpointUrl,
        api_key: Option<String>,
        timeout: Duration,
        sync_timeout: Duration,
    ) -> Self {
        Self {
            url,
            api_key: api_key.filter(|k| !k.is_empty()),
            agent: build_agent(timeout),
            sync_agent: build_agent(sync_timeout),
        }
    }

    fn send(&self, agent: &ureq::Agent, action: &str, params: Value) -> Result<Value, ClientError> {
        let mut req = Map::new();
        req.insert("action".to_string(), Value::String(action.to_string()));
        req.insert("version".to_string(), Value::from(ANKI_CONNECT_VERSION));
        if let Some(key) = &self.api_key {
            req.insert("key".to_string(), Value::String(key.clone()));
        }
        if !params.is_null() {
            req.insert("params".to_string(), params);
        }

        let body = serde_json::to_string(&Value::Object(req))
            .map_err(|e| ClientError::Protocol(format!("failed to serialize request: {e}")))?;

        let mut response = agent
            .post(self.url.as_str())
            .content_type("application/json")
            .send(&body)
            .map_err(|err| map_transport_error(&self.url, action, err))?;

        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(ClientError::HttpStatus(status));
        }

        let raw = response
            .body_mut()
            .read_to_string()
            .map_err(|e| ClientError::Protocol(format!("failed to read response body: {e}")))?;

        parse_envelope(&raw)
    }

    fn call<R: DeserializeOwned>(&self, action: &str, params: Value) -> Result<R, ClientError> {
        let result = self.send(&self.agent, action, params)?;
        if result.is_null() {
            return Err(ClientError::Protocol(format!(
                "AnkiConnect action '{action}' returned null"
            )));
        }
        serde_json::from_value(result).map_err(|e| {
            ClientError::Protocol(format!(
                "unexpected result for AnkiConnect action '{action}': {e}"
            ))
        })
    }

    fn call_void(
        &self,
        agent: &ureq::Agent,
        action: &str,
        params: Value,
    ) -> Result<(), ClientError> {
        let _ = self.send(agent, action, params)?;
        Ok(())
    }

    pub fn version(&self) -> Result<u64, ClientError> {
        self.call("version", Value::Null)
    }

    pub fn deck_names(&self) -> Result<Vec<String>, ClientError> {
        self.call("deckNames", Value::Null)
    }

    pub fn deck_stats(&self, decks: &[String]) -> Result<Vec<DeckStat>, ClientError> {
        if decks.is_empty() {
            return Ok(Vec::new());
        }
        let map: BTreeMap<String, DeckStat> =
            self.call("getDeckStats", json!({ "decks": decks }))?;
        let mut stats: Vec<DeckStat> = map.into_values().collect();
        stats.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(stats)
    }

    pub fn create_deck(&self, deck: &str) -> Result<i64, ClientError> {
        self.call("createDeck", json!({ "deck": deck }))
    }

    pub fn model_names(&self) -> Result<Vec<String>, ClientError> {
        self.call("modelNames", Value::Null)
    }

    pub fn model_field_names(&self, model: &str) -> Result<Vec<String>, ClientError> {
        self.call("modelFieldNames", json!({ "modelName": model }))
    }

    pub fn model_templates(
        &self,
        model: &str,
    ) -> Result<BTreeMap<String, CardTemplate>, ClientError> {
        self.call("modelTemplates", json!({ "modelName": model }))
    }

    pub fn tags(&self) -> Result<Vec<String>, ClientError> {
        let mut tags: Vec<String> = self.call("getTags", Value::Null)?;
        tags.sort();
        Ok(tags)
    }

    pub fn find_notes(&self, query: &str) -> Result<Vec<i64>, ClientError> {
        self.call("findNotes", json!({ "query": query }))
    }

    pub fn notes_info(&self, ids: &[i64]) -> Result<Vec<NoteInfo>, ClientError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let raw: Vec<Value> = self.call("notesInfo", json!({ "notes": ids }))?;
        // AnkiConnect returns `{}` entries for note IDs that do not exist.
        let mut notes = Vec::with_capacity(raw.len());
        for entry in raw {
            if entry.as_object().is_some_and(|obj| obj.is_empty()) {
                continue;
            }
            let note: NoteInfo = serde_json::from_value(entry).map_err(|e| {
                ClientError::Protocol(format!("unexpected notesInfo entry from AnkiConnect: {e}"))
            })?;
            notes.push(note);
        }
        Ok(notes)
    }

    pub fn add_note(&self, draft: &NoteDraft) -> Result<i64, ClientError> {
        let payload = AnkiNotePayload::from_draft(draft);
        self.call("addNote", json!({ "note": payload }))
    }

    pub fn can_add_notes(&self, drafts: &[NoteDraft]) -> Result<Vec<CanAddDetail>, ClientError> {
        let payloads: Vec<AnkiNotePayload> =
            drafts.iter().map(AnkiNotePayload::from_draft).collect();
        self.call("canAddNotesWithErrorDetail", json!({ "notes": payloads }))
    }

    pub fn add_notes(&self, drafts: &[NoteDraft]) -> Result<Vec<Option<i64>>, ClientError> {
        let payloads: Vec<AnkiNotePayload> =
            drafts.iter().map(AnkiNotePayload::from_draft).collect();
        self.call("addNotes", json!({ "notes": payloads }))
    }

    pub fn update_note_fields(
        &self,
        note_id: i64,
        fields: &BTreeMap<String, String>,
    ) -> Result<(), ClientError> {
        self.call_void(
            &self.agent,
            "updateNoteFields",
            json!({ "note": { "id": note_id, "fields": fields } }),
        )
    }

    pub fn add_tags(&self, note_ids: &[i64], tag: &TagName) -> Result<(), ClientError> {
        self.call_void(
            &self.agent,
            "addTags",
            json!({ "notes": note_ids, "tags": tag.as_str() }),
        )
    }

    pub fn remove_tags(&self, note_ids: &[i64], tag: &TagName) -> Result<(), ClientError> {
        self.call_void(
            &self.agent,
            "removeTags",
            json!({ "notes": note_ids, "tags": tag.as_str() }),
        )
    }

    pub fn sync(&self) -> Result<(), ClientError> {
        self.call_void(&self.sync_agent, "sync", Value::Null)
    }
}

fn build_agent(timeout: Duration) -> ureq::Agent {
    // Disable env proxies and redirects so local requests and API keys never route off-host.
    let config = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_global(Some(timeout))
        .build();
    ureq::Agent::new_with_config(config)
}

fn parse_envelope(raw: &str) -> Result<Value, ClientError> {
    let mut obj: Map<String, Value> = serde_json::from_str(raw)
        .map_err(|e| ClientError::Protocol(format!("failed to parse AnkiConnect response: {e}")))?;
    let (Some(error), Some(result)) = (obj.remove("error"), obj.remove("result")) else {
        return Err(ClientError::Protocol(
            "AnkiConnect response missing 'result' or 'error' field".to_string(),
        ));
    };
    if !obj.is_empty() {
        return Err(ClientError::Protocol(
            "AnkiConnect response contained unexpected fields".to_string(),
        ));
    }
    match error {
        Value::Null => Ok(result),
        Value::String(msg) => Err(ClientError::AnkiConnect(msg)),
        other => Err(ClientError::Protocol(format!(
            "unexpected non-string AnkiConnect error value: {other}"
        ))),
    }
}

fn map_transport_error(url: &EndpointUrl, action: &str, err: ureq::Error) -> ClientError {
    match err {
        ureq::Error::StatusCode(status) => ClientError::HttpStatus(status),
        ureq::Error::Timeout(_) => ClientError::Timeout {
            url: url.to_string(),
            action: action.to_string(),
        },
        ureq::Error::BadUri(msg) => ClientError::Protocol(format!("invalid URL: {msg}")),
        other => ClientError::Unreachable {
            url: url.to_string(),
            message: other.to_string(),
        },
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AnkiNotePayload<'a> {
    deck_name: &'a str,
    model_name: &'a str,
    fields: &'a BTreeMap<String, String>,
    tags: &'a [TagName],
    options: AddNoteOptions,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AddNoteOptions {
    allow_duplicate: bool,
}

impl<'a> AnkiNotePayload<'a> {
    fn from_draft(draft: &'a NoteDraft) -> Self {
        Self {
            deck_name: draft.deck.as_str(),
            model_name: draft.model.as_str(),
            fields: &draft.fields,
            tags: &draft.tags,
            options: AddNoteOptions {
                allow_duplicate: draft.allow_duplicate,
            },
        }
    }
}
