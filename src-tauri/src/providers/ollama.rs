//! Ollama provider, and everything else OpenYoke asks of Ollama: listing,
//! downloading and deleting local models.

use std::time::Duration;

use futures_util::future::BoxFuture;
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use tauri::ipc::Channel;
use tokio_util::sync::CancellationToken;

use super::{Cache, Capabilities, ChatRequest, Content, Message, Provider, Sink};
use crate::model::Usage;
use crate::stream::{self, Ending, Framing, StopReason, StreamEvent};

fn normalize(base_url: &str) -> String {
    base_url.trim_end_matches('/').to_string()
}

pub struct Ollama {
    base_url: String,
}

impl Ollama {
    pub fn new(base_url: &str) -> Self {
        Ollama { base_url: normalize(base_url) }
    }
}

impl Provider for Ollama {
    fn id(&self) -> &'static str {
        "ollama"
    }

    fn label(&self) -> &'static str {
        // Not "(local)": an Ollama on another machine isn't, and the picker
        // says which it is from `local()`.
        "Ollama"
    }

    /// Ollama usually runs here, but it can be pointed at another machine.
    fn local(&self) -> bool {
        super::is_loopback(&self.base_url)
    }

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<String>, String>> {
        Box::pin(async move { list_models(&self.base_url).await.map(|models| model_names(&models)) })
    }

    fn capabilities<'a>(&'a self, model: &'a str) -> BoxFuture<'a, Capabilities> {
        Box::pin(async move { show(&self.base_url, model).await.unwrap_or_default() })
    }

    /// Streamed as NDJSON, one object per line. No total timeout: a long reply
    /// may legitimately take minutes to generate.
    fn stream<'a>(
        &'a self,
        request: &'a ChatRequest,
        sink: &'a mut Sink<'_>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Ending, String>> {
        Box::pin(async move {
            let body = request_body(request, max_context(&self.base_url, &request.model).await)?;
            let http = stream::streaming_client()?.post(format!("{}/api/chat", self.base_url)).json(&body);
            let Some(response) = stream::send(http, cancel).await? else {
                return Ok(Ending::Cancelled);
            };
            if !response.status().is_success() {
                let status = response.status();
                let text = response.text().await.unwrap_or_default();
                return Err(format!("Chat failed ({status}): {text}"));
            }
            stream::read(response.bytes_stream(), Framing::Ndjson, decoder(), sink, cancel).await
        })
    }
}

// --- Context window sizing ---------------------------------------------------
//
// Ollama defaults to a small context and SILENTLY DISCARDS whatever doesn't fit
// — from the front of the prompt, which is exactly where the conversation
// history lives. Measured against a live instance: an ~8,000-token prompt was
// processed as 2,050 tokens by default, and as 8,027 with `num_ctx` set. Left
// unset, a long thread (or any answer with web results injected) loses its
// earlier turns and the model appears to forget the conversation.
//
// So we size `num_ctx` to the prompt on every call, clamped to what the model
// actually supports.

/// Never ask for less than this, so short chats still have room to grow.
const MIN_CTX: u64 = 4096;
/// Ceiling used when a model's true maximum can't be determined.
const FALLBACK_MAX_CTX: u64 = 32_768;
/// Room reserved for the reply on top of the prompt estimate.
const RESPONSE_HEADROOM: u64 = 2048;

/// Conservative chars-per-token ratio. Real English averages ~4; we use 3 so
/// the estimate errs high — overshooting costs a little memory, undershooting
/// silently truncates the conversation, which is the bug being fixed.
const CHARS_PER_TOKEN: u64 = 3;

/// Pull `<arch>.context_length` out of an `/api/show` payload. The key is
/// prefixed with the architecture (`llama.`, `qwen2.`, …), so match on the
/// suffix rather than enumerating architectures.
pub fn parse_max_context(show: &Value) -> Option<u64> {
    show.get("model_info")?
        .as_object()?
        .iter()
        .find(|(k, _)| k.ends_with(".context_length"))
        .and_then(|(_, v)| v.as_u64())
}

/// The model's maximum context. Falls back to `FALLBACK_MAX_CTX` when Ollama
/// can't tell us.
async fn max_context(base_url: &str, model: &str) -> u64 {
    show(base_url, model)
        .await
        .and_then(|c| c.context_window)
        .unwrap_or(FALLBACK_MAX_CTX)
}

// --- Capabilities ------------------------------------------------------------

