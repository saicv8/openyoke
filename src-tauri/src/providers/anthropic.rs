//! Anthropic (Claude) provider — the Messages API.

use std::collections::HashMap;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::{Cache, Capabilities, ChatRequest, Content, Message, Provider, Sink};
use crate::model::Usage;
use crate::stream::{self, Ending, Framing, StopReason, StreamEvent};

const API: &str = "https://api.anthropic.com/v1";
const VERSION: &str = "2023-06-01";

// --- Output sizing -----------------------------------------------------------
//
// `max_tokens` is required, and it caps EVERYTHING the model emits for one
// reply — on the current Claude models that includes the reasoning they do
// before answering, which is on by default and invisible to us (we only render
// `text` deltas). A cap sized for the visible answer alone gets partly eaten by
// that reasoning, and the reply stops mid-sentence with `stop_reason:
// max_tokens`. That was the bug: a fixed 8192 truncated long answers, silently,
// and the half-written text was saved as if it were complete.
//
// So we ask the model what its real ceiling is and use that.

/// Used only when the models endpoint can't tell us — the old fixed value.
const FALLBACK_MAX_TOKENS: u64 = 8192;

pub struct Anthropic {
    key: String,
}

impl Anthropic {
    /// `None` when there's no key.
    pub fn new(key: &str) -> Option<Self> {
        super::key(key).map(|key| Anthropic { key })
    }
}

impl Provider for Anthropic {
    fn id(&self) -> &'static str {
        "anthropic"
    }

    fn label(&self) -> &'static str {
        "Anthropic (Claude)"
    }

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<String>, String>> {
        Box::pin(list_models(&self.key))
    }

    fn fallback_models(&self) -> Vec<String> {
        vec![
            "claude-opus-5".into(),
            "claude-sonnet-5".into(),
            "claude-haiku-4-5".into(),
        ]
    }

    fn capabilities<'a>(&'a self, model: &'a str) -> BoxFuture<'a, Capabilities> {
        Box::pin(model_info(&self.key, model))
    }

    fn stream<'a>(
        &'a self,
        request: &'a ChatRequest,
        sink: &'a mut Sink<'_>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Ending, String>> {
        Box::pin(async move {
            let body = request_body(request, max_tokens(&self.key, &request.model).await);
            let http = stream::streaming_client()?
                .post(format!("{API}/messages"))
                .header("x-api-key", &self.key)
                .header("anthropic-version", VERSION)
                .json(&body);
            let Some(response) = stream::send(http, cancel).await? else {
                return Ok(Ending::Cancelled);
            };
            if !response.status().is_success() {
                let status = response.status();
                let text = response.text().await.unwrap_or_default();
                return Err(format!("Anthropic error ({status}): {text}"));
            }
            stream::read(
                response.bytes_stream(),
                Framing::Sse,
                decoder(),
                sink,
                cancel,
            )
            .await
        })
    }
}

/// Every model the key can use. Each entry says what that model can do, so
/// listing them fills the capabilities cache for all of them at once.
async fn list_models(key: &str) -> Result<Vec<String>, String> {
    let response = reqwest::Client::new()
        .get(format!("{API}/models?limit=1000"))
        .header("x-api-key", key)
        .header("anthropic-version", VERSION)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "Anthropic models list returned {}",
            response.status()
        ));
    }
    let data: Value = response.json().await.map_err(|e| e.to_string())?;
    let mut ids = Vec::new();
    for model in data["data"].as_array().into_iter().flatten() {
        if let Some(id) = model["id"].as_str() {
            MODELS.put(id.to_string(), parse_model(model));
            ids.push(id.to_string());
        }
    }
    Ok(ids)
}

/// What each model can do, from the models API, keyed by model id.
static MODELS: Cache = Cache::new();

/// What a model can do, from its entry in the models API (`/models` or
/// `/models/{id}`). Every Claude model can use tools, which the API has no
/// flag for. Anything else the entry leaves out comes from the model id.
pub fn parse_model(model: &Value) -> Capabilities {
    let known = known(model["id"].as_str().unwrap_or_default());
    let supported = |name: &str| model["capabilities"][name]["supported"].as_bool();
    let tokens = |name: &str| model[name].as_u64().filter(|&n| n > 0);
    Capabilities {
        vision: supported("image_input").unwrap_or(known.vision),
        pdf: supported("pdf_input").unwrap_or(known.pdf),
        tools: true,
        thinking: supported("thinking").unwrap_or(known.thinking),
        context_window: tokens("max_input_tokens"),
        max_output: tokens("max_tokens"),
    }
}

