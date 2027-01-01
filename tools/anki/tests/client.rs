use anki::client::{AnkiClient, ClientError};
use anki::types::{EndpointUrl, NonEmpty, NoteDraft, TagName};
use anki::{run, Cli, Outcome};
use clap::Parser;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct MockResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
    delay: Duration,
}

impl MockResponse {
    fn json(value: Value) -> Self {
        Self {
            status: 200,
            headers: Vec::new(),
            body: serde_json::to_string(&value).unwrap(),
            delay: Duration::ZERO,
        }
    }

    fn raw(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
            delay: Duration::ZERO,
        }
    }

    fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    fn delayed(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

struct MockServer {
    url: EndpointUrl,
    requests: Arc<Mutex<Vec<Value>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(Value) -> MockResponse + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        listener
            .set_nonblocking(true)
            .expect("set mock server nonblocking");
        let addr = listener.local_addr().expect("local addr");
        let url = EndpointUrl::parse(&format!("http://{addr}")).unwrap();

        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_clone = Arc::clone(&requests);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).expect("set stream blocking");
                        stream
                            .set_read_timeout(Some(Duration::from_secs(2)))
                            .expect("set read timeout");
                        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));

                        let mut content_length = 0usize;
                        let mut eof = false;
                        loop {
                            let mut line = String::new();
                            let n = match reader.read_line(&mut line) {
                                Ok(n) => n,
                                Err(_) => {
                                    eof = true;
                                    break;
                                }
                            };
                            if n == 0 {
                                eof = true;
                                break;
                            }
                            if line == "\r\n" {
                                break;
                            }
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_length = v.trim().parse().expect("content-length");
                                }
                            }
                        }
                        if eof {
                            continue;
                        }

                        let mut body = vec![0u8; content_length];
                        if reader.read_exact(&mut body).is_err() {
                            continue;
                        }
                        let req: Value = serde_json::from_slice(&body).expect("parse request");
                        requests_clone.lock().unwrap().push(req.clone());

                        let resp = handler(req);
                        if !resp.delay.is_zero() {
                            thread::sleep(resp.delay);
                        }
                        let reason = if resp.status == 200 { "OK" } else { "Error" };
                        let mut extra_headers = String::new();
                        for (k, v) in &resp.headers {
                            extra_headers.push_str(&format!("{k}: {v}\r\n"));
                        }
                        let wire = format!(
                            "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                            resp.status,
                            resp.body.len(),
                            resp.body
                        );
                        let _ = stream.write_all(wire.as_bytes());
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            url,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    fn client(&self, api_key: Option<&str>) -> AnkiClient {
        AnkiClient::new(self.url.clone(), api_key.map(str::to_string))
    }

    fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run_cmd(
    client: &AnkiClient,
    args: &[&str],
    stdin_data: &str,
) -> Result<(Outcome, String), String> {
    let cli = Cli::try_parse_from(args).map_err(|e| e.to_string())?;
    let mut stdin = Cursor::new(stdin_data.as_bytes());
    let mut stdout = Vec::new();
    let outcome = run(cli, client, &mut stdin, &mut stdout)?;
    let out = String::from_utf8(stdout).expect("valid utf8 stdout");
    Ok((outcome, out))
}

fn sample_draft(deck: &str, front: &str, back: &str) -> NoteDraft {
    let mut fields = BTreeMap::new();
    fields.insert("Front".to_string(), front.to_string());
    fields.insert("Back".to_string(), back.to_string());
    NoteDraft::new(
        NonEmpty::parse(deck, "deck").unwrap(),
        NonEmpty::parse("Basic", "model").unwrap(),
        fields,
        vec![TagName::parse("rust").unwrap()],
        false,
    )
    .unwrap()
}

#[test]
fn client_sends_api_key_only_when_non_empty() {
    let server = MockServer::start(|_| MockResponse::json(json!({ "result": 6, "error": null })));

    assert_eq!(server.client(Some("secret")).version().unwrap(), 6);
    assert_eq!(server.client(None).version().unwrap(), 6);
    assert_eq!(server.client(Some("")).version().unwrap(), 6);

    let reqs = server.requests();
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0]["key"], "secret");
    assert_eq!(reqs[0]["action"], "version");
    assert_eq!(reqs[0]["version"], 6);
    assert!(reqs[0].get("params").is_none());
    assert!(reqs[1].get("key").is_none());
    assert!(reqs[2].get("key").is_none());
}

