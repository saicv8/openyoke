// Prevent an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod catalog;
mod find;
mod generation;
mod links;
mod migrate;
mod model;
mod providers;
mod search;
mod storage;
mod store;
mod stream;
mod tree;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tokio_util::sync::CancellationToken;

/// Serializes every read-modify-write of the stored data (conversations and
/// settings) so concurrent commands can't mint colliding ids or clobber each
/// other's writes. Held only across the synchronous critical section, never
/// across an `.await`.
type WriteLock = Mutex<()>;

use generation::{Generation, GenerationRegistry, Job, Runner, UiEvent};
use model::{Conversation, ConversationMeta, ConversationPatch, Node, NodeStatus, TitleSource};
use providers::ollama::{self, PullProgress};
use providers::{ChatRequest, Message, Provider};
use storage::{write_atomic, StorageStatus};
use store::{Listing, Store};
use stream::StreamEvent;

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
    /// Have the chat's model title a new conversation after its first answer.
    /// Off keeps the start of the first question as the title.
    #[serde(default = "on")]
    generate_titles: bool,
}

fn on() -> bool {
    true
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
            generate_titles: true,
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
    generate_titles: Option<bool>,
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
        if let Some(generate_titles) = self.generate_titles {
            settings.generate_titles = generate_titles;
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

/// Put `text` on the system clipboard. Called from here so the window needs
/// no clipboard permission: it can copy, and can't read what's there.
#[tauri::command]
fn copy_text(app: AppHandle, text: String) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;

    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

/// Open a link from an answer in the system browser, or a mailto: link in the
/// mail app. Only those schemes are opened (see `links::openable`), so the
/// window needs no opener permission and can't open anything else.
#[tauri::command]
fn open_link(app: AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;

    let url = links::openable(&url)?;
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|e| e.to_string())
}

/// Ask for a folder with the system's own picker, starting in the storage
/// folder if there is one. `None` if the user cancels. The picker is opened
/// from here rather than from the window, so the window needs no permission
/// to open dialogs of its own.
#[tauri::command]
async fn pick_folder(app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;

    let mut picker = app
        .dialog()
        .file()
        .set_title("Choose where OpenYoke saves your data");
    if let Ok(status) = storage::status(&app) {
        if status.valid {
            picker = picker.set_directory(&status.path);
        }
    }
    // It waits for the user, so not on a runtime thread. On macOS the picker
    // itself runs on the main thread; this one only waits for it.
    let picked = tauri::async_runtime::spawn_blocking(move || picker.blocking_pick_folder())
        .await
        .map_err(|e| e.to_string())?;
    picked
        .map(|path| path.into_path().map(|p| p.to_string_lossy().into_owned()))
        .transpose()
        .map_err(|e| e.to_string())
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

/// Find `query` in every conversation's title, questions and answers (see
/// `find.rs`). It takes no lock: files are replaced whole, so a read never
/// sees half a write, and a long scan can't hold up an answer being saved.
#[tauri::command]
async fn search_conversations(app: AppHandle, query: String) -> Result<Vec<find::Hit>, String> {
    let Some(query) = find::Query::new(&query) else {
        return Ok(Vec::new());
    };
    // It reads files, so not on a runtime thread.
    tauri::async_runtime::spawn_blocking(move || {
        Ok(find::search(open_store(&app)?.read_all()?, &query))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A conversation and its nodes. Nodes a quit left half-written are marked
/// interrupted on the way.
#[tauri::command]
fn get_conversation(
    app: AppHandle,
    write_lock: State<'_, WriteLock>,
    registry: State<'_, GenerationRegistry>,
    conversation_id: u64,
) -> Result<Conversation, String> {
    let _guard = lock(&write_lock)?;
    let store = open_store(&app)?;
    let mut conversation = store.get(conversation_id)?;
    if generation::recover(&mut conversation, |id| {
        registry.is_running(conversation_id, id)
    }) {
        // They show as interrupted either way; saving only spares the next read.
        if let Err(e) = store.save(&mut conversation) {
            eprintln!(
                "storage: couldn't mark interrupted nodes in conversation {conversation_id} ({e})"
            );
        }
    }
    Ok(conversation)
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

/// Ask `model` for a whole reply, for the app's own use: nothing of it is shown
/// or saved. Returns what arrived before `cancel` stopped it, if it did.
async fn complete(
    settings: &Settings,
    model: &str,
    system: &str,
    messages: Vec<Message>,
    cancel: &CancellationToken,
) -> Result<String, String> {
    let (provider, model) = providers::provider_for(model, settings)?;
    let request = ChatRequest {
        model,
        system: system.to_string(),
        messages,
    };
    let mut text = String::new();
    let mut sink = |event: StreamEvent| {
        if let StreamEvent::TextDelta(delta) = event {
            text.push_str(&delta);
        }
    };
    provider.stream(&request, &mut sink, cancel).await?;
    Ok(text)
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
    settings: &Settings,
    model: &str,
    question: &str,
    cancel: &CancellationToken,
) -> String {
    let messages = vec![Message::user(question)];
    let raw = match complete(settings, model, QUERY_SYSTEM, messages, cancel).await {
        Ok(text) => text,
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

const TITLE_SYSTEM: &str = "You name conversations. Given a question and the start of its answer, \
reply with ONLY a title for the conversation: 3 to 6 words, in the language of the question, \
saying what it is about. No quotes, no prefix, no full stop, no explanation.";

/// How much of the first question and answer the model is shown: the subject
/// is clear from the start, and a local model reads slowly.
const TITLE_CONTEXT: usize = 1200;
const TITLE_MAX_CHARS: usize = 60;
/// A title is a nicety. A model that can't write one in this long is stopped.
const TITLE_TIMEOUT: Duration = Duration::from_secs(60);

/// The node a conversation is titled from, if it should be titled now: it has
/// an answer that finished, and the user hasn't named the conversation.
fn node_to_title(conversation: &Conversation) -> Option<&Node> {
    if conversation.meta.title_source == TitleSource::User {
        return None;
    }
    conversation
        .nodes
        .iter()
        .filter(|node| node.status == NodeStatus::Complete && !node.answer.trim().is_empty())
        .min_by_key(|node| (node.created_at, node.id))
}

fn title_prompt(question: &str, answer: &str) -> String {
    let start = |text: &str| text.chars().take(TITLE_CONTEXT).collect::<String>();
    format!("Question:\n{}\n\nAnswer:\n{}\n\nTitle:", start(question), start(answer))
}

/// Title a conversation with the model that answered its first question: the
/// question already went there, so nothing goes anywhere new. Best-effort, like
/// `build_search_query`: None leaves the title as it is, because titles are
/// turned off, the user has chosen one, or the model gave nothing usable.
#[tauri::command]
async fn generate_title(
    app: AppHandle,
    write_lock: State<'_, WriteLock>,
    base_url: String,
    conversation_id: u64,
) -> Result<Option<ConversationMeta>, String> {
    let settings = Settings { base_url, ..read_settings(&app)? };
    if !settings.generate_titles {
        return Ok(None);
    }
    let (model, prompt) = {
        let _guard = lock(&write_lock)?;
        let conversation = open_store(&app)?.get(conversation_id)?;
        let Some(node) = node_to_title(&conversation) else {
            return Ok(None);
        };
        (node.model.clone(), title_prompt(&node.question, &node.answer))
    };

    let cancel = CancellationToken::new();
    let messages = vec![Message::user(&prompt)];
    let reply = tokio::time::timeout(TITLE_TIMEOUT, complete(&settings, &model, TITLE_SYSTEM, messages, &cancel));
    let raw = match reply.await {
        Ok(Ok(text)) => text,
        Ok(Err(e)) => {
            eprintln!("title: {model} couldn't write one ({e})");
            return Ok(None);
        }
        Err(_) => {
            eprintln!("title: {model} took too long to write one");
            return Ok(None);
        }
    };
    let Some(title) = sanitize_title(&raw) else {
        return Ok(None);
    };

    // Read again: the user may have renamed or deleted it meanwhile.
    let _guard = lock(&write_lock)?;
    let store = open_store(&app)?;
    let mut conversation = store.get(conversation_id)?;
    if conversation.meta.title_source == TitleSource::User {
        return Ok(None);
    }
    conversation.meta.title = title;
    store.save(&mut conversation)?;
    Ok(Some(conversation.meta))
}

/// A usable title from a model's reply, or `None`. Models wrap titles in
/// quotes or Markdown, label them, and add commentary, so take the first line
/// with anything in it and strip the decoration.
fn sanitize_title(raw: &str) -> Option<String> {
    let body = match raw.rfind("</think>") {
        Some(end) => &raw[end + "</think>".len()..],
        // Still thinking when it stopped: there's no title in there.
        None if raw.contains("<think>") => return None,
        None => raw,
    };
    let decoration = |c: char| c.is_whitespace() || "\"'`“”‘’«»*_#".contains(c);
    let title = body.lines().find_map(|line| {
        let mut line = line.trim_matches(decoration);
        for label in ["title:", "conversation title:"] {
            if line.get(..label.len()).is_some_and(|start| start.eq_ignore_ascii_case(label)) {
                line = line[label.len()..].trim_matches(decoration);
            }
        }
        let line = line.trim_end_matches('.').trim_matches(decoration);
        (!line.is_empty()).then(|| line.split_whitespace().collect::<Vec<_>>().join(" "))
    })?;
    if title.chars().count() <= TITLE_MAX_CHARS {
        return Some(title);
    }
    // Cut between words where there's a space to cut at.
    let cut: String = title.chars().take(TITLE_MAX_CHARS).collect();
    let splits_word = !title[cut.len()..].starts_with(' ');
    let end = if splits_word { cut.rfind(' ').unwrap_or(cut.len()) } else { cut.len() };
    Some(cut[..end].trim_end().to_string())
}

/// Ask a question: a new node under `request.parentId` (none starts a new
/// thread), or an unfinished one asked again (`request.retryOf`). The node is
/// saved before anything is sent to the model and the answer is saved as it
/// streams, while `channel` hears how it goes (see `generation::UiEvent`).
///
/// Returns the saved node however the reply ended, failures included. An
/// error means the request was refused and nothing was saved.
#[tauri::command]
async fn send_message(
    app: AppHandle,
    write_lock: State<'_, WriteLock>,
    registry: State<'_, GenerationRegistry>,
    channel: Channel<UiEvent>,
    base_url: String,
    request: Job,
) -> Result<Node, String> {
    let settings = Settings {
        base_url,
        ..read_settings(&app)?
    };
    let root = storage::data_dir(&app)?;
    // If the window has gone away, the answer is still written and saved.
    let ui = |event: UiEvent| channel.send(event).map_err(|e| e.to_string());
    let runner = Runner {
        root: &root,
        write_lock: write_lock.inner(),
        registry: registry.inner(),
        ui: &ui,
        flush_every: generation::FLUSH_EVERY,
    };
    let mut generation = runner.start(&request, now_ms())?;
    let cancel = generation.cancel_token().clone();
    let outcome = generation::stoppable(&cancel, async {
        let (provider, chat) = prepare(&settings, &request, &mut generation).await?;
        generation.stream(provider.as_ref(), &chat).await
    })
    .await;
    generation.finish(outcome)
}

/// Stop a generation, keeping what it has written so far. False if there's
/// none running by that id: it has finished, or hasn't started yet.
#[tauri::command]
fn cancel_generation(registry: State<'_, GenerationRegistry>, generation_id: String) -> bool {
    registry.cancel(&generation_id)
}

/// What happens between saving the node and streaming its answer: find the
/// provider, search the web if asked to, and build the request.
///
/// The model is shown the node's ancestors and nothing else, so a branch can
/// never see its siblings: the context comes from the saved tree, here, not
/// from the window.
async fn prepare(
    settings: &Settings,
    job: &Job,
    generation: &mut Generation<'_>,
) -> Result<(Box<dyn Provider>, ChatRequest), String> {
    let (provider, model) = providers::provider_for(&job.model, settings)?;
    let system = if settings.system_prompt.trim().is_empty() {
        DEFAULT_SYSTEM
    } else {
        settings.system_prompt.as_str()
    };
    let question = generation.question().to_string();

    // Optional web search: OpenYoke searches, RETRIEVES the result pages, and
    // puts their text into the prompt it SENDS, while the node keeps the
    // user's ORIGINAL question. This works the same for local and cloud
    // models. Any failure along the way falls back to the plain question. The
    // sources the model was shown are kept with the node, numbered as the
    // prompt numbered them.
    let prompt = if job.options.web_search {
        // Ask the model to turn the question into a search query first. Fed
        // the raw question, a search engine buries the few terms that matter
        // under a paragraph of prose and returns generic results.
        let query =
            build_search_query(settings, &job.model, &question, generation.cancel_token()).await;
        let results = search::search_and_retrieve(&query, &question).await;
        if results.is_empty() {
            question
        } else {
            generation.set_citations(search::citations(&results));
            format!(
                "{}Answer the following using the results above where relevant:\n\n{}",
                search::format_context(&results),
                question
            )
        }
    } else {
        question
    };
    let messages = tree::build_chat_messages(&generation.path(), &prompt);
    Ok((
        provider,
        ChatRequest {
            model,
            system: system.to_string(),
            messages,
        },
    ))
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

/// Move nodes and fold or unfold their follow-ups in the graph, in one write:
/// Tidy moves every node at once. Nothing is saved if any node is missing.
#[tauri::command]
fn update_layout(
    app: AppHandle,
    write_lock: State<'_, WriteLock>,
    conversation_id: u64,
    nodes: Vec<tree::NodeLayout>,
) -> Result<(), String> {
    let _guard = lock(&write_lock)?;
    let store = open_store(&app)?;
    let mut conversation = store.get(conversation_id)?;
    tree::apply_layout(&mut conversation.nodes, &nodes)
        .map_err(|id| format!("Node {id} not found"))?;
    store.save(&mut conversation)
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

/// Aggregate models across every configured provider for the model picker.
/// Each group is `{ provider, label, models: [ModelInfo, …] }`, and each model
/// says what it can do and whether it runs on this computer. The frontend
/// prefixes each id with its provider, so a chosen model is e.g.
/// `anthropic:claude-…`. Providers are asked all at once, so a slow one
/// doesn't hold up the rest.
#[tauri::command]
async fn list_all_models(app: AppHandle, base_url: String) -> Result<Value, String> {
    let settings = Settings { base_url, ..read_settings(&app)? };
    let configured = providers::configured(&settings);
    let listed = join_all(configured.iter().map(|p| providers::models(p.as_ref()))).await;
    let groups: Vec<Value> = configured
        .iter()
        .zip(listed)
        .map(|(provider, list)| {
            json!({
                "provider": provider.id(),
                "label": provider.label(),
                "models": list.models,
                "reachable": list.reachable,
            })
        })
        .collect();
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
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(links::navigation_guard())
        .manage(WriteLock::new(()))
        .manage(GenerationRegistry::default())
        .invoke_handler(tauri::generate_handler![
            get_storage_status,
            set_storage_dir,
            pick_folder,
            copy_text,
            open_link,
            load_settings,
            patch_settings,
            list_conversations,
            get_conversation,
            search_conversations,
            create_conversation,
            update_conversation,
            send_message,
            cancel_generation,
            generate_title,
            update_node_position,
            update_layout,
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
            generate_titles: false,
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
        assert!(!rewritten.generate_titles);
    }

    /// A settings.json written before `default_model` existed must still load.
    #[test]
    fn settings_without_default_model_still_parse() {
        let old = r#"{ "base_url": "http://127.0.0.1:11434", "default_model": "" }"#;
        let settings: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(settings.default_model, "");
        assert!(settings.anthropic_key.is_empty());
        assert!(settings.generate_titles, "on unless turned off");
    }

    #[test]
    fn a_patch_turns_generated_titles_off() {
        let mut settings = Settings::default();
        serde_json::from_value::<SettingsPatch>(json!({ "generate_titles": false })).unwrap().apply(&mut settings);
        assert!(!settings.generate_titles);
    }

    #[test]
    fn sanitize_title_takes_a_bare_title() {
        assert_eq!(sanitize_title("Moons of Jupiter").unwrap(), "Moons of Jupiter");
        assert_eq!(sanitize_title("Les lunes de Jupiter\n").unwrap(), "Les lunes de Jupiter");
    }

    #[test]
    fn sanitize_title_strips_decoration() {
        for raw in [
            "\"Moons of Jupiter\"",
            "“Moons of Jupiter”",
            "Title: Moons of Jupiter",
            "**Title:** \"Moons of Jupiter\"",
            "# Moons  of Jupiter",
            "Moons of Jupiter.",
            "\n\n`Moons of Jupiter`\n\nThis title says what it is about.",
        ] {
            assert_eq!(sanitize_title(raw).as_deref(), Some("Moons of Jupiter"), "{raw:?}");
        }
    }

    #[test]
    fn sanitize_title_drops_the_reasoning() {
        assert_eq!(
            sanitize_title("<think>\nThey ask about moons.\n</think>\n\nMoons of Jupiter").unwrap(),
            "Moons of Jupiter"
        );
        assert!(sanitize_title("<think>\nThey ask about").is_none(), "cut off while thinking");
    }

    #[test]
    fn sanitize_title_keeps_at_most_60_characters() {
        let long = sanitize_title(&"word ".repeat(30)).unwrap();
        assert!(long.chars().count() <= 60 && long.ends_with("word"), "{long:?} is cut between words");
        // Counted in characters, not bytes, and safe where there's no space.
        assert_eq!(sanitize_title(&"月".repeat(80)).unwrap().chars().count(), 60);
        let exact = format!("{} b", "a".repeat(60));
        assert_eq!(sanitize_title(&exact).unwrap(), "a".repeat(60));
    }

    #[test]
    fn sanitize_title_rejects_junk() {
        for raw in ["", "  \n ", "\"\"", "Title:", "***"] {
            assert!(sanitize_title(raw).is_none(), "{raw:?}");
        }
    }

    /// Run with `OPENYOKE_TITLE_MODEL=ollama:llama3.1:8b`, or any installed model.
    #[tokio::test]
    #[ignore = "requires Ollama"]
    async fn a_local_model_writes_a_usable_title() {
        let model = std::env::var("OPENYOKE_TITLE_MODEL").expect("set OPENYOKE_TITLE_MODEL");
        for (question, answer) in [
            ("why does my sourdough collapse when i bake it??", "Usually it is over-proofed: the gluten weakens and can't hold the gas."),
            ("Explain Rust lifetimes like I'm new to it", "A lifetime is how long a reference stays valid. The compiler checks it."),
            ("¿Cuántas lunas tiene Júpiter?", "Júpiter tiene 95 lunas reconocidas."),
        ] {
            let messages = vec![Message::user(&title_prompt(question, answer))];
            let raw = complete(&Settings::default(), &model, TITLE_SYSTEM, messages, &CancellationToken::new())
                .await
                .unwrap();
            let title = sanitize_title(&raw).expect("a title");
            println!("{question} -> {raw:?} -> {title}");
            assert!(title.split_whitespace().count() <= 10, "{title}");
        }
    }

    #[test]
    fn a_conversation_is_titled_from_its_first_finished_answer() {
        let mut conversation = Conversation::new(ConversationMeta { id: 1, ..Default::default() });
        assert!(node_to_title(&conversation).is_none(), "nothing asked yet");
        let mut failed = node_with(1, None);
        failed.status = NodeStatus::Failed { error: "no".into() };
        generation::add_node(&mut conversation, failed);
        assert!(node_to_title(&conversation).is_none(), "no answer to go on");
        generation::add_node(&mut conversation, node_with(2, None));
        generation::add_node(&mut conversation, node_with(3, Some(2)));
        assert_eq!(node_to_title(&conversation).unwrap().id, 2);
        conversation.meta.title_source = TitleSource::User;
        assert!(node_to_title(&conversation).is_none(), "the user's title stays");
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

    fn node_with(id: u64, parent: Option<u64>) -> Node {
        Node {
            id,
            parent_id: parent,
            question: "q".into(),
            answer: "a".into(),
            ..Default::default()
        }
    }

    #[test]
    fn deleting_the_active_path_falls_back_to_the_parent() {
        // 1 <- 2 <- 3, and 4 under 1; the active path ends at 3.
        let mut conversation = Conversation::new(ConversationMeta { id: 1, ..Default::default() });
        for (id, parent) in [(1, None), (2, Some(1)), (3, Some(2)), (4, Some(1))] {
            generation::add_node(&mut conversation, node_with(id, parent));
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
            generation::add_node(&mut conversation, node_with(id, parent));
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
