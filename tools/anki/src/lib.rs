pub mod client;
pub mod types;

use clap::{Parser, Subcommand};
use client::AnkiClient;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use types::{
    fields_to_map, parse_batch_json, CardTemplate, DeckStat, EndpointUrl, FieldArg, NonEmpty,
    NoteDraft, NoteInfo, TagName,
};

const CLI_AFTER_HELP: &str = "\
Environment variables:
  ANKI_CONNECT_URL      AnkiConnect endpoint (default: http://127.0.0.1:8765)
  ANKI_CONNECT_API_KEY  Optional AnkiConnect API key

Run 'anki <command> --help' for flags and examples.";

const SEARCH_AFTER_HELP: &str = "\
Examples:
  anki search 'deck:\"Rust\"' --limit 5
  anki search '-tag:done is:due'";

const ADD_BATCH_AFTER_HELP: &str = "\
Input is a JSON array of notes with deck, model, fields, and optional tags and allowDuplicate:
  [
    {
      \"deck\": \"Rust\",
      \"model\": \"Basic\",
      \"fields\": { \"Front\": \"Question\", \"Back\": \"Answer\" },
      \"tags\": [\"rust\"],
      \"allowDuplicate\": false
    }
  ]";

#[derive(Debug, Parser)]
#[command(
    name = "anki",
    about = "Minimal CLI for AnkiConnect",
    after_help = CLI_AFTER_HELP
)]
pub struct Cli {
    /// AnkiConnect URL (defaults to ANKI_CONNECT_URL or http://127.0.0.1:8765)
    #[arg(long, global = true)]
    pub url: Option<EndpointUrl>,

    /// Output JSON instead of human-readable text
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Check connectivity and print the AnkiConnect API version
    Ping,

    /// List decks
    Decks {
        /// Include new, learning, review, and total card counts
        #[arg(long)]
        stats: bool,
    },

    /// Manage decks
    Deck {
        #[command(subcommand)]
        action: DeckCommand,
    },

    /// List note types (models)
    Models,

    /// Show fields (and optionally templates) for a note type
    Model {
        name: NonEmpty,

        /// Include card Front/Back templates
        #[arg(long)]
        templates: bool,
    },

    /// List all tags in the collection
    Tags,

    /// Search notes using an Anki browser query
    #[command(after_help = SEARCH_AFTER_HELP)]
    Search {
        #[arg(allow_hyphen_values = true)]
        query: String,

        /// Maximum number of notes to fetch details for
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },

    /// Show details for specific note IDs
    Notes {
        #[arg(required = true)]
        ids: Vec<i64>,
    },

    /// Add a single note
    Add {
        #[arg(long)]
        deck: NonEmpty,

        #[arg(long)]
        model: NonEmpty,

        /// Field in Name=Value form (repeatable)
        #[arg(long = "field", required = true)]
        fields: Vec<FieldArg>,

        /// Tag to attach (repeatable)
        #[arg(long = "tag")]
        tags: Vec<TagName>,

        /// Allow adding a note even if Anki detects a duplicate
        #[arg(long)]
        allow_duplicate: bool,
    },

    /// Add a batch of notes from a JSON array on stdin or --file
    #[command(after_help = ADD_BATCH_AFTER_HELP)]
    AddBatch {
        /// Read JSON batch from a file instead of stdin
        #[arg(long)]
        file: Option<PathBuf>,

        /// Validate notes via AnkiConnect without adding them
        #[arg(long)]
        dry_run: bool,
    },

    /// Update one or more fields on an existing note
    Update {
        id: i64,

        /// Field in Name=Value form (repeatable)
        #[arg(long = "field", required = true)]
        fields: Vec<FieldArg>,
    },

    /// Add or remove a tag on one or more notes
    Tag {
        #[command(subcommand)]
        action: TagCommand,
    },

    /// Trigger an AnkiWeb sync
    Sync,
}

#[derive(Debug, Subcommand)]
pub enum DeckCommand {
    /// Create a deck if it does not already exist
    Create { name: NonEmpty },
}