#[test]
fn client_covers_read_write_and_short_circuits() {
    let server = MockServer::start(|req| match req["action"].as_str().unwrap() {
        "deckNames" => MockResponse::json(json!({ "result": ["Default", "Rust"], "error": null })),
        "getDeckStats" => MockResponse::json(json!({
            "result": {
                "2": { "deck_id": 2, "name": "Rust", "new_count": 3, "learn_count": 1, "review_count": 4, "total_in_deck": 20 },
                "1": { "deck_id": 1, "name": "Default", "new_count": 0, "learn_count": 0, "review_count": 0, "total_in_deck": 5 }
            },
            "error": null
        })),
        "createDeck" => MockResponse::json(json!({ "result": 99, "error": null })),
        "modelNames" => MockResponse::json(json!({ "result": ["Basic", "Cloze"], "error": null })),
        "modelFieldNames" => {
            MockResponse::json(json!({ "result": ["Front", "Back"], "error": null }))
        }
        "modelTemplates" => MockResponse::json(json!({
            "result": { "Card 1": { "Front": "{{Front}}", "Back": "{{Back}}" } },
            "error": null
        })),
        "getTags" => MockResponse::json(json!({ "result": ["z", "a"], "error": null })),
        "findNotes" => MockResponse::json(json!({ "result": [10, 20], "error": null })),
        "notesInfo" => MockResponse::json(json!({
            "result": [
                {},
                {
                    "noteId": 20,
                    "modelName": "Basic",
                    "tags": ["rust"],
                    "fields": {
                        "Back": { "value": "A", "order": 1 },
                        "Front": { "value": "Q", "order": 0 }
                    },
                    "cards": [200]
                }
            ],
            "error": null
        })),
        "addNote" => MockResponse::json(json!({ "result": 300, "error": null })),
        "canAddNotesWithErrorDetail" => MockResponse::json(json!({
            "result": [{ "canAdd": true }],
            "error": null
        })),
        "addNotes" => MockResponse::json(json!({ "result": [301], "error": null })),
        "updateNoteFields" | "addTags" | "removeTags" | "sync" => {
            MockResponse::json(json!({ "result": null, "error": null }))
        }
        other => panic!("unexpected action: {other}"),
    });

    let client = server.client(None);

    // Short-circuits must not issue HTTP requests.
    assert!(client.deck_stats(&[]).unwrap().is_empty());
    assert!(client.notes_info(&[]).unwrap().is_empty());
    assert!(server.requests().is_empty());

    assert_eq!(client.deck_names().unwrap(), vec!["Default", "Rust"]);
    let stats = client
        .deck_stats(&["Rust".into(), "Default".into()])
        .unwrap();
    assert_eq!(stats[0].name, "Default");
    assert_eq!(stats[1].name, "Rust");
    assert_eq!(client.create_deck("Rust::Async").unwrap(), 99);
    assert_eq!(client.model_names().unwrap(), vec!["Basic", "Cloze"]);
    assert_eq!(
        client.model_field_names("Basic").unwrap(),
        vec!["Front", "Back"]
    );
    assert_eq!(
        client.model_templates("Basic").unwrap()["Card 1"].front,
        "{{Front}}"
    );
    assert_eq!(client.tags().unwrap(), vec!["a", "z"]);
    assert_eq!(client.find_notes("deck:Rust").unwrap(), vec![10, 20]);

    let notes = client.notes_info(&[10, 20]).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].note_id, 20);
    assert_eq!(
        notes[0].ordered_fields(),
        vec![("Front", "Q"), ("Back", "A")]
    );

    let draft = sample_draft("Rust", "Q", "A");
    assert_eq!(client.add_note(&draft).unwrap(), 300);
    assert!(client.can_add_notes(std::slice::from_ref(&draft)).unwrap()[0].can_add);
    assert_eq!(client.add_notes(&[draft]).unwrap(), vec![Some(301)]);

    let mut update_fields = BTreeMap::new();
    update_fields.insert("Front".to_string(), "Updated".to_string());
    client.update_note_fields(20, &update_fields).unwrap();

    let tag = TagName::parse("reviewed").unwrap();
    client.add_tags(&[20], &tag).unwrap();
    client.remove_tags(&[20], &tag).unwrap();
    client.sync().unwrap();

    // Verify outgoing RPC params shapes across all actions.
    let reqs = server.requests();
    let by_action = |name: &str| -> Value {
        reqs.iter()
            .find(|r| r["action"] == name)
            .unwrap_or_else(|| panic!("missing request for {name}"))["params"]
            .clone()
    };
    assert_eq!(
        by_action("getDeckStats"),
        json!({ "decks": ["Rust", "Default"] })
    );
    assert_eq!(by_action("createDeck"), json!({ "deck": "Rust::Async" }));
    assert_eq!(
        by_action("modelFieldNames"),
        json!({ "modelName": "Basic" })
    );
    assert_eq!(by_action("modelTemplates"), json!({ "modelName": "Basic" }));
    assert_eq!(by_action("findNotes"), json!({ "query": "deck:Rust" }));
    assert_eq!(by_action("notesInfo"), json!({ "notes": [10, 20] }));
    assert_eq!(
        by_action("addNote"),
        json!({
            "note": {
                "deckName": "Rust",
                "modelName": "Basic",
                "fields": { "Front": "Q", "Back": "A" },
                "tags": ["rust"],
                "options": { "allowDuplicate": false }
            }
        })
    );
    assert_eq!(
        by_action("canAddNotesWithErrorDetail")["notes"][0]["deckName"],
        "Rust"
    );
    assert_eq!(
        by_action("addNotes")["notes"][0]["options"]["allowDuplicate"],
        false
    );
    assert_eq!(
        by_action("updateNoteFields"),
        json!({ "note": { "id": 20, "fields": { "Front": "Updated" } } })
    );
    assert_eq!(
        by_action("addTags"),
        json!({ "notes": [20], "tags": "reviewed" })
    );
    assert_eq!(
        by_action("removeTags"),
        json!({ "notes": [20], "tags": "reviewed" })
    );
}

