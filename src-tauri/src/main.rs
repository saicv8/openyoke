// Prevent an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod anthropic;
mod catalog;
mod google;
mod migrate;
mod model;
mod ollama;
mod openai;
mod search;
mod sse;
mod storage;
mod store;
mod tree;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

/// Serializes every read-modify-write of the stored data (conversations and
/// settings) so concurrent commands can't mint colliding ids or clobber each
/// other's writes. Held only across the synchronous critical section, never
/// across an `.await`.
type WriteLock = Mutex<()>;

use model::{Citation, Conversation, ConversationMeta, ConversationPatch, Node, NodeOptions, NodeStatus, Part};
use ollama::PullProgress;
use storage::{write_atomic, StorageStatus};
use store::{Listing, Store};

const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11434";

/// Applied to every generation unless the user overrides it. The raw APIs ship
/// with no system prompt, which makes answers terser than the vendor apps; this
/// nudges models toward the thorough, well-formatted responses people expect.
const DEFAULT_SYSTEM: &str = "You are a helpful, knowledgeable assistant. Give clear, thorough, well-structured answers. Use Markdown — headings, lists, tables, and fenced code blocks — wherever it improves clarity. Show your reasoning when it helps, and don't be needlessly terse. When web search results are provided, use them and cite sources by their [n] number.";

#[derive(Serialize, Deserialize, Clone)]
struct Settings {
    base_url: String,
    default_model: String,
    /// Optional URL to refresh the model library from. Empty = bundled catalog.
    #[serde(default)]
    catalog_url: String,
    /// Cloud provider API keys (stored locally, sent only to the provider).
    #[serde(default)]
    openai_key: String,
    #[serde(default)]
    openai_base_url: String,
    #[serde(default)]
    anthropic_key: String,
    #[serde(default)]
    google_key: String,
    /// Applied to every model. Empty = use the built-in DEFAULT_SYSTEM.
    #[serde(default)]
    system_prompt: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            base_url: DEFAULT_BASE_URL.to_string(),
            default_model: String::new(),
            catalog_url: String::new(),
            openai_key: String::new(),
            openai_base_url: String::new(),
            anthropic_key: String::new(),
            google_key: String::new(),
            system_prompt: String::new(),
        }
    }
}

/// A change to the settings. Fields left out keep their stored value, so a
/// caller only ever writes what it means to: picking a model can't commit a
/// half-typed API key, and saving the form can't wipe the chosen model.
/// Keys are snake_case, like `settings.json` and `load_settings`.
#[derive(Deserialize, Default, Debug)]
#[serde(deny_unknown_fields)]
struct SettingsPatch {
    base_url: Option<String>,
    default_model: Option<String>,
    catalog_url: Option<String>,
    openai_key: Option<String>,
    openai_base_url: Option<String>,
    anthropic_key: Option<String>,
    google_key: Option<String>,
    system_prompt: Option<String>,
}

impl SettingsPatch {
    fn apply(self, settings: &mut Settings) {
        let fields = [
            (self.base_url, &mut settings.base_url),
            (self.default_model, &mut settings.default_model),
            (self.catalog_url, &mut settings.catalog_url),
            (self.openai_key, &mut settings.openai_key),
            (self.openai_base_url, &mut settings.openai_base_url),
            (self.anthropic_key, &mut settings.anthropic_key),
            (self.google_key, &mut settings.google_key),
            (self.system_prompt, &mut settings.system_prompt),
        ];
        for (value, field) in fields {
            if let Some(value) = value {
                *field = value;
            }
        }
    }
}

/// Unix time in milliseconds, for the timestamps in the stored conversations.
fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

// --- Storage-backed file access ---------------------------------------------

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(storage::data_dir(app)?.join("settings.json"))
}

fn read_settings(app: &AppHandle) -> Result<Settings, String> {
    let path = settings_path(app)?;
    if !path.exists() {
        return Ok(Settings::default());
    }
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("settings.json is corrupt: {e}"))
}

fn open_store(app: &AppHandle) -> Result<Store, String> {
    Store::open(&storage::data_dir(app)?)
}