/// What's known about a Claude model from its id alone: every one since
/// Claude 3 reads images and PDFs and can use tools, and extended thinking
/// came with Claude 3.7.
fn known(id: &str) -> Capabilities {
    let thinking = !id.starts_with("claude-3-") || id.starts_with("claude-3-7");
    Capabilities {
        vision: true,
        pdf: true,
        tools: true,
        thinking,
        context_window: None,
        max_output: None,
    }
}

/// What `model` can do, asked once per model and cached. Listing the models
/// fills the cache, so this seldom has to ask. If the models API can't say,
/// the answer comes from the model id and is not cached.
async fn model_info(key: &str, model: &str) -> Capabilities {
    if let Some(hit) = MODELS.get(model) {
        return hit;
    }
    let fetched = async {
        let response = reqwest::Client::new()
            .get(format!("{API}/models/{model}"))
            .header("x-api-key", key)
            .header("anthropic-version", VERSION)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        Some(parse_model(&response.json::<Value>().await.ok()?))
    }
    .await;
    match fetched {
        Some(found) => {
            MODELS.put(model.to_string(), found.clone());
            found
        }
        None => known(model),
    }
}

/// The model's output ceiling, from the models API. Streaming is what makes
/// it safe to ask for the whole thing: a cap this large would risk an HTTP
/// timeout on a non-streamed request, and `max_tokens` is a limit rather than
/// a reservation, so nothing is spent by raising it.
async fn max_tokens(key: &str, model: &str) -> u64 {
    model_info(key, model)
        .await
        .max_output
        .unwrap_or(FALLBACK_MAX_TOKENS)
}

/// The `/messages` body. The system prompt is a top-level field, not a
/// message; the conversation alternates user and assistant turns and ends on
/// the new question, which is what the Messages API expects.
fn request_body(request: &ChatRequest, max_tokens: u64) -> Value {
    let mut body = json!({
        "model": request.model,
        "max_tokens": max_tokens,
        "messages": request.messages.iter().map(message).collect::<Vec<_>>(),
        "stream": true,
    });
    if !request.system.trim().is_empty() {
        body["system"] = json!(request.system);
    }
    body
}

/// One message. Text alone goes as a plain string; anything else as blocks.
fn message(message: &Message) -> Value {
    let content = match message.plain_text() {
        Some(text) => json!(text),
        None => message.content.iter().map(block).collect(),
    };
    json!({ "role": message.role.as_str(), "content": content })
}

fn block(content: &Content) -> Value {
    match content {
        Content::Text(text) => json!({ "type": "text", "text": text }),
        Content::Image { mime, data } => {
            json!({ "type": "image", "source": { "type": "base64", "media_type": mime, "data": data } })
        }
        Content::Document { name, mime, data } => json!({
            "type": "document",
            "title": name,
            "source": { "type": "base64", "media_type": mime, "data": data },
        }),
    }
}

/// A tool call whose arguments are still arriving.
struct PendingTool {
    id: String,
    name: String,
    input: String,
}