/// What each model can do, from `/api/show`, keyed by server and model.
/// Cleared whenever a model is downloaded or deleted, since a tag can then
/// name a different model.
static SHOWN: Cache = Cache::new();

/// What a model can do, from its `/api/show` payload. Newer versions of
/// Ollama list `capabilities`; for older ones, a model with a vision projector
/// reads images and the rest can't be told. Ollama can't read a PDF as one,
/// and it caps a reply only by the context, so neither is ever set.
pub fn parse_capabilities(show: &Value) -> Capabilities {
    let listed: Vec<&str> = show["capabilities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let projector = show["projector_info"]
        .as_object()
        .is_some_and(|p| !p.is_empty());
    Capabilities {
        vision: listed.contains(&"vision") || projector,
        pdf: false,
        tools: listed.contains(&"tools"),
        thinking: listed.contains(&"thinking"),
        context_window: parse_max_context(show),
        max_output: None,
    }
}

/// What `model` can do, asked once per model and server and cached. `None`
/// when Ollama doesn't answer, or doesn't know the model.
async fn show(base_url: &str, model: &str) -> Option<Capabilities> {
    let base_url = normalize(base_url);
    let key = format!("{base_url} {model}");
    if let Some(hit) = SHOWN.get(&key) {
        return Some(hit);
    }
    let response = reqwest::Client::new()
        .post(format!("{base_url}/api/show"))
        .json(&json!({ "model": model }))
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let found = parse_capabilities(&response.json::<Value>().await.ok()?);
    SHOWN.put(key, found.clone());
    Some(found)
}

/// Estimated prompt size in tokens, from the assembled messages plus system.
fn estimate_tokens(system: &str, messages: &[Value]) -> u64 {
    let content: usize = messages
        .iter()
        .filter_map(|m| m.get("content").and_then(|c| c.as_str()))
        .map(str::len)
        .sum();
    // A few tokens of chat-template scaffolding wrap every message.
    let overhead = messages.len() as u64 * 8;
    (content + system.len()) as u64 / CHARS_PER_TOKEN + overhead
}

/// Choose `num_ctx` for this request.
///
/// Rounded up to a power of two on purpose: Ollama reallocates the KV cache
/// whenever the requested size changes, so snapping to a few discrete sizes
/// keeps consecutive turns on the same allocation instead of paying that cost
/// on every message.
pub fn choose_num_ctx(system: &str, messages: &[Value], model_max: u64) -> u64 {
    let needed = estimate_tokens(system, messages) + RESPONSE_HEADROOM;
    let ceiling = model_max.max(MIN_CTX);
    needed.next_power_of_two().clamp(MIN_CTX, ceiling)
}

/// Streamed progress for a model download, delivered to the frontend over a
/// Tauri channel. `serde` camelCases the fields to match JS conventions.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullProgress {
    pub status: String,
    pub total: Option<u64>,
    pub completed: Option<u64>,
    pub done: bool,
    pub error: Option<String>,
}

// --- Pure helpers (unit-tested below) ---------------------------------------

/// Shape Ollama's `/api/tags` payload into `{ name, size }` entries.
pub fn parse_models(payload: &Value) -> Value {
    let models: Vec<Value> = payload
        .get("models")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .map(|item| json!({ "name": item.get("name"), "size": item.get("size") }))
                .collect()
        })
        .unwrap_or_default();
    json!({ "models": models })
}