fn lock(write_lock: &WriteLock) -> Result<std::sync::MutexGuard<'_, ()>, String> {
    write_lock.lock().map_err(|_| "conversation lock poisoned".to_string())
}

// --- Storage-location commands (usable before storage is configured) --------

/// Check the storage folder, and upgrade a version 1 folder on the way: this
/// runs before anything else reads the folder. An upgrade that can't finish
/// marks the folder unusable, with the reason, and changes nothing in it.
#[tauri::command]
fn get_storage_status(app: AppHandle, write_lock: State<'_, WriteLock>) -> Result<StorageStatus, String> {
    let mut status = storage::status(&app)?;
    if status.valid {
        let _guard = lock(&write_lock)?;
        match migrate::run(Path::new(&status.path)) {
            Ok(Some(report)) => status.notice = report.notice(),
            Ok(None) => {}
            Err(message) => {
                status.valid = false;
                status.message = message;
            }
        }
    }
    Ok(status)
}

#[tauri::command]
fn set_storage_dir(app: AppHandle, path: String) -> Result<String, String> {
    storage::set_dir(&app, &path)
}

// --- Settings + conversation commands ---------------------------------------

#[tauri::command]
fn load_settings(app: AppHandle) -> Result<Settings, String> {
    read_settings(&app)
}

/// Change only the settings named in `patch`; everything else stays as stored.
#[tauri::command]
fn patch_settings(app: AppHandle, write_lock: State<'_, WriteLock>, patch: SettingsPatch) -> Result<Settings, String> {
    // Two quick patches (a model pick and a form autosave) must not each
    // write back the other's stale copy.
    let _guard = lock(&write_lock)?;
    let mut settings = read_settings(&app)?;
    patch.apply(&mut settings);
    let body = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    write_atomic(&settings_path(&app)?, &body)?;
    Ok(settings)
}

/// Every conversation's metadata for the sidebar: no nodes. A conversation is
/// opened with `get_conversation`.
#[tauri::command]
fn list_conversations(app: AppHandle, write_lock: State<'_, WriteLock>) -> Result<Listing, String> {
    // Listing can rebuild and rewrite the index, so it takes the lock too.
    let _guard = lock(&write_lock)?;
    open_store(&app)?.list()
}

#[tauri::command]
fn get_conversation(app: AppHandle, conversation_id: u64) -> Result<Conversation, String> {
    open_store(&app)?.get(conversation_id)
}

#[tauri::command]
fn create_conversation(
    app: AppHandle,
    write_lock: State<'_, WriteLock>,
    title: String,
) -> Result<Conversation, String> {
    let _guard = lock(&write_lock)?;
    open_store(&app)?.create(&title, now_ms())
}

/// Rename, star, move or otherwise change a conversation's metadata.
#[tauri::command]
fn update_conversation(
    app: AppHandle,
    write_lock: State<'_, WriteLock>,
    conversation_id: u64,
    patch: ConversationPatch,
) -> Result<ConversationMeta, String> {
    let _guard = lock(&write_lock)?;
    let store = open_store(&app)?;
    let mut conversation = store.get(conversation_id)?;
    if let Some(Some(leaf)) = patch.active_leaf {
        if tree::find_node(&conversation.nodes, leaf).is_none() {
            return Err(format!("Node {leaf} not found"));
        }
    }
    patch.apply(&mut conversation.meta);
    store.save(&mut conversation)?;
    Ok(conversation.meta)
}