/// Decode the Messages API's stream events.
pub(super) fn decoder() -> impl FnMut(&Value) -> Vec<StreamEvent> {
    // Tool calls by content-block index: their arguments arrive as pieces of
    // JSON, complete only when the block stops.
    let mut tools: HashMap<u64, PendingTool> = HashMap::new();
    move |value: &Value| {
        let index = value.get("index").and_then(Value::as_u64).unwrap_or(0);
        match value.get("type").and_then(Value::as_str) {
            Some("message_start") => usage(value.pointer("/message/usage")),
            Some("content_block_start") => {
                let block = &value["content_block"];
                if block["type"] == "tool_use" {
                    let text = |key: &str| block[key].as_str().unwrap_or_default().to_string();
                    tools.insert(
                        index,
                        PendingTool {
                            id: text("id"),
                            name: text("name"),
                            input: String::new(),
                        },
                    );
                }
                vec![]
            }
            Some("content_block_delta") => {
                let delta = &value["delta"];
                let text = |key: &str| delta[key].as_str().unwrap_or_default().to_string();
                match delta["type"].as_str() {
                    Some("text_delta") => vec![StreamEvent::TextDelta(text("text"))],
                    Some("thinking_delta") => vec![StreamEvent::ThinkingDelta(text("thinking"))],
                    Some("input_json_delta") => {
                        if let Some(tool) = tools.get_mut(&index) {
                            tool.input.push_str(&text("partial_json"));
                        }
                        vec![]
                    }
                    _ => vec![],
                }
            }
            Some("content_block_stop") => match tools.remove(&index) {
                Some(tool) => vec![tool_call(tool)],
                None => vec![],
            },
            // Carries the stop reason, which ends the reply. Anything other
            // than a natural end means the text we have is not the whole
            // answer.
            Some("message_delta") => {
                let mut events = usage(value.get("usage"));
                if let Some(reason) = value.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    events.push(StreamEvent::Done(stop_reason(reason)));
                }
                events
            }
            Some("message_stop") => vec![StreamEvent::Done(StopReason::EndTurn)],
            // Overload and API errors arrive mid-stream, then the connection
            // ends. Without this they read as a normal finish.
            Some("error") => vec![StreamEvent::Failed(format!(
                "Anthropic: {}",
                value
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("the stream failed")
            ))],
            _ => vec![],
        }
    }
}

fn stop_reason(reason: &str) -> StopReason {
    match reason {
        "tool_use" => StopReason::ToolUse,
        "max_tokens" => StopReason::MaxTokens,
        "model_context_window_exceeded" => StopReason::ContextWindow,
        "refusal" => StopReason::Refusal,
        // end_turn, stop_sequence, pause_turn, and anything newer.
        _ => StopReason::EndTurn,
    }
}

fn usage(usage: Option<&Value>) -> Vec<StreamEvent> {
    let Some(usage) = usage else { return vec![] };
    let count = |key: &str| usage.get(key).and_then(Value::as_u64);
    vec![StreamEvent::Usage(Usage {
        input_tokens: count("input_tokens"),
        output_tokens: count("output_tokens"),
    })]
}