#[test]
fn client_rejects_invalid_envelopes_http_errors_and_timeouts() {
    // Void action must reject `{}` that is missing result/error keys.
    let bad_void = MockServer::start(|_| MockResponse::raw(200, "{}"));
    let err = bad_void.client(None).sync().unwrap_err();
    assert!(matches!(err, ClientError::Protocol(_)));

    // Required action must reject `result: null`.
    let null_result =
        MockServer::start(|_| MockResponse::json(json!({ "result": null, "error": null })));
    let err = null_result.client(None).version().unwrap_err();
    assert!(matches!(err, ClientError::Protocol(_)));

    // AnkiConnect error string must be surfaced verbatim.
    let anki_err = MockServer::start(|_| {
        MockResponse::json(json!({ "result": null, "error": "deck was not found: Missing" }))
    });
    let err = anki_err.client(None).create_deck("Missing").unwrap_err();
    assert!(matches!(err, ClientError::AnkiConnect(ref m) if m == "deck was not found: Missing"));

    // HTTP status error should not duplicate status text.
    let http_err = MockServer::start(|_| MockResponse::raw(500, "boom"));
    let err = http_err.client(None).version().unwrap_err();
    assert!(matches!(err, ClientError::HttpStatus(500)));
    assert_eq!(err.to_string(), "AnkiConnect returned HTTP 500");

    // 3xx redirects must not be followed (protects POST body containing API key).
    let redirect = MockServer::start(|_| {
        MockResponse::raw(307, "").with_header("Location", "http://127.0.0.1:1/steal")
    });
    let err = redirect.client(Some("secret")).version().unwrap_err();
    assert!(matches!(err, ClientError::HttpStatus(307)), "got: {err:?}");
    assert_eq!(redirect.requests().len(), 1);

    // Slow response must map to Timeout, not Unreachable.
    let slow = MockServer::start(|_| {
        MockResponse::json(json!({ "result": 6, "error": null }))
            .delayed(Duration::from_millis(250))
    });
    let fast_client = AnkiClient::with_timeouts(
        slow.url.clone(),
        None,
        Duration::from_millis(40),
        Duration::from_millis(40),
    );
    let err = fast_client.version().unwrap_err();
    assert!(matches!(err, ClientError::Timeout { .. }), "got: {err:?}");
}

#[test]
fn client_connection_refused_gives_actionable_hint() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    drop(listener);

    let url = EndpointUrl::parse(&format!("http://{addr}")).unwrap();
    let err = AnkiClient::new(url, None).version().unwrap_err();
    assert!(matches!(err, ClientError::Unreachable { .. }));
    assert!(err
        .to_string()
        .contains("Is Anki Desktop open with AnkiConnect installed?"));
}

#[test]
fn cli_parsing_allows_negative_search_queries_and_rejects_bad_inputs() {
    let parsed = Cli::try_parse_from(["anki", "search", "-tag:done", "--limit", "5"]).unwrap();
    match parsed.command {
        anki::Command::Search { query, limit } => {
            assert_eq!(query, "-tag:done");
            assert_eq!(limit, 5);
        }
        other => panic!("expected Search, got {other:?}"),
    }

    assert!(Cli::try_parse_from(["anki", "deck", "create", "   "]).is_err());
    assert!(Cli::try_parse_from(["anki", "--url", "https://example.com", "ping"]).is_err());
}

#[test]
fn run_rejects_duplicate_field_flags() {
    let server = MockServer::start(|_| panic!("should fail before calling AnkiConnect"));
    let client = server.client(None);

    let err = run_cmd(
        &client,
        &[
            "anki", "add", "--deck", "Rust", "--model", "Basic", "--field", "Front=A", "--field",
            "Front=B",
        ],
        "",
    )
    .unwrap_err();
    assert!(err.contains("duplicate field 'Front'"));
    assert!(server.requests().is_empty());
}