/// The model names from a `parse_models` listing.
fn model_names(models: &Value) -> Vec<String> {
    models["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["name"].as_str().map(String::from))
        .collect()
}

/// Convert one streamed NDJSON line from `/api/pull` into a `PullProgress`.
fn to_progress(value: &Value) -> PullProgress {
    let status = value
        .get("status")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .to_string();
    let error = value
        .get("error")
        .and_then(|s| s.as_str())
        .map(|s| s.to_string());
    PullProgress {
        done: status == "success",
        total: value.get("total").and_then(|t| t.as_u64()),
        completed: value.get("completed").and_then(|c| c.as_u64()),
        error,
        status,
    }
}

// --- Backend calls ----------------------------------------------------------

pub async fn list_models(base_url: &str) -> Result<Value, String> {
    let url = format!("{}/api/tags", normalize(base_url));
    match reqwest::Client::new()
        .get(&url)
        .timeout(Duration::from_secs(10))
        .send()
        .await
    {
        Ok(response) => {
            let payload: Value = response.json().await.map_err(|e| e.to_string())?;
            Ok(parse_models(&payload))
        }
        Err(_) => Ok(json!({
            "models": [],
            "message": "Ollama is not reachable. Start it locally to load models.",
        })),
    }
}

/// The `/api/chat` body. The system prompt goes inline, as the first message.
fn request_body(request: &ChatRequest, model_max: u64) -> Result<Value, String> {
    let messages = request.messages.iter().map(message).collect::<Result<Vec<_>, _>>()?;
    let num_ctx = choose_num_ctx(&request.system, &messages, model_max);
    Ok(json!({
        "model": request.model,
        "messages": super::with_system(&request.system, messages),
        "stream": true,
        // Without this Ollama truncates the prompt and the thread loses its
        // history. See the context-window notes at the top of this module.
        "options": { "num_ctx": num_ctx },
    }))
}

/// One message: its text as `content`, and its images, if any, as `images`.
/// Ollama has no way to take a document; one should arrive here as text.
fn message(message: &Message) -> Result<Value, String> {
    let mut text = Vec::new();
    let mut images = Vec::new();
    for content in &message.content {
        match content {
            Content::Text(t) => text.push(t.as_str()),
            Content::Image { data, .. } => images.push(data.as_str()),
            Content::Document { name, .. } => {
                return Err(format!("Ollama models can't read documents, so {name} can't be sent as one."))
            }
        }
    }
    let mut value = json!({ "role": message.role.as_str(), "content": text.join("\n\n") });
    if !images.is_empty() {
        value["images"] = json!(images);
    }
    Ok(value)
}

/// Decode `/api/chat` lines.
pub(super) fn decoder() -> impl FnMut(&Value) -> Vec<StreamEvent> {
    // Ollama says "stop" whether or not the reply was tool calls, so count them.
    let mut calls = 0usize;
    move |value: &Value| {
        if let Some(error) = value["error"].as_str() {
            return vec![StreamEvent::Failed(error.to_string())];
        }
        let message = &value["message"];
        let mut events = Vec::new();
        if let Some(thinking) = message["thinking"].as_str() {
            events.push(StreamEvent::ThinkingDelta(thinking.to_string()));
        }
        if let Some(text) = message["content"].as_str() {
            events.push(StreamEvent::TextDelta(text.to_string()));
        }
        for call in message["tool_calls"].as_array().into_iter().flatten() {
            calls += 1;
            events.push(tool_call(call, calls));
        }
        // The terminal line. Without checking it, a stream that dies partway
        // reads exactly like a completed answer.
        if value["done"] == true {
            let count = |key: &str| value[key].as_u64();
            let usage = Usage {
                input_tokens: count("prompt_eval_count"),
                output_tokens: count("eval_count"),
            };
            if usage != Usage::default() {
                events.push(StreamEvent::Usage(usage));
            }
            let reason = match value["done_reason"].as_str() {
                // Generation ran into the context window rather than
                // finishing: the answer breaks off mid-sentence.
                Some("length") => StopReason::ContextWindow,
                _ if calls > 0 => StopReason::ToolUse,
                _ => StopReason::EndTurn,
            };
            events.push(StreamEvent::Done(reason));
        }
        events
    }
}

/// One of `message.tool_calls`. Its arguments are an object; older servers
/// sent them as a JSON string.
fn tool_call(call: &Value, number: usize) -> StreamEvent {
    let function = &call["function"];
    let name = function["name"].as_str().unwrap_or_default().to_string();
    let input = match &function["arguments"] {
        Value::Null => json!({}),
        Value::String(raw) => match serde_json::from_str(raw) {
            Ok(input) => input,
            Err(_) => return StreamEvent::Failed(format!("the arguments for {name} weren't valid JSON")),
        },
        input => input.clone(),
    };
    let id = call["id"].as_str().map_or_else(|| format!("call_{number}"), String::from);
    StreamEvent::ToolCall { id, name, input }
}

pub async fn delete_model(base_url: &str, model: &str) -> Result<Value, String> {
    let url = format!("{}/api/delete", normalize(base_url));
    let response = reqwest::Client::new()
        .delete(&url)
        .json(&json!({ "model": model }))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| e.to_string());
    SHOWN.clear();
    let response = response?;

    if response.status().is_success() {
        Ok(json!({ "ok": true }))
    } else {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        Err(format!("Delete failed ({status}): {text}"))
    }
}