#[derive(Debug, Subcommand)]
pub enum TagCommand {
    /// Add a tag to one or more note IDs
    Add {
        tag: TagName,
        #[arg(required = true)]
        ids: Vec<i64>,
    },
    /// Remove a tag from one or more note IDs
    Remove {
        tag: TagName,
        #[arg(required = true)]
        ids: Vec<i64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Failed,
}

pub fn run(
    cli: Cli,
    client: &AnkiClient,
    stdin: &mut impl Read,
    stdout: &mut impl Write,
) -> Result<Outcome, String> {
    let (output, outcome) = execute(cli.command, client, stdin)?;
    write_output(&output, cli.json, stdout)?;
    Ok(outcome)
}

fn execute(
    command: Command,
    client: &AnkiClient,
    stdin: &mut impl Read,
) -> Result<(Output, Outcome), String> {
    match command {
        Command::Ping => {
            let version = client.version().map_err(|e| e.to_string())?;
            Ok((Output::Ping { version }, Outcome::Ok))
        }
        Command::Decks { stats: false } => {
            let decks = client.deck_names().map_err(|e| e.to_string())?;
            Ok((Output::List(decks), Outcome::Ok))
        }
        Command::Decks { stats: true } => {
            let decks = client.deck_names().map_err(|e| e.to_string())?;
            let stats = client.deck_stats(&decks).map_err(|e| e.to_string())?;
            Ok((Output::DeckStats(stats), Outcome::Ok))
        }
        Command::Deck {
            action: DeckCommand::Create { name },
        } => {
            let deck_id = client
                .create_deck(name.as_str())
                .map_err(|e| e.to_string())?;
            Ok((
                Output::DeckCreated {
                    deck: name.as_str().to_string(),
                    deck_id,
                },
                Outcome::Ok,
            ))
        }
        Command::Models => {
            let models = client.model_names().map_err(|e| e.to_string())?;
            Ok((Output::List(models), Outcome::Ok))
        }
        Command::Model { name, templates } => {
            let fields = client
                .model_field_names(name.as_str())
                .map_err(|e| e.to_string())?;
            let templates = if templates {
                Some(
                    client
                        .model_templates(name.as_str())
                        .map_err(|e| e.to_string())?,
                )
            } else {
                None
            };
            Ok((
                Output::Model {
                    model: name.as_str().to_string(),
                    fields,
                    templates,
                },
                Outcome::Ok,
            ))
        }
        Command::Tags => {
            let tags = client.tags().map_err(|e| e.to_string())?;
            Ok((Output::List(tags), Outcome::Ok))
        }
        Command::Search { query, limit } => {
            let all_ids = client.find_notes(&query).map_err(|e| e.to_string())?;
            let total = all_ids.len();
            let capped: Vec<i64> = all_ids.into_iter().take(limit).collect();
            let notes = client.notes_info(&capped).map_err(|e| e.to_string())?;
            let returned = notes.len();
            Ok((
                Output::Search {
                    total,
                    returned,
                    notes,
                },
                Outcome::Ok,
            ))
        }
        Command::Notes { ids } => {
            let notes = client.notes_info(&ids).map_err(|e| e.to_string())?;
            Ok((Output::Notes(notes), Outcome::Ok))
        }
        Command::Add {
            deck,
            model,
            fields,
            tags,
            allow_duplicate,
        } => {
            let draft = NoteDraft::new(deck, model, fields_to_map(fields)?, tags, allow_duplicate)?;
            let note_id = client.add_note(&draft).map_err(|e| e.to_string())?;
            Ok((Output::AddedNote { note_id }, Outcome::Ok))
        }
        Command::AddBatch { file, dry_run } => execute_add_batch(client, file, dry_run, stdin),
        Command::Update { id, fields } => {
            let map = fields_to_map(fields)?;
            client
                .update_note_fields(id, &map)
                .map_err(|e| e.to_string())?;
            Ok((
                Output::UpdatedNote {
                    note_id: id,
                    updated_fields: map.into_keys().collect(),
                },
                Outcome::Ok,
            ))
        }
        Command::Tag { action } => match action {
            TagCommand::Add { tag, ids } => {
                client.add_tags(&ids, &tag).map_err(|e| e.to_string())?;
                Ok((
                    Output::TagChanged {
                        action: TagAction::Add,
                        tag: tag.as_str().to_string(),
                        notes: ids,
                    },
                    Outcome::Ok,
                ))
            }
            TagCommand::Remove { tag, ids } => {
                client.remove_tags(&ids, &tag).map_err(|e| e.to_string())?;
                Ok((
                    Output::TagChanged {
                        action: TagAction::Remove,
                        tag: tag.as_str().to_string(),
                        notes: ids,
                    },
                    Outcome::Ok,
                ))
            }
        },
        Command::Sync => {
            client.sync().map_err(|e| e.to_string())?;
            Ok((Output::Synced { synced: true }, Outcome::Ok))
        }
    }
}

fn execute_add_batch(
    client: &AnkiClient,
    file: Option<PathBuf>,
    dry_run: bool,
    stdin: &mut impl Read,
) -> Result<(Output, Outcome), String> {
    let raw = read_input(file, stdin)?;
    let drafts = parse_batch_json(&raw)?;
    if dry_run {
        let details = client.can_add_notes(&drafts).map_err(|e| e.to_string())?;
        if details.len() != drafts.len() {
            return Err(format!(
                "AnkiConnect returned {} results for {} notes",
                details.len(),
                drafts.len()
            ));
        }
        let results: Vec<DryRunItem> = drafts
            .iter()
            .zip(details)
            .enumerate()
            .map(|(index, (draft, detail))| DryRunItem {
                index,
                deck: draft.deck.as_str().to_string(),
                model: draft.model.as_str().to_string(),
                can_add: detail.can_add,
                error: detail.error,
            })
            .collect();
        let ok = results.iter().all(|item| item.can_add);
        let outcome = if ok { Outcome::Ok } else { Outcome::Failed };
        Ok((Output::DryRun { ok, results }, outcome))
    } else {
        let ids = client.add_notes(&drafts).map_err(|e| e.to_string())?;
        if ids.len() != drafts.len() {
            return Err(format!(
                "AnkiConnect returned {} results for {} notes",
                ids.len(),
                drafts.len()
            ));
        }
        let results: Vec<BatchAddItem> = drafts
            .iter()
            .zip(ids)
            .enumerate()
            .map(|(index, (draft, note_id))| BatchAddItem {
                index,
                deck: draft.deck.as_str().to_string(),
                model: draft.model.as_str().to_string(),
                note_id,
            })
            .collect();
        let added = results.iter().filter(|i| i.note_id.is_some()).count();
        let failed = results.len() - added;
        let outcome = if failed == 0 {
            Outcome::Ok
        } else {
            Outcome::Failed
        };
        Ok((
            Output::BatchAdd {
                added,
                failed,
                results,
            },
            outcome,
        ))
    }
}

fn read_input(file: Option<PathBuf>, stdin: &mut impl Read) -> Result<String, String> {
    match file {
        Some(path) => fs::read_to_string(&path)
            .map_err(|e| format!("failed to read '{}': {e}", path.display())),
        None => {
            let mut buf = String::new();
            stdin
                .read_to_string(&mut buf)
                .map_err(|e| format!("failed to read stdin: {e}"))?;
            Ok(buf)
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum Output {
    Ping {
        version: u64,
    },
    List(Vec<String>),
    DeckStats(Vec<DeckStat>),
    #[serde(rename_all = "camelCase")]
    DeckCreated {
        deck: String,
        deck_id: i64,
    },
    Model {
        model: String,
        fields: Vec<String>,
        templates: Option<BTreeMap<String, CardTemplate>>,
    },
    Search {
        total: usize,
        returned: usize,
        notes: Vec<NoteInfo>,
    },
    Notes(Vec<NoteInfo>),
    #[serde(rename_all = "camelCase")]
    AddedNote {
        note_id: i64,
    },
    DryRun {
        ok: bool,
        results: Vec<DryRunItem>,
    },
    BatchAdd {
        added: usize,
        failed: usize,
        results: Vec<BatchAddItem>,
    },
    #[serde(rename_all = "camelCase")]
    UpdatedNote {
        note_id: i64,
        updated_fields: Vec<String>,
    },
    TagChanged {
        action: TagAction,
        tag: String,
        notes: Vec<i64>,
    },
    Synced {
        synced: bool,
    },
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum TagAction {
    Add,
    Remove,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DryRunItem {
    index: usize,
    deck: String,
    model: String,
    can_add: bool,
    error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BatchAddItem {
    index: usize,
    deck: String,
    model: String,
    note_id: Option<i64>,
}

fn write_output(output: &Output, as_json: bool, w: &mut impl Write) -> Result<(), String> {
    if as_json {
        let formatted = serde_json::to_string_pretty(output)
            .map_err(|e| format!("failed to format JSON output: {e}"))?;
        writeln!(w, "{formatted}").map_err(|e| format!("failed to write output: {e}"))
    } else {
        write_text(output, w).map_err(|e| format!("failed to write output: {e}"))
    }
}

fn write_text(output: &Output, w: &mut impl Write) -> std::io::Result<()> {
    match output {
        Output::Ping { version } => writeln!(w, "ok (AnkiConnect v{version})"),
        Output::List(items) => {
            for item in items {
                writeln!(w, "{item}")?;
            }
            Ok(())
        }
        Output::DeckStats(stats) => {
            for stat in stats {
                writeln!(
                    w,
                    "{} (new: {}, learn: {}, review: {}, total: {})",
                    stat.name,
                    stat.new_count,
                    stat.learn_count,
                    stat.review_count,
                    stat.total_in_deck
                )?;
            }
            Ok(())
        }
        Output::DeckCreated { deck, deck_id } => writeln!(w, "{deck} ({deck_id})"),
        Output::Model {
            model,
            fields,
            templates,
        } => {
            writeln!(w, "Model: {model}")?;
            writeln!(w, "Fields:")?;
            for field in fields {
                writeln!(w, "  - {field}")?;
            }
            if let Some(templates) = templates {
                writeln!(w, "Templates:")?;
                for (name, tpl) in templates {
                    writeln!(w, "  [{name}]")?;
                    writeln!(w, "    Front: {}", escape_newlines(&tpl.front))?;
                    writeln!(w, "    Back:  {}", escape_newlines(&tpl.back))?;
                }
            }
            Ok(())
        }
        Output::Search { total, notes, .. } => {
            writeln!(w, "Found {total} note(s) (showing {}):", notes.len())?;
            write_notes(notes, w)
        }
        Output::Notes(notes) => {
            if notes.is_empty() {
                writeln!(w, "No matching notes found.")
            } else {
                write_notes(notes, w)
            }
        }
        Output::AddedNote { note_id } => writeln!(w, "Added note {note_id}"),
        Output::DryRun { results, .. } => {
            for item in results {
                if item.can_add {
                    writeln!(w, "[{}] ok ({} / {})", item.index, item.deck, item.model)?;
                } else {
                    let reason = item.error.as_deref().unwrap_or("cannot add");
                    writeln!(
                        w,
                        "[{}] ERROR ({} / {}): {reason}",
                        item.index, item.deck, item.model
                    )?;
                }
            }
            Ok(())
        }
        Output::BatchAdd {
            added,
            failed,
            results,
        } => {
            for item in results {
                match item.note_id {
                    Some(id) => writeln!(
                        w,
                        "[{}] added {id} ({} / {})",
                        item.index, item.deck, item.model
                    )?,
                    None => writeln!(
                        w,
                        "[{}] FAILED ({} / {}): rejected by AnkiConnect (run with --dry-run for details)",
                        item.index, item.deck, item.model
                    )?,
                }
            }
            writeln!(w, "Summary: {added} added, {failed} failed")
        }
        Output::UpdatedNote { note_id, .. } => writeln!(w, "Updated note {note_id}"),
        Output::TagChanged { action, tag, notes } => match action {
            TagAction::Add => writeln!(w, "Added tag '{tag}' to {} note(s)", notes.len()),
            TagAction::Remove => writeln!(w, "Removed tag '{tag}' from {} note(s)", notes.len()),
        },
        Output::Synced { .. } => writeln!(w, "Synced with AnkiWeb"),
    }
}

fn write_notes(notes: &[NoteInfo], w: &mut impl Write) -> std::io::Result<()> {
    for note in notes {
        let tags = if note.tags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", note.tags.join(", "))
        };
        writeln!(
            w,
            "--- Note {} ({}){} ---",
            note.note_id, note.model_name, tags
        )?;
        for (name, value) in note.ordered_fields() {
            writeln!(w, "  {name}: {value}")?;
        }
    }
    Ok(())
}

fn escape_newlines(s: &str) -> String {
    s.replace("\r\n", "\\n").replace(['\n', '\r'], "\\n")
}