#[test]
fn run_formats_multi_request_commands_and_consistent_camel_case_json() {
    let server = MockServer::start(|req| match req["action"].as_str().unwrap() {
        "deckNames" => MockResponse::json(json!({ "result": ["Rust"], "error": null })),
        "getDeckStats" => MockResponse::json(json!({
            "result": {
                "1": { "deck_id": 1, "name": "Rust", "new_count": 2, "learn_count": 0, "review_count": 5, "total_in_deck": 10 }
            },
            "error": null
        })),
        "modelFieldNames" => {
            MockResponse::json(json!({ "result": ["Front", "Back"], "error": null }))
        }
        "modelTemplates" => MockResponse::json(json!({
            "result": { "Card 1": { "Front": "A\r\nB", "Back": "C\nD" } },
            "error": null
        })),
        "findNotes" => MockResponse::json(json!({ "result": [1, 2, 3], "error": null })),
        "notesInfo" => MockResponse::json(json!({
            "result": [{
                "noteId": 1,
                "modelName": "Basic",
                "tags": ["rust"],
                "fields": { "Front": { "value": "Q", "order": 0 } },
                "cards": [10]
            }],
            "error": null
        })),
        other => panic!("unexpected action: {other}"),
    });
    let client = server.client(None);

    let (outcome, json_out) =
        run_cmd(&client, &["anki", "--json", "decks", "--stats"], "").unwrap();
    assert_eq!(outcome, Outcome::Ok);
    let parsed: Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(parsed[0]["deckId"], 1);
    assert_eq!(parsed[0]["newCount"], 2);
    assert_eq!(parsed[0]["totalInDeck"], 10);

    let (outcome, text_out) =
        run_cmd(&client, &["anki", "model", "Basic", "--templates"], "").unwrap();
    assert_eq!(outcome, Outcome::Ok);
    assert!(text_out.contains("Front: A\\nB"));
    assert!(!text_out.contains('\r'));

    let (outcome, search_json) = run_cmd(
        &client,
        &["anki", "--json", "search", "-tag:done", "--limit", "1"],
        "",
    )
    .unwrap();
    assert_eq!(outcome, Outcome::Ok);
    let parsed: Value = serde_json::from_str(&search_json).unwrap();
    assert_eq!(parsed["total"], 3);
    assert_eq!(parsed["returned"], 1);
    assert_eq!(parsed["notes"][0]["noteId"], 1);

    // Verify search --limit actually caps the IDs passed to notesInfo.
    let notes_info_req = server
        .requests()
        .into_iter()
        .find(|r| r["action"] == "notesInfo")
        .expect("notesInfo request");
    assert_eq!(notes_info_req["params"], json!({ "notes": [1] }));
}

#[test]
fn run_add_batch_handles_dry_run_partial_failures_and_file_input() {
    let server = MockServer::start(|req| match req["action"].as_str().unwrap() {
        "canAddNotesWithErrorDetail" => MockResponse::json(json!({
            "result": [
                { "canAdd": true },
                { "canAdd": false, "error": "cannot create note because it is a duplicate" }
            ],
            "error": null
        })),
        "addNotes" => MockResponse::json(json!({ "result": [501, null], "error": null })),
        other => panic!("unexpected action: {other}"),
    });
    let client = server.client(None);

    let batch = json!([
        { "deck": "Rust", "model": "Basic", "fields": { "Front": "Q1", "Back": "A1" } },
        { "deck": "Rust", "model": "Basic", "fields": { "Front": "Q2", "Back": "A2" } }
    ])
    .to_string();

    let (outcome, dry_json) = run_cmd(
        &client,
        &["anki", "--json", "add-batch", "--dry-run"],
        &batch,
    )
    .unwrap();
    assert_eq!(outcome, Outcome::Failed);
    let parsed: Value = serde_json::from_str(&dry_json).unwrap();
    assert_eq!(parsed["ok"], false);
    assert_eq!(parsed["results"][0]["canAdd"], true);
    assert_eq!(parsed["results"][1]["canAdd"], false);

    // Exercise --file input and partial batch failure reporting.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("anki-batch-test-{nanos}.json"));
    std::fs::write(&path, &batch).unwrap();
    let path_str = path.to_string_lossy().into_owned();

    let result = run_cmd(
        &client,
        &["anki", "--json", "add-batch", "--file", &path_str],
        "",
    );
    let _ = std::fs::remove_file(&path);

    let (outcome, add_json) = result.unwrap();
    assert_eq!(outcome, Outcome::Failed);
    let parsed: Value = serde_json::from_str(&add_json).unwrap();
    assert_eq!(parsed["added"], 1);
    assert_eq!(parsed["failed"], 1);
    assert_eq!(parsed["results"][0]["noteId"], 501);
    assert!(parsed["results"][1]["noteId"].is_null());
}