/// Create a child node under `parent_id` (None = virtual root, i.e. a new
/// thread). The generation context is assembled IN THE BACKEND from the
/// root->parent ancestor path, so a branch can never see its siblings. Returns
/// the persisted node (with the model's answer).
/// Route a chat to the backend named by the `provider:id` model string. Bare
/// ids (no recognized prefix) fall through to Ollama for backward compatibility.
async fn dispatch_chat(
    base_url: &str,
    model: &str,
    settings: &Settings,
    system: &str,
    messages: &[Value],
    channel: &Channel<ollama::ChatChunk>,
) -> Result<sse::Completion, String> {
    match model.split_once(':') {
        Some(("anthropic", id)) => {
            if settings.anthropic_key.trim().is_empty() {
                return Err("No Anthropic API key set — add it under Cloud API keys.".to_string());
            }
            anthropic::chat_stream(&settings.anthropic_key, id, system, messages, channel).await
        }
        Some(("openai", id)) => {
            if settings.openai_key.trim().is_empty() {
                return Err("No OpenAI API key set — add it under Cloud API keys.".to_string());
            }
            openai::chat_stream(&settings.openai_base_url, &settings.openai_key, id, system, messages, channel).await
        }
        Some(("google", id)) => {
            if settings.google_key.trim().is_empty() {
                return Err("No Google API key set — add it under Cloud API keys.".to_string());
            }
            google::chat_stream(&settings.google_key, id, system, messages, channel).await
        }
        Some(("ollama", id)) => ollama::chat_stream(base_url, id, system, messages, channel).await,
        _ => ollama::chat_stream(base_url, model, system, messages, channel).await,
    }
}

const QUERY_SYSTEM: &str = "You turn a user's message into a web search query. \
Reply with ONLY the query — no quotes, no explanation, no prefix. \
Keep it under 15 words. Drop conversational filler and keep the specific, \
distinctive terms: names, projects, versions, error text. If the message names \
a specific site, repo, or product, make that the focus of the query.";

/// Distill the question into a search query using the same model that will
/// answer. Best-effort by design: any failure, or a model that ignores the
/// instruction and rambles, falls back to the raw question.
async fn build_search_query(
    base_url: &str,
    model: &str,
    settings: &Settings,
    question: &str,
) -> String {
    // A sink channel: this generation is internal, so its tokens must not
    // stream into the user's answer pane.
    let sink: Channel<ollama::ChatChunk> = Channel::new(|_| Ok(()));
    let messages = vec![json!({ "role": "user", "content": question })];

    let raw = match dispatch_chat(base_url, model, settings, QUERY_SYSTEM, &messages, &sink).await {
        Ok(completion) => completion.text,
        Err(e) => {
            eprintln!("search: query generation failed ({e}), searching the raw question");
            return question.to_string();
        }
    };
    sanitize_query(&raw).unwrap_or_else(|| question.to_string())
}

/// Salvage a usable query from a model's reply, or `None` if it doesn't look
/// like one. Small models like to wrap the answer in quotes, prefix it with
/// "Search query:", or add a sentence of commentary — take the first non-empty
/// line and strip the decoration.
fn sanitize_query(raw: &str) -> Option<String> {
    // Reasoning models emit a <think> block first; the query follows it. Drop
    // the whole block, not just its tags, or the reasoning becomes the query.
    let body = match raw.rfind("</think>") {
        Some(end) => &raw[end + "</think>".len()..],
        None => raw,
    };
    let lines: Vec<&str> = body.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let first = lines.first()?;

    // Small models often ignore "reply with ONLY the query" and answer with a
    // newline-separated keyword list instead (llama3.2:1b reliably does). Taking
    // only the first line there would search for a single word, so join them.
    // A line of real prose is longer than a keyword, which tells the two apart:
    // a trailing sentence of commentary means take the first line only.
    const KEYWORD_MAX_WORDS: usize = 4;
    let is_keyword_list =
        lines.len() > 1 && lines.iter().all(|l| l.split_whitespace().count() <= KEYWORD_MAX_WORDS);
    let joined = if is_keyword_list { lines.join(" ") } else { first.to_string() };

    let cleaned = joined
        .trim_start_matches("Search query:")
        .trim_start_matches("Query:")
        .trim()
        .trim_matches(['"', '\'', '`'])
        .trim()
        .to_string();

    // Overlong queries dilute the distinctive terms — the exact failure this
    // whole function exists to prevent — so keep only the leading words.
    const MAX_WORDS: usize = 15;
    let words: Vec<&str> = cleaned.split_whitespace().take(MAX_WORDS).collect();
    if words.is_empty() {
        return None;
    }
    Some(words.join(" "))
}

