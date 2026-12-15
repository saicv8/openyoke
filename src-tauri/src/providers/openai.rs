//! OpenAI-compatible provider.
//!
//! Covers OpenAI itself and any API that speaks the same `/chat/completions`
//! dialect (OpenRouter, Groq, Together, DeepSeek, LM Studio, …) via a
//! configurable base URL.

use std::collections::BTreeMap;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::{Capabilities, ChatRequest, Content, Message, Provider, Sink};
use crate::model::Usage;
use crate::stream::{self, Ending, Framing, StopReason, StreamEvent};

pub struct OpenAi {
    base_url: String,
    key: String,
}

impl OpenAi {
    /// `None` when there's no key. A blank base URL means OpenAI itself.
    pub fn new(base_url: &str, key: &str) -> Option<Self> {
        super::key(key).map(|key| OpenAi {
            base_url: base(base_url),
            key,
        })
    }
}

fn base(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        "https://api.openai.com/v1".to_string()
    } else {
        trimmed.to_string()
    }
}

impl Provider for OpenAi {
    fn id(&self) -> &'static str {
        "openai"
    }

    fn label(&self) -> &'static str {
        "OpenAI-compatible"
    }

    /// A compatible server such as LM Studio can run on this computer.
    fn local(&self) -> bool {
        super::is_loopback(&self.base_url)
    }

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<String>, String>> {
        Box::pin(list_models(&self.base_url, &self.key))
    }

    /// For a compatible server that doesn't implement `/models`.
    fn fallback_models(&self) -> Vec<String> {
        vec!["gpt-4o".into(), "gpt-4o-mini".into()]
    }

    fn capabilities<'a>(&'a self, model: &'a str) -> BoxFuture<'a, Capabilities> {
        let known = known(model);
        Box::pin(async move { known })
    }

    fn stream<'a>(
        &'a self,
        request: &'a ChatRequest,
        sink: &'a mut Sink<'_>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Ending, String>> {
        Box::pin(async move {
            let http = stream::streaming_client()?
                .post(format!("{}/chat/completions", self.base_url))
                .bearer_auth(&self.key)
                .json(&request_body(request));
            let Some(response) = stream::send(http, cancel).await? else {
                return Ok(Ending::Cancelled);
            };
            if !response.status().is_success() {
                let status = response.status();
                let text = response.text().await.unwrap_or_default();
                return Err(format!("OpenAI error ({status}): {text}"));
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

/// Drop obvious non-chat endpoints from OpenAI's large model list.
fn is_chat_model(id: &str) -> bool {
    const DENY: [&str; 9] = [
        "embed",
        "whisper",
        "tts",
        "dall-e",
        "moderation",
        "audio",
        "image",
        "transcribe",
        "realtime",
    ];
    let lower = id.to_lowercase();
    !DENY.iter().any(|d| lower.contains(d))
}

/// What's known about one of OpenAI's own models from its id. OpenAI's model
/// list gives nothing but ids, so this is all there is. A routed id such as
/// `openai/gpt-4o` is matched on the part after the slash. Any other model,
/// including those on other compatible servers, reads as unknown.
fn known(id: &str) -> Capabilities {
    let id = id.rsplit('/').next().unwrap_or(id).to_lowercase();
    let is = |prefix: &str| id.starts_with(prefix);
    // (reads images and PDFs, calls tools, reasons, context window)
    let (vision, tools, thinking, context) = if is("gpt-5") && id.contains("chat") {
        (true, false, false, Some(128_000))
    } else if is("gpt-5") {
        (true, true, true, Some(400_000))
    } else if is("gpt-4.1") {
        (true, true, false, Some(1_047_576))
    } else if is("gpt-4o") {
        (true, true, false, Some(128_000))
    } else if is("o1-mini") || is("o1-preview") {
        (false, false, true, Some(128_000))
    } else if is("o3-mini") {
        (false, true, true, Some(200_000))
    } else if is("o1") || is("o3") || is("o4-mini") {
        (true, true, true, Some(200_000))
    } else if is("gpt-4") || is("gpt-3.5") {
        (false, true, false, None)
    } else {
        return Capabilities::default();
    };
    Capabilities {
        vision,
        pdf: vision,
        tools,
        thinking,
        context_window: context,
        max_output: None,
    }
}

async fn list_models(base_url: &str, key: &str) -> Result<Vec<String>, String> {
    let response = reqwest::Client::new()
        .get(format!("{base_url}/models"))
        .bearer_auth(key)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("OpenAI models list returned {}", response.status()));
    }
    let data: Value = response.json().await.map_err(|e| e.to_string())?;
    let mut ids: Vec<String> = data
        .get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(|i| i.as_str()).map(String::from))
                .filter(|id| is_chat_model(id))
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    Ok(ids)
}

/// The `/chat/completions` body. No `max_tokens`: the default is the model's
/// own ceiling, which is what we want. Pinning a number here would cap long
/// answers for no benefit.
fn request_body(request: &ChatRequest) -> Value {
    let messages = request.messages.iter().map(message).collect();
    json!({
        "model": request.model,
        "messages": super::with_system(&request.system, messages),
        "stream": true,
    })
}

/// One message. Text alone goes as a plain string; anything else as parts.
fn message(message: &Message) -> Value {
    let content = match message.plain_text() {
        Some(text) => json!(text),
        None => message.content.iter().map(part).collect(),
    };
    json!({ "role": message.role.as_str(), "content": content })
}

fn part(content: &Content) -> Value {
    match content {
        Content::Text(text) => json!({ "type": "text", "text": text }),
        Content::Image { mime, data } => {
            json!({ "type": "image_url", "image_url": { "url": Content::data_url(mime, data) } })
        }
        Content::Document { name, mime, data } => {
            json!({ "type": "file", "file": { "filename": name, "file_data": Content::data_url(mime, data) } })
        }
    }
}

/// A tool call whose arguments are still arriving.
#[derive(Default)]
struct PendingTool {
    id: String,
    name: String,
    arguments: String,
}

/// Decode `chat.completion.chunk`s.
pub(super) fn decoder() -> impl FnMut(&Value) -> Vec<StreamEvent> {
    // Tool calls by their index in the reply: the id and name come first, the
    // arguments in pieces after, and the call is whole when the reply ends.
    let mut tools: BTreeMap<u64, PendingTool> = BTreeMap::new();
    move |value: &Value| {
        if let Some(message) = value.pointer("/error/message").and_then(Value::as_str) {
            return vec![StreamEvent::Failed(format!("OpenAI: {message}"))];
        }
        let mut events = Vec::new();
        let Some(choice) = value.get("choices").and_then(|c| c.get(0)) else {
            // A usage report can come in a chunk of its own.
            events.extend(usage(value.get("usage")));
            return events;
        };
        let delta = &choice["delta"];
        if let Some(text) = delta["content"].as_str() {
            events.push(StreamEvent::TextDelta(text.to_string()));
        }
        // Reasoning, from the compatible servers that stream it: DeepSeek
        // calls it `reasoning_content`, OpenRouter and others `reasoning`.
        for key in ["reasoning_content", "reasoning"] {
            if let Some(text) = delta[key].as_str() {
                events.push(StreamEvent::ThinkingDelta(text.to_string()));
            }
        }
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            let tool = tools
                .entry(call["index"].as_u64().unwrap_or(0))
                .or_default();
            if let Some(id) = call["id"].as_str() {
                tool.id = id.to_string();
            }
            if let Some(name) = call.pointer("/function/name").and_then(Value::as_str) {
                tool.name = name.to_string();
            }
            if let Some(arguments) = call.pointer("/function/arguments").and_then(Value::as_str) {
                tool.arguments.push_str(arguments);
            }
        }
        events.extend(usage(value.get("usage")));

        // Read alongside the text rather than instead of it: some providers
        // put the reason on the same chunk as the last delta. Treating a
        // natural stop as the end also covers the compatible servers that
        // never send `[DONE]`; otherwise every reply from those would be
        // reported as cut off.
        let stop = match choice["finish_reason"].as_str() {
            Some("stop") | Some("tool_calls") | Some("function_call") => {
                let calls = std::mem::take(&mut tools);
                // Some servers say "stop" even when the reply is tool calls.
                let reason = if calls.is_empty() && choice["finish_reason"] == "stop" {
                    StopReason::EndTurn
                } else {
                    StopReason::ToolUse
                };
                events.extend(calls.into_values().map(tool_call));
                Some(reason)
            }
            Some("length") => Some(StopReason::MaxTokens),
            Some("content_filter") => Some(StopReason::ContentFilter),
            _ => None,
        };
        events.extend(stop.map(StreamEvent::Done));
        events
    }
}

