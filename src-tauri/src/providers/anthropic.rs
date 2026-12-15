//! Anthropic (Claude) provider — the Messages API.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::{ChatRequest, Content, Message, Provider, Sink};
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

async fn list_models(key: &str) -> Result<Vec<String>, String> {
    let response = reqwest::Client::new()
        .get(format!("{API}/models"))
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
    let ids = data
        .get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(|i| i.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default();
    Ok(ids)
}

fn max_tokens_cache() -> &'static Mutex<HashMap<String, u64>> {
    static CACHE: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `max_tokens` from a `/models/{id}` payload — the model's own output ceiling.
pub fn parse_max_tokens(model: &Value) -> Option<u64> {
    model.get("max_tokens").and_then(|m| m.as_u64())
}

/// The model's output ceiling, asked once per model and cached. Streaming is
/// what makes it safe to ask for the whole thing: a cap this large would risk
/// an HTTP timeout on a non-streamed request, and `max_tokens` is a limit
/// rather than a reservation, so nothing is spent by raising it.
async fn max_tokens(key: &str, model: &str) -> u64 {
    if let Some(hit) = max_tokens_cache()
        .lock()
        .ok()
        .and_then(|c| c.get(model).copied())
    {
        return hit;
    }
    let found = async {
        let response = reqwest::Client::new()
            .get(format!("{API}/models/{model}"))
            .header("x-api-key", key)
            .header("anthropic-version", VERSION)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .ok()?;
        parse_max_tokens(&response.json::<Value>().await.ok()?)
    }
    .await
    .unwrap_or(FALLBACK_MAX_TOKENS);

    if let Ok(mut cache) = max_tokens_cache().lock() {
        cache.insert(model.to_string(), found);
    }
    found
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

    #[test]
    fn parse_max_tokens_reads_the_model_ceiling() {
        assert_eq!(
            parse_max_tokens(&json!({ "max_tokens": 128_000 })),
            Some(128_000)
        );
        assert_eq!(parse_max_tokens(&json!({})), None);
    }

    fn fixture_json(name: &str) -> Value {
        serde_json::from_slice(&fixture("anthropic", name)).unwrap()
    }
}