#[tauri::command]
async fn create_node(
    app: AppHandle,
    write_lock: State<'_, WriteLock>,
    channel: Channel<ollama::ChatChunk>,
    base_url: String,
    conversation_id: u64,
    parent_id: Option<u64>,
    question: String,
    model: String,
    web_search: bool,
    x: f64,
    y: f64,
) -> Result<Node, String> {
    if model.trim().is_empty() {
        return Err("No model selected. Pick or download a model first.".to_string());
    }

    // Snapshot the tree to assemble the isolated context (best-effort; the
    // authoritative checks happen under the lock after the await).
    let snapshot = open_store(&app)?.get(conversation_id)?;
    let nodes = &snapshot.nodes;

    if let Some(parent) = parent_id {
        if tree::find_node(nodes, parent).is_none() {
            return Err(format!("Parent node {parent} not found"));
        }
    }

    let path = tree::ancestor_path(nodes, parent_id);

    let settings = read_settings(&app)?;
    let system = if settings.system_prompt.trim().is_empty() {
        DEFAULT_SYSTEM
    } else {
        settings.system_prompt.as_str()
    };

    // Optional web search: OpenYoke searches, RETRIEVES the result pages, and
    // injects their text into the prompt we SEND, while the node still stores
    // the user's ORIGINAL question. This is provider-agnostic, so it works for
    // local and cloud models alike. Any failure along the way degrades
    // gracefully to a normal (unaugmented) prompt. The sources the model was
    // shown are kept with the node, numbered as the prompt numbered them.
    let (effective_question, citations) = if web_search {
        // Ask the model to turn the question into a search query first. Feeding
        // the raw question to a search engine buries the few terms that matter
        // under a paragraph of prose and returns generic results.
        let query = build_search_query(&base_url, &model, &settings, &question).await;
        let results = search::search_and_retrieve(&query, &question).await;
        if results.is_empty() {
            (question.clone(), Vec::new())
        } else {
            let prompt = format!(
                "{}Answer the following using the results above where relevant:\n\n{}",
                search::format_context(&results),
                question
            );
            (prompt, search::citations(&results))
        }
    } else {
        (question.clone(), Vec::new())
    };
    let messages = tree::build_chat_messages(&path, &effective_question);

    // The one and only generation call. Tokens stream to the frontend over
    // `channel` as they arrive; the full text is returned when done. Transport
    // errors abort before any node is created; an empty reply still persists
    // (the interaction happened). NO lock is held across this await.
    //
    // The model is `provider:id`; route to the right backend. Bare ids (no
    // recognized prefix) fall through to Ollama for backward compatibility.
    let answer = dispatch_chat(&base_url, &model, &settings, system, &messages, &channel).await?;

    // A reply can end before the model was finished — an output cap, a filter,
    // a dropped connection. Keep whatever text arrived (it's the interaction
    // the user paid for) but record WHY it stops there, so the node isn't
    // presented as a complete answer. With nothing to keep, it's just an error.
    if let Some(reason) = &answer.cutoff {
        if answer.text.trim().is_empty() {
            return Err(format!("The reply was cut off before any text arrived — {reason}."));
        }
    }

    // Critical section: serialize mint + write against other mutations. Holds
    // the lock across no `.await`, so the future stays Send.
    let _guard = lock(&write_lock)?;
    let store = open_store(&app)?;
    let mut conversation = store.get(conversation_id)?;

    // Re-validate the parent after the await: a concurrent delete could have
    // removed it, and we must not persist a node with a dangling parentId.
    if let Some(parent) = parent_id {
        if tree::find_node(&conversation.nodes, parent).is_none() {
            return Err(format!("Parent node {parent} was removed before the reply arrived"));
        }
    }

    let node = build_node(
        tree::next_node_id(&conversation.nodes),
        parent_id,
        question,
        model,
        answer,
        NodeOptions { web_search },
        citations,
        (x, y),
        now_ms(),
    );
    add_node(&mut conversation, node.clone());
    store.save(&mut conversation)?;
    Ok(node)
}