fn usage(usage: Option<&Value>) -> Option<StreamEvent> {
    let usage = usage.filter(|u| u.is_object())?;
    let count = |key: &str| usage.get(key).and_then(Value::as_u64);
    Some(StreamEvent::Usage(Usage {
        input_tokens: count("prompt_tokens"),
        output_tokens: count("completion_tokens"),
    }))
}

fn tool_call(tool: PendingTool) -> StreamEvent {
    let raw = if tool.arguments.trim().is_empty() {
        "{}"
    } else {
        &tool.arguments
    };
    match serde_json::from_str(raw) {
        Ok(input) => StreamEvent::ToolCall {
            id: tool.id,
            name: tool.name,
            input,
        },
        Err(_) => StreamEvent::Failed(format!(
            "OpenAI: the arguments for {} weren't valid JSON",
            tool.name
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::conformance::{self, fixture};

    fn replay(name: &str) -> (Vec<StreamEvent>, Result<Ending, String>) {
        conformance::replay(&fixture("openai", name), Framing::Sse, decoder)
    }

    #[test]
    fn streams_text() {
        let (events, ending) = replay("text.sse");
        assert_eq!(
            events,
            vec![
                StreamEvent::TextDelta("Hello".into()),
                StreamEvent::TextDelta(", world.".into())
            ]
        );
        assert_eq!(ending, Ok(Ending::Done(StopReason::EndTurn)));
    }

    #[test]
    fn length_is_a_cutoff() {
        let (events, ending) = replay("length.sse");
        assert_eq!(conformance::text(&events), "Once upon");
        assert_eq!(ending, Ok(Ending::Done(StopReason::MaxTokens)));
    }

    #[test]
    fn a_mid_stream_error_keeps_the_text_so_far() {
        let (events, ending) = replay("error.sse");
        assert_eq!(conformance::text(&events), "Partial");
        assert_eq!(
            ending,
            Ok(Ending::Broken(
                "OpenAI: The server had an error while processing your request.".into()
            ))
        );
    }

    /// `tool_calls` used to read as a finished answer; it's a reply waiting
    /// for a tool's result.
    #[test]
    fn tool_calls_are_assembled_and_end_as_tool_use() {
        let (events, ending) = replay("tool-calls.sse");
        assert_eq!(
            conformance::tool_calls(&events),
            vec![(
                "call_1".to_string(),
                "get_weather".to_string(),
                json!({ "city": "Paris" })
            )]
        );
        assert_eq!(ending, Ok(Ending::Done(StopReason::ToolUse)));
    }

    #[test]
    fn reasoning_is_kept_apart_from_the_answer() {
        let (events, ending) = replay("reasoning.sse");
        assert_eq!(conformance::thinking(&events), "The user greets me.");
        assert_eq!(conformance::text(&events), "Hi there!");
        assert_eq!(ending, Ok(Ending::Done(StopReason::EndTurn)));
    }

    /// A provider that packs the reason onto the final content chunk must not
    /// cost us either the text or the warning.
    #[test]
    fn keeps_text_and_cutoff_from_one_chunk() {
        let v =
            json!({ "choices": [{ "delta": { "content": "end" }, "finish_reason": "length" }] });
        assert_eq!(
            decoder()(&v),
            vec![
                StreamEvent::TextDelta("end".into()),
                StreamEvent::Done(StopReason::MaxTokens)
            ]
        );
    }

    #[test]
    fn a_content_filter_is_a_cutoff() {
        let v = json!({ "choices": [{ "delta": {}, "finish_reason": "content_filter" }] });
        assert_eq!(
            decoder()(&v),
            vec![StreamEvent::Done(StopReason::ContentFilter)]
        );
    }

    #[test]
    fn usage_is_read_from_any_chunk() {
        let v = json!({ "choices": [], "usage": { "prompt_tokens": 9, "completion_tokens": 3 } });
        assert_eq!(
            decoder()(&v),
            vec![StreamEvent::Usage(Usage {
                input_tokens: Some(9),
                output_tokens: Some(3)
            })]
        );
        assert!(decoder()(&json!({ "choices": [{ "delta": {} }], "usage": null })).is_empty());
    }

    #[test]
    fn filters_non_chat_models() {
        assert!(is_chat_model("gpt-4o"));
        assert!(!is_chat_model("text-embedding-3-large"));
        assert!(!is_chat_model("whisper-1"));
    }

    #[test]
    fn openai_models_are_known_by_id() {
        let gpt5 = known("gpt-5-mini");
        assert!(gpt5.vision && gpt5.pdf && gpt5.tools && gpt5.thinking);
        assert_eq!(gpt5.context_window, Some(400_000));

        let chat = known("gpt-5.1-chat-latest");
        assert!(chat.vision && !chat.thinking);

        let gpt4o = known("gpt-4o-2024-08-06");
        assert!(gpt4o.vision && gpt4o.tools && !gpt4o.thinking);
        assert_eq!(gpt4o.context_window, Some(128_000));

        let o3_mini = known("o3-mini");
        assert!(!o3_mini.vision && o3_mini.tools && o3_mini.thinking);
        assert!(known("o3").vision, "o3 is not o3-mini");
        assert!(!known("o1-mini").tools);

        assert_eq!(known("openai/gpt-4.1").context_window, Some(1_047_576));
    }

    /// A model OpenAI doesn't make, on a compatible server, can't be told.
    #[test]
    fn other_models_are_unknown() {
        for id in [
            "llama-3.1-8b-instant",
            "deepseek-chat",
            "gpt-oss-120b",
            "meta-llama/llama-3.3-70b",
        ] {
            assert_eq!(known(id), Capabilities::default(), "{id}");
        }
    }

    #[test]
    fn a_blank_base_url_means_openai() {
        assert_eq!(base(" "), "https://api.openai.com/v1");
        assert_eq!(
            base("http://localhost:1234/v1/"),
            "http://localhost:1234/v1"
        );
    }

    #[test]
    fn golden_request_body() {
        assert_eq!(
            request_body(&conformance::request()),
            fixture_json("request.json")
        );
        assert_eq!(
            request_body(&conformance::request_with_attachments()),
            fixture_json("request-attachments.json")
        );
    }

    fn fixture_json(name: &str) -> Value {
        serde_json::from_slice(&fixture("openai", name)).unwrap()
    }
}