/// Download a model, streaming NDJSON progress lines to `channel` as they
/// arrive. Ollama can send gigabytes over minutes, so we never buffer the whole
/// body — we parse line-by-line off the byte stream.
pub async fn pull_model(
    base_url: &str,
    model: &str,
    channel: Channel<PullProgress>,
) -> Result<(), String> {
    let pulled = pull(base_url, model, channel).await;
    // Pulling a tag again can replace the model it names.
    SHOWN.clear();
    pulled
}

async fn pull(base_url: &str, model: &str, channel: Channel<PullProgress>) -> Result<(), String> {
    let url = format!("{}/api/pull", normalize(base_url));
    let response = reqwest::Client::new()
        .post(&url)
        .json(&json!({ "model": model, "stream": true }))
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(format!("Pull failed ({status}): {text}"));
    }

    let mut stream = response.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        buffer.extend_from_slice(&chunk);

        // Emit every complete NDJSON line; keep any partial tail in the buffer.
        while let Some(newline) = buffer.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=newline).collect();
            let trimmed = &line[..line.len() - 1];
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(value) = serde_json::from_slice::<Value>(trimmed) {
                let progress = to_progress(&value);
                let error = progress.error.clone();
                let done = progress.done;
                channel.send(progress).map_err(|e| e.to_string())?;
                if let Some(error) = error {
                    return Err(error);
                }
                if done {
                    return Ok(());
                }
            }
        }
    }

    // Flush a trailing line that wasn't newline-terminated.
    if !buffer.is_empty() {
        if let Ok(value) = serde_json::from_slice::<Value>(&buffer) {
            let progress = to_progress(&value);
            let error = progress.error.clone();
            channel.send(progress).map_err(|e| e.to_string())?;
            if let Some(error) = error {
                return Err(error);
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::conformance::{self, fixture};

    fn msgs(contents: &[&str]) -> Vec<Value> {
        contents.iter().map(|c| json!({ "role": "user", "content": c })).collect()
    }

    #[test]
    fn choose_num_ctx_floors_at_min() {
        assert_eq!(choose_num_ctx("sys", &msgs(&["hi"]), 131_072), MIN_CTX);
    }

    #[test]
    fn choose_num_ctx_grows_with_the_prompt() {
        // ~60k chars of web context is ~20k tokens; the window must cover it
        // rather than letting Ollama silently drop the conversation history.
        let big = "x".repeat(60_000);
        let chosen = choose_num_ctx("sys", &msgs(&[&big]), 131_072);
        assert!(chosen >= 20_000 + RESPONSE_HEADROOM, "chose only {chosen}");
        assert!(chosen.is_power_of_two(), "{chosen} is not a power of two");
    }

    /// Never request more than the model can do — Ollama would either error or
    /// waste the allocation.
    #[test]
    fn choose_num_ctx_clamps_to_model_maximum() {
        let big = "x".repeat(200_000);
        assert_eq!(choose_num_ctx("sys", &msgs(&[&big]), 8192), 8192);
    }

    /// A model reporting a tiny maximum must not push us below the floor.
    #[test]
    fn choose_num_ctx_min_wins_over_small_maximum() {
        assert_eq!(choose_num_ctx("sys", &msgs(&["hi"]), 512), MIN_CTX);
    }

    #[test]
    fn choose_num_ctx_counts_the_whole_thread_not_just_the_last_turn() {
        let turn = "y".repeat(5_000);
        let one = choose_num_ctx("sys", &msgs(&[&turn]), 131_072);
        let many = choose_num_ctx("sys", &msgs(&[&turn, &turn, &turn, &turn, &turn]), 131_072);
        assert!(many > one, "history ignored: {many} vs {one}");
    }

    #[test]
    fn parse_max_context_reads_any_architecture_prefix() {
        let show = json!({ "model_info": { "llama.context_length": 131_072 } });
        assert_eq!(parse_max_context(&show), Some(131_072));
        let show = json!({ "model_info": { "qwen2.context_length": 32_768 } });
        assert_eq!(parse_max_context(&show), Some(32_768));
    }

    #[test]
    fn parse_max_context_absent_is_none() {
        assert_eq!(parse_max_context(&json!({ "model_info": {} })), None);
        assert_eq!(parse_max_context(&json!({})), None);
    }

    /// The shape of `/api/show` from Ollama 0.31 for `llama3.2:1b`, trimmed.
    #[test]
    fn capabilities_come_from_the_listed_array() {
        let show = json!({
            "capabilities": ["completion", "tools"],
            "model_info": { "general.architecture": "llama", "llama.context_length": 131_072 },
        });
        assert_eq!(
            parse_capabilities(&show),
            Capabilities {
                tools: true,
                context_window: Some(131_072),
                ..Capabilities::default()
            }
        );

        let show = json!({ "capabilities": ["completion", "vision", "tools", "thinking"] });
        let found = parse_capabilities(&show);
        assert!(found.vision && found.tools && found.thinking);
        assert!(!found.pdf, "Ollama can't read a PDF as one");
    }

    /// Older Ollama has no `capabilities`. A vision projector still says the
    /// model reads images; the rest can't be told.
    #[test]
    fn without_the_array_a_projector_means_vision() {
        let show = json!({
            "projector_info": { "clip.has_vision_encoder": true },
            "model_info": { "llama.context_length": 4096 },
        });
        assert_eq!(
            parse_capabilities(&show),
            Capabilities {
                vision: true,
                context_window: Some(4096),
                ..Capabilities::default()
            }
        );
        assert_eq!(
            parse_capabilities(&json!({ "projector_info": {} })),
            Capabilities::default()
        );
        assert_eq!(parse_capabilities(&json!({})), Capabilities::default());
    }

    /// The regression this sizing exists to prevent: with a large block of web
    /// context ahead of the question, the model must still see the earlier
    /// turns. Asserts on `prompt_eval_count` — the count Ollama reports for
    /// what it ACTUALLY processed, which is how the truncation was found.
    /// Run with `cargo test -- --ignored` (needs Ollama + llama3.2:1b).
    #[tokio::test]
    #[ignore = "requires a running Ollama with llama3.2:1b"]
    async fn num_ctx_prevents_prompt_truncation() {
        let base = "http://127.0.0.1:11434";
        let model = "llama3.2:1b";
        let system = "You are helpful.";
        // ~60k chars of retrieved page text, as the aggressive web caps allow.
        let web = "Lorem ipsum dolor sit amet. ".repeat(2_200);
        let messages = vec![
            json!({ "role": "user", "content": "I am building a bridge out of bamboo in Kerala." }),
            json!({ "role": "assistant", "content": "A bamboo bridge in Kerala sounds great!" }),
            json!({ "role": "user", "content": format!("{web}\n\nWhat material am I using?") }),
        ];

        let chosen = choose_num_ctx(system, &messages, max_context(base, model).await);
        let sent = super::super::with_system(system, messages.clone());

        // How many prompt tokens Ollama actually processed, with and without
        // our sizing. Comparing the two is the proof; a fixed threshold would
        // just encode this machine's tokenizer.
        async fn processed(base: &str, model: &str, sent: &[Value], num_ctx: Option<u64>) -> u64 {
            let mut options = json!({ "num_predict": 1 });
            if let Some(n) = num_ctx {
                options["num_ctx"] = json!(n);
            }
            let response = reqwest::Client::new()
                .post(format!("{base}/api/chat"))
                .json(&json!({ "model": model, "messages": sent, "stream": false, "options": options }))
                .timeout(Duration::from_secs(300))
                .send()
                .await
                .expect("ollama reachable");
            response.json::<Value>().await.expect("json body")["prompt_eval_count"]
                .as_u64()
                .expect("prompt_eval_count")
        }

        let with_sizing = processed(base, model, &sent, Some(chosen)).await;
        let default = processed(base, model, &sent, None).await;

        assert!(
            with_sizing > default * 4,
            "sizing barely helped: {with_sizing} vs {default} tokens processed"
        );
        // The window must be able to hold the whole prompt, or the front of it
        // (the conversation history) is silently discarded.
        assert!(
            chosen >= with_sizing,
            "window {chosen} is smaller than the {with_sizing}-token prompt"
        );
    }

    #[test]
    fn parse_models_maps_name_and_size() {
        let payload = json!({ "models": [{ "name": "llama3.2", "size": 2019393792_u64 }] });
        assert_eq!(
            parse_models(&payload),
            json!({ "models": [{ "name": "llama3.2", "size": 2019393792_u64 }] })
        );
    }

    #[test]
    fn parse_models_handles_missing_key() {
        assert_eq!(parse_models(&json!({})), json!({ "models": [] }));
    }

    fn replay(name: &str) -> (Vec<StreamEvent>, Result<Ending, String>) {
        conformance::replay(&fixture("ollama", name), Framing::Ndjson, decoder)
    }

    #[test]
    fn streams_text_and_usage() {
        let (events, ending) = replay("text.ndjson");
        assert_eq!(conformance::text(&events), "Hello, it's nice to meet you.");
        assert_eq!(
            events.last(),
            Some(&StreamEvent::Usage(Usage { input_tokens: Some(31), output_tokens: Some(10) }))
        );
        assert_eq!(ending, Ok(Ending::Done(StopReason::EndTurn)));
    }

    /// Running out of context stops generation mid-sentence. A normal stop
    /// must not be reported the same way.
    #[test]
    fn a_length_stop_is_a_cutoff() {
        let (events, ending) = replay("length.ndjson");
        assert_eq!(conformance::text(&events), "The lighthouse stood tall and");
        let ending = ending.unwrap();
        assert_eq!(ending, Ending::Done(StopReason::ContextWindow));
    }

    #[test]
    fn a_tool_call_ends_as_tool_use() {
        let (events, ending) = replay("tool-call.ndjson");
        assert_eq!(
            conformance::tool_calls(&events),
            vec![("call_3o1q00jg".to_string(), "get_weather".to_string(), json!({ "city": "Paris" }))]
        );
        assert_eq!(ending, Ok(Ending::Done(StopReason::ToolUse)));
    }

    /// An error mid-answer keeps the answer so far, like every other provider.
    #[test]
    fn a_mid_stream_error_keeps_the_text_so_far() {
        let (events, ending) = replay("error.ndjson");
        assert_eq!(conformance::text(&events), "The answer is");
        let error = "an error was encountered while running the model: unexpected EOF";
        assert_eq!(ending, Ok(Ending::Broken(error.into())));
    }

    #[test]
    fn thinking_is_kept_apart_from_the_answer() {
        let (events, ending) = replay("thinking.ndjson");
        assert_eq!(conformance::thinking(&events), "The user wants a greeting.");
        assert_eq!(conformance::text(&events), "Hello!");
        assert_eq!(ending, Ok(Ending::Done(StopReason::EndTurn)));
    }

    #[test]
    fn tool_arguments_sent_as_a_string_are_parsed() {
        let call = json!({ "function": { "name": "f", "arguments": "{\"a\":1}" } });
        let expected = StreamEvent::ToolCall { id: "call_2".into(), name: "f".into(), input: json!({ "a": 1 }) };
        assert_eq!(tool_call(&call, 2), expected);
        let bad = json!({ "function": { "name": "f", "arguments": "{" } });
        assert!(matches!(tool_call(&bad, 1), StreamEvent::Failed(_)));
    }

    #[test]
    fn golden_request_body() {
        let golden = |name: &str| serde_json::from_slice::<Value>(&fixture("ollama", name)).unwrap();
        assert_eq!(request_body(&conformance::request(), 131_072), Ok(golden("request.json")));
        let images_only = ChatRequest {
            messages: vec![Message {
                role: super::super::Role::User,
                content: conformance::request_with_attachments().messages[0]
                    .content
                    .iter()
                    .filter(|c| !matches!(c, Content::Document { .. }))
                    .cloned()
                    .collect(),
            }],
            ..conformance::request_with_attachments()
        };
        assert_eq!(request_body(&images_only, 131_072), Ok(golden("request-attachments.json")));
    }

    /// Never dropped quietly: a document Ollama can't take is an error.
    #[test]
    fn a_document_is_refused_not_dropped() {
        let error = request_body(&conformance::request_with_attachments(), 131_072).unwrap_err();
        assert!(error.contains("notes.pdf"), "{error}");
    }

    #[test]
    fn model_names_come_from_the_listing() {
        let listing = parse_models(&json!({ "models": [{ "name": "a" }, { "name": "b:1b" }] }));
        assert_eq!(model_names(&listing), vec!["a", "b:1b"]);
        assert!(model_names(&json!({ "models": [], "message": "unreachable" })).is_empty());
    }

    #[test]
    fn to_progress_marks_success_done() {
        let p = to_progress(&json!({ "status": "success" }));
        assert!(p.done);
        assert!(p.error.is_none());
    }

    #[test]
    fn to_progress_reads_byte_counts() {
        let p = to_progress(&json!({
            "status": "downloading", "total": 100, "completed": 40
        }));
        assert!(!p.done);
        assert_eq!(p.total, Some(100));
        assert_eq!(p.completed, Some(40));
    }

    #[test]
    fn to_progress_surfaces_error() {
        let p = to_progress(&json!({ "error": "file does not exist" }));
        assert_eq!(p.error.as_deref(), Some("file does not exist"));
    }
}