/// The node for a finished reply, with the web sources it was given. A reply
/// that ended before the model was done keeps its text but is marked
/// truncated, with the reason, so it isn't shown as a complete answer.
#[allow(clippy::too_many_arguments)]
fn build_node(
    id: u64,
    parent_id: Option<u64>,
    question: String,
    model: String,
    reply: sse::Completion,
    options: NodeOptions,
    citations: Vec<Citation>,
    (x, y): (f64, f64),
    now: u64,
) -> Node {
    let status = match reply.cutoff {
        Some(reason) => NodeStatus::Truncated { reason },
        None => NodeStatus::Complete,
    };
    let mut node = Node {
        id,
        parent_id,
        created_at: now,
        model,
        question,
        parts: vec![Part::Text { text: reply.text }],
        status,
        citations,
        options,
        x,
        y,
        ..Default::default()
    };
    node.normalize();
    node
}

/// Add a new node to a conversation: it becomes the end of the active path,
/// its model becomes the conversation's, and the conversation counts as
/// updated.
fn add_node(conversation: &mut Conversation, node: Node) {
    let meta = &mut conversation.meta;
    meta.active_leaf = Some(node.id);
    meta.model = Some(node.model.clone());
    meta.updated_at = node.created_at;
    conversation.nodes.push(node);
}

/// Delete a node and its subtree from a conversation. The active path, if it
/// ran through the deleted subtree, falls back to the deleted node's parent.
fn remove_subtree(conversation: &mut Conversation, node_id: u64, now: u64) -> Result<Vec<u64>, String> {
    let parent = tree::find_node(&conversation.nodes, node_id)
        .ok_or_else(|| format!("Node {node_id} not found"))?
        .parent_id;
    let (survivors, removed_ids) = tree::delete_subtree(&conversation.nodes, node_id);
    conversation.nodes = survivors;
    let meta = &mut conversation.meta;
    if meta.active_leaf.is_some_and(|leaf| removed_ids.contains(&leaf)) {
        meta.active_leaf = parent;
    }
    meta.updated_at = now;
    Ok(removed_ids)
}

#[tauri::command]
fn update_node_position(
    app: AppHandle,
    write_lock: State<'_, WriteLock>,
    conversation_id: u64,
    node_id: u64,
    x: f64,
    y: f64,
) -> Result<Node, String> {
    let _guard = lock(&write_lock)?;
    let store = open_store(&app)?;
    let mut conversation = store.get(conversation_id)?;
    let updated = tree::set_position(&mut conversation.nodes, node_id, x, y)
        .ok_or_else(|| format!("Node {node_id} not found"))?;
    store.save(&mut conversation)?;
    Ok(updated)
}

/// Delete a node and its entire subtree. Returns the removed ids so the
/// frontend can prune cards + edges.
#[tauri::command]
fn delete_node(
    app: AppHandle,
    write_lock: State<'_, WriteLock>,
    conversation_id: u64,
    node_id: u64,
) -> Result<Value, String> {
    let _guard = lock(&write_lock)?;
    let store = open_store(&app)?;
    let mut conversation = store.get(conversation_id)?;
    let removed_ids = remove_subtree(&mut conversation, node_id, now_ms())?;
    store.save(&mut conversation)?;
    Ok(json!({ "conversationId": conversation_id, "removedIds": removed_ids }))
}

/// Delete a whole conversation (and, implicitly, its entire node tree).
#[tauri::command]
fn delete_conversation(
    app: AppHandle,
    write_lock: State<'_, WriteLock>,
    conversation_id: u64,
) -> Result<Value, String> {
    let _guard = lock(&write_lock)?;
    open_store(&app)?.delete(conversation_id)?;
    Ok(json!({ "deletedId": conversation_id }))
}

// --- Model backend commands (delegate to the ollama module) -----------------

#[tauri::command]
async fn list_models(base_url: String) -> Result<Value, String> {
    ollama::list_models(&base_url).await
}