fn tool_call(tool: PendingTool) -> StreamEvent {
    // A call with no arguments streams none at all.
    let raw = if tool.input.trim().is_empty() {
        "{}"
    } else {
        &tool.input
    };
    match serde_json::from_str(raw) {
        Ok(input) => StreamEvent::ToolCall {
            id: tool.id,
            name: tool.name,
            input,
        },
        Err(_) => StreamEvent::Failed(format!(
            "Anthropic: the arguments for {} weren't valid JSON",
            tool.name
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::conformance::{self, fixture};
    use crate::stream::OUTPUT_LIMIT;

    fn replay(name: &str) -> (Vec<StreamEvent>, Result<Ending, String>) {
        conformance::replay(&fixture("anthropic", name), Framing::Sse, decoder)
    }

    #[test]
    fn streams_text_and_usage() {
        let (events, ending) = replay("text.sse");
        assert_eq!(
            events,
            vec![
                StreamEvent::Usage(Usage {
                    input_tokens: Some(25),
                    output_tokens: Some(1)
                }),
                StreamEvent::TextDelta("Hello".into()),
                StreamEvent::TextDelta(", world.".into()),
                StreamEvent::Usage(Usage {
                    input_tokens: None,
                    output_tokens: Some(12)
                }),
            ]
        );
        assert_eq!(ending, Ok(Ending::Done(StopReason::EndTurn)));
    }

    /// The regression this exists to catch: the model ran out of room, and
    /// the answer we have breaks off mid-sentence.
    #[test]
    fn max_tokens_is_a_cutoff() {
        let (_, ending) = replay("max-tokens.sse");
        let ending = ending.unwrap();
        assert_eq!(ending, Ending::Done(StopReason::MaxTokens));
        assert_eq!(ending.cutoff().as_deref(), Some(OUTPUT_LIMIT));
    }

    /// A mid-stream error used to be indistinguishable from a finished reply.
    #[test]
    fn a_mid_stream_error_keeps_the_text_so_far() {
        let (events, ending) = replay("error.sse");
        assert_eq!(conformance::text(&events), "Partial");
        assert_eq!(ending, Ok(Ending::Broken("Anthropic: Overloaded".into())));
    }

    #[test]
    fn a_tool_call_arrives_whole() {
        let (events, ending) = replay("tool-use.sse");
        assert_eq!(conformance::text(&events), "Let me check.");
        assert_eq!(
            conformance::tool_calls(&events),
            vec![(
                "toolu_01".to_string(),
                "get_weather".to_string(),
                json!({ "city": "Paris" })
            )]
        );
        assert_eq!(ending, Ok(Ending::Done(StopReason::ToolUse)));
    }

    /// Reasoning shares the `content_block_delta` type but is not the answer.
    #[test]
    fn thinking_is_kept_apart_from_the_answer() {
        let (events, ending) = replay("thinking.sse");
        assert_eq!(conformance::thinking(&events), "The user wants a greeting.");
        assert_eq!(conformance::text(&events), "Hello!");
        assert_eq!(ending, Ok(Ending::Done(StopReason::EndTurn)));
    }

    #[test]
    fn stop_reasons() {
        assert_eq!(stop_reason("end_turn"), StopReason::EndTurn);
        assert_eq!(stop_reason("stop_sequence"), StopReason::EndTurn);
        assert_eq!(stop_reason("tool_use"), StopReason::ToolUse);
        assert_eq!(stop_reason("refusal"), StopReason::Refusal);
        assert_eq!(
            stop_reason("model_context_window_exceeded"),
            StopReason::ContextWindow
        );
    }

    #[test]
    fn unreadable_tool_arguments_are_an_error_not_an_empty_call() {
        let tool = PendingTool {
            id: "t".into(),
            name: "f".into(),
            input: "{\"a\":".into(),
        };
        assert!(matches!(tool_call(tool), StreamEvent::Failed(_)));
        let none = PendingTool {
            id: "t".into(),
            name: "f".into(),
            input: String::new(),
        };
        assert_eq!(
            tool_call(none),
            StreamEvent::ToolCall {
                id: "t".into(),
                name: "f".into(),
                input: json!({})
            }
        );
    }

    #[test]
    fn ignores_non_content_events() {
        let mut decode = decoder();
        assert!(decode(&json!({ "type": "ping" })).is_empty());
        assert!(decode(&json!({ "type": "content_block_delta", "delta": { "type": "signature_delta", "signature": "x" } })).is_empty());
    }

    #[test]
    fn golden_request_body() {
        assert_eq!(
            request_body(&conformance::request(), 64_000),
            fixture_json("request.json")
        );
        assert_eq!(
            request_body(&conformance::request_with_attachments(), 64_000),
            fixture_json("request-attachments.json")
        );
    }

    /// No system prompt, no `system` field: a blank one is not sent.
    #[test]
    fn a_blank_system_prompt_is_left_out() {
        let request = ChatRequest {
            system: " ".into(),
            ..conformance::request()
        };
        assert!(request_body(&request, 1).get("system").is_none());
    }

    /// The shape of a model in the models API, trimmed to what is read.
    #[test]
    fn a_model_entry_gives_its_limits_and_capabilities() {
        let entry = json!({
            "type": "model",
            "id": "claude-opus-5-5",
            "max_input_tokens": 1_000_000,
            "max_tokens": 128_000,
            "capabilities": {
                "image_input": { "supported": true },
                "pdf_input": { "supported": false },
                "thinking": { "supported": true, "types": { "adaptive": { "supported": true } } },
            },
        });
        assert_eq!(
            parse_model(&entry),
            Capabilities {
                vision: true,
                pdf: false,
                tools: true,
                thinking: true,
                context_window: Some(1_000_000),
                max_output: Some(128_000),
            }
        );
    }

    /// An entry with no capabilities, or limits of zero, falls back to the
    /// model id and leaves the limits unknown.
    #[test]
    fn what_an_entry_leaves_out_comes_from_the_id() {
        let entry =
            json!({ "id": "claude-3-5-haiku-20241022", "max_tokens": 0, "capabilities": null });
        let found = parse_model(&entry);
        assert!(found.vision && found.pdf && found.tools);
        assert!(!found.thinking, "extended thinking came with Claude 3.7");
        assert_eq!((found.context_window, found.max_output), (None, None));

        assert!(parse_model(&json!({ "id": "claude-3-7-sonnet-latest" })).thinking);
        assert!(parse_model(&json!({ "id": "claude-sonnet-5" })).thinking);
    }

    fn fixture_json(name: &str) -> Value {
        serde_json::from_slice(&fixture("anthropic", name)).unwrap()
    }
}