fn ollama_model_names(models: &Value) -> Vec<String> {
    models
        .get("models")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Aggregate models across every configured provider for the model picker.
/// Each group is `{ provider, label, models: [id, …] }`; the frontend prefixes
/// each id with its provider, so a chosen model is e.g. `anthropic:claude-…`.
#[tauri::command]
async fn list_all_models(app: AppHandle, base_url: String) -> Result<Value, String> {
    let settings = read_settings(&app)?;
    let mut groups: Vec<Value> = Vec::new();

    let ollama = ollama::list_models(&base_url).await.unwrap_or_else(|_| json!({ "models": [] }));
    groups.push(json!({
        "provider": "ollama",
        "label": "Ollama (local)",
        "models": ollama_model_names(&ollama),
    }));

    if !settings.anthropic_key.trim().is_empty() {
        let models = anthropic::list_models(&settings.anthropic_key)
            .await
            .unwrap_or_else(|_| anthropic::fallback());
        groups.push(json!({ "provider": "anthropic", "label": "Anthropic (Claude)", "models": models }));
    }

    if !settings.openai_key.trim().is_empty() {
        let models = openai::list_models(&settings.openai_base_url, &settings.openai_key)
            .await
            .unwrap_or_else(|_| openai::fallback());
        groups.push(json!({ "provider": "openai", "label": "OpenAI-compatible", "models": models }));
    }

    if !settings.google_key.trim().is_empty() {
        let models = google::list_models(&settings.google_key)
            .await
            .unwrap_or_else(|_| google::fallback());
        groups.push(json!({ "provider": "google", "label": "Google Gemini", "models": models }));
    }

    Ok(json!({ "groups": groups }))
}

#[tauri::command]
async fn pull_model(
    base_url: String,
    model: String,
    channel: Channel<PullProgress>,
) -> Result<(), String> {
    ollama::pull_model(&base_url, &model, channel).await
}

#[tauri::command]
async fn delete_model(base_url: String, model: String) -> Result<Value, String> {
    ollama::delete_model(&base_url, &model).await
}

#[tauri::command]
async fn fetch_catalog(app: AppHandle) -> Result<Value, String> {
    let settings = read_settings(&app)?;
    Ok(catalog::fetch(Some(&settings.catalog_url)).await)
}

fn main() {
    tauri::Builder::default()
        .manage(WriteLock::new(()))
        .invoke_handler(tauri::generate_handler![
            get_storage_status,
            set_storage_dir,
            load_settings,
            patch_settings,
            list_conversations,
            get_conversation,
            create_conversation,
            update_conversation,
            create_node,
            update_node_position,
            delete_node,
            delete_conversation,
            list_models,
            list_all_models,
            pull_model,
            delete_model,
            fetch_catalog
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored_settings() -> Settings {
        Settings {
            base_url: "http://example:1234".into(),
            default_model: "ollama:llama3.2:1b".into(),
            catalog_url: "https://example/catalog.json".into(),
            openai_key: "sk-openai".into(),
            openai_base_url: "https://openai.example".into(),
            anthropic_key: "sk-ant".into(),
            google_key: "goog".into(),
            system_prompt: "be terse".into(),
        }
    }

    /// The model picker patches one field. If that dropped anything, switching
    /// models would wipe the user's API keys, so pin that it doesn't.
    #[test]
    fn patching_the_default_model_preserves_every_other_setting() {
        let on_disk = serde_json::to_string_pretty(&stored_settings()).unwrap();

        // Exactly what patch_settings does between read and write.
        let mut patched: Settings = serde_json::from_str(&on_disk).unwrap();
        let patch: SettingsPatch =
            serde_json::from_value(json!({ "default_model": "anthropic:claude-opus-4-8" })).unwrap();
        patch.apply(&mut patched);
        let rewritten: Settings =
            serde_json::from_str(&serde_json::to_string_pretty(&patched).unwrap()).unwrap();

        assert_eq!(rewritten.default_model, "anthropic:claude-opus-4-8");
        assert_eq!(rewritten.base_url, "http://example:1234");
        assert_eq!(rewritten.catalog_url, "https://example/catalog.json");
        assert_eq!(rewritten.openai_key, "sk-openai");
        assert_eq!(rewritten.openai_base_url, "https://openai.example");
        assert_eq!(rewritten.anthropic_key, "sk-ant");
        assert_eq!(rewritten.google_key, "goog");
        assert_eq!(rewritten.system_prompt, "be terse");
    }

    /// A settings.json written before `default_model` existed must still load.
    #[test]
    fn settings_without_default_model_still_parse() {
        let old = r#"{ "base_url": "http://127.0.0.1:11434", "default_model": "" }"#;
        let settings: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(settings.default_model, "");
        assert!(settings.anthropic_key.is_empty());
    }

    #[test]
    fn sanitize_query_takes_a_bare_query() {
        assert_eq!(sanitize_query("saicv8 OpenYoke github repo").unwrap(), "saicv8 OpenYoke github repo");
    }

    /// Small models rarely follow "reply with ONLY the query" exactly.
    #[test]
    fn sanitize_query_strips_model_decoration() {
        assert_eq!(sanitize_query("\"saicv8 OpenYoke\"").unwrap(), "saicv8 OpenYoke");
        assert_eq!(sanitize_query("Search query: saicv8 OpenYoke").unwrap(), "saicv8 OpenYoke");
        assert_eq!(sanitize_query("Query: `saicv8 OpenYoke`").unwrap(), "saicv8 OpenYoke");
        assert_eq!(
            sanitize_query("saicv8 OpenYoke\n\nThis should find the repo.").unwrap(),
            "saicv8 OpenYoke"
        );
    }

    #[test]
    fn sanitize_query_skips_reasoning_preamble() {
        assert_eq!(
            sanitize_query("<think>\nThe user wants...\n</think>\nsaicv8 OpenYoke").unwrap(),
            "saicv8 OpenYoke"
        );
    }

    /// Verbatim llama3.2:1b output for the GitHub question — it answers with a
    /// keyword list, so taking the first line alone would search "openyoke".
    #[test]
    fn sanitize_query_joins_keyword_lists() {
        assert_eq!(
            sanitize_query("openyoke\ngithub\ngrowth\naudience").unwrap(),
            "openyoke github growth audience"
        );
        assert_eq!(
            sanitize_query("openyoke\nopen-source\nai\ngithub\nharness \nsaicv8").unwrap(),
            "openyoke open-source ai github harness saicv8"
        );
    }

    /// ...but a trailing sentence of commentary is prose, not a keyword, and
    /// must not be swept into the query.
    #[test]
    fn sanitize_query_does_not_join_prose() {
        assert_eq!(
            sanitize_query("saicv8 OpenYoke github\nThis query should find the repo.").unwrap(),
            "saicv8 OpenYoke github"
        );
    }

    #[test]
    fn sanitize_query_caps_length() {
        let long = (1..=30).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ");
        assert_eq!(sanitize_query(&long).unwrap().split_whitespace().count(), 15);
    }

    /// An empty reply is a worse query than the raw question, so reject it and
    /// let the caller fall back.
    #[test]
    fn sanitize_query_rejects_junk() {
        assert!(sanitize_query("").is_none());
        assert!(sanitize_query("   \n  ").is_none());
    }

    /// The settings form patches its fields without the model, so an empty
    /// picker (Ollama down, no keys yet) can't wipe the stored choice.
    #[test]
    fn patching_the_form_fields_leaves_the_model_alone() {
        let mut settings = stored_settings();
        let patch: SettingsPatch = serde_json::from_value(json!({
            "base_url": "http://other:1",
            "openai_key": "",
            "system_prompt": "be thorough",
        }))
        .unwrap();
        patch.apply(&mut settings);
        assert_eq!(settings.default_model, "ollama:llama3.2:1b");
        assert_eq!(settings.base_url, "http://other:1");
        assert_eq!(settings.openai_key, "", "an empty value is a real change");
        assert_eq!(settings.system_prompt, "be thorough");
        assert_eq!(settings.anthropic_key, "sk-ant");
    }

    #[test]
    fn a_settings_patch_with_an_unknown_field_is_rejected() {
        assert!(serde_json::from_value::<SettingsPatch>(json!({ "baseUrl": "camelCase typo" })).is_err());
    }

    fn reply(text: &str, cutoff: Option<&str>) -> sse::Completion {
        sse::Completion { text: text.into(), cutoff: cutoff.map(String::from) }
    }

    fn node_with(id: u64, parent: Option<u64>, text: &str, cutoff: Option<&str>) -> Node {
        build_node(id, parent, "q".into(), "ollama:m".into(), reply(text, cutoff), NodeOptions::default(), Vec::new(), (1.0, 2.0), 50)
    }

    #[test]
    fn a_finished_reply_becomes_a_complete_node() {
        let node = build_node(
            3,
            Some(2),
            "why?".into(),
            "anthropic:claude".into(),
            reply("because", None),
            NodeOptions { web_search: true },
            vec![Citation { n: 1, title: "Why".into(), url: "https://why.example/".into() }],
            (10.0, 20.0),
            1_000,
        );
        assert_eq!(node.id, 3);
        assert_eq!(node.parent_id, Some(2));
        assert_eq!(node.question, "why?");
        assert_eq!(node.model, "anthropic:claude");
        assert_eq!(node.parts, vec![Part::Text { text: "because".into() }]);
        assert_eq!(node.answer, "because");
        assert_eq!(node.status, NodeStatus::Complete);
        assert!(node.options.web_search);
        assert_eq!(node.citations, vec![Citation { n: 1, title: "Why".into(), url: "https://why.example/".into() }]);
        assert_eq!((node.x, node.y, node.created_at), (10.0, 20.0, 1_000));
    }

    #[test]
    fn a_node_without_web_search_has_no_citations() {
        assert!(node_with(1, None, "a", None).citations.is_empty());
    }

    #[test]
    fn a_cut_off_reply_keeps_its_text_and_says_why() {
        let node = node_with(1, None, "half an ans", Some("output cap"));
        assert_eq!(node.answer, "half an ans");
        assert_eq!(node.status, NodeStatus::Truncated { reason: "output cap".into() });
    }

    #[test]
    fn adding_a_node_moves_the_active_path_and_the_conversation_forward() {
        let mut conversation = Conversation::new(ConversationMeta { id: 1, updated_at: 10, ..Default::default() });
        add_node(&mut conversation, node_with(1, None, "a", None));
        assert_eq!(conversation.nodes.len(), 1);
        assert_eq!(conversation.meta.active_leaf, Some(1));
        assert_eq!(conversation.meta.model.as_deref(), Some("ollama:m"));
        assert_eq!(conversation.meta.updated_at, 50);
    }

    #[test]
    fn deleting_the_active_path_falls_back_to_the_parent() {
        // 1 <- 2 <- 3, and 4 under 1; the active path ends at 3.
        let mut conversation = Conversation::new(ConversationMeta { id: 1, ..Default::default() });
        for (id, parent) in [(1, None), (2, Some(1)), (3, Some(2)), (4, Some(1))] {
            add_node(&mut conversation, node_with(id, parent, "a", None));
        }
        conversation.meta.active_leaf = Some(3);

        let removed = remove_subtree(&mut conversation, 2, 99).unwrap();
        assert_eq!(removed, vec![2, 3]);
        assert_eq!(conversation.meta.active_leaf, Some(1));
        assert_eq!(conversation.meta.updated_at, 99);
        assert_eq!(conversation.nodes.iter().map(|n| n.id).collect::<Vec<_>>(), vec![1, 4]);
    }

    #[test]
    fn deleting_another_branch_keeps_the_active_path() {
        let mut conversation = Conversation::new(ConversationMeta { id: 1, ..Default::default() });
        for (id, parent) in [(1, None), (2, Some(1)), (3, Some(1))] {
            add_node(&mut conversation, node_with(id, parent, "a", None));
        }
        conversation.meta.active_leaf = Some(3);
        remove_subtree(&mut conversation, 2, 99).unwrap();
        assert_eq!(conversation.meta.active_leaf, Some(3));
        assert!(remove_subtree(&mut conversation, 42, 99).unwrap_err().contains("not found"));
    }

    #[test]
    fn settings_default_has_base_url() {
        let settings = Settings::default();
        assert_eq!(settings.base_url, DEFAULT_BASE_URL);
        assert!(settings.catalog_url.is_empty());
    }
}
