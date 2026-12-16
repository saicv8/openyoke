//! Google Gemini provider (Generative Language API).
//!
//! Gemini differs more than the others: turns live under `contents` with roles
//! `user`/`model` (not `assistant`), and their content is a list of `parts`.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::{Cache, Capabilities, ChatRequest, Content, Message, Provider, Role, Sink};
use crate::model::Usage;
use crate::stream::{self, Ending, Framing, StopReason, StreamEvent};

const API: &str = "https://generativelanguage.googleapis.com/v1beta";

pub struct Gemini {
    key: String,
}

impl Gemini {
    /// `None` when there's no key.
    pub fn new(key: &str) -> Option<Self> {
        super::key(key).map(|key| Gemini { key })
    }
}

impl Provider for Gemini {
    fn id(&self) -> &'static str {
        "google"
    }

    fn label(&self) -> &'static str {
        "Google Gemini"
    }

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<String>, String>> {
        Box::pin(list_models(&self.key))
    }

    fn fallback_models(&self) -> Vec<String> {
        vec!["gemini-2.0-flash".into(), "gemini-1.5-pro".into()]
    }

    /// From the model list when it has been read, otherwise from the id.
    fn capabilities<'a>(&'a self, model: &'a str) -> BoxFuture<'a, Capabilities> {
        let found = MODELS.get(model).unwrap_or_else(|| known(model));
        Box::pin(async move { found })
    }

    fn stream<'a>(
        &'a self,
        request: &'a ChatRequest,
        sink: &'a mut Sink<'_>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Ending, String>> {
        Box::pin(async move {
            let url = format!(
                "{API}/models/{}:streamGenerateContent?alt=sse&key={}",
                request.model, self.key
            );
            let http = stream::streaming_client()?
                .post(&url)
                .json(&request_body(request));
            let Some(response) = stream::send(http, cancel).await? else {
                return Ok(Ending::Cancelled);
            };
            if !response.status().is_success() {
                let status = response.status();
                let text = response.text().await.unwrap_or_default();
                return Err(format!("Gemini error ({status}): {text}"));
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

/// Every model that can generate text. Each entry says some of what that
/// model can do, so listing them fills the capabilities cache.
async fn list_models(key: &str) -> Result<Vec<String>, String> {
    let response = reqwest::Client::new()
        .get(format!("{API}/models?key={key}&pageSize=1000"))
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("Gemini models list returned {}", response.status()));
    }
    let data: Value = response.json().await.map_err(|e| e.to_string())?;
    let mut ids = Vec::new();
    for model in data["models"].as_array().into_iter().flatten() {
        if !supports_generate(model) {
            continue;
        }
        if let Some(name) = model["name"].as_str() {
            let id = name.trim_start_matches("models/").to_string();
            MODELS.put(id.clone(), parse_model(model));
            ids.push(id);
        }
    }
    Ok(ids)
}

/// What each model can do, from the model list, keyed by model id.
static MODELS: Cache = Cache::new();

/// What a model can do, from its entry in the model list. The entry gives its
/// token limits and whether it thinks, but not what it reads or whether it
/// calls tools, so those come from the model id.
pub fn parse_model(model: &Value) -> Capabilities {
    let id = model["name"].as_str().unwrap_or_default();
    let known = known(id.trim_start_matches("models/"));
    let tokens = |name: &str| model[name].as_u64().filter(|&n| n > 0);
    Capabilities {
        thinking: model["thinking"].as_bool().unwrap_or(known.thinking),
        context_window: tokens("inputTokenLimit"),
        max_output: tokens("outputTokenLimit"),
        ..known
    }
}

/// What's known about a Gemini model from its id alone. Gemini models read
/// images and PDFs and call functions, and those since 2.5 think. Models
/// that make images or speech, the live ones, and Gemma don't fit that, so
/// they read as unknown.
fn known(id: &str) -> Capabilities {
    let other = ["image", "tts", "audio", "live", "embedding"];
    let gemini = id.starts_with("gemini-")
        && !id.starts_with("gemini-1.0")
        && !other.iter().any(|kind| id.contains(kind));
    Capabilities {
        vision: gemini,
        pdf: gemini,
        tools: gemini,
        thinking: gemini && (id.starts_with("gemini-2.5") || id.starts_with("gemini-3")),
        context_window: None,
        max_output: None,
    }
}

fn supports_generate(model: &Value) -> bool {
    model
        .get("supportedGenerationMethods")
        .and_then(|s| s.as_array())
        .map(|methods| {
            methods
                .iter()
                .any(|x| x.as_str() == Some("generateContent"))
        })
        .unwrap_or(false)
}

/// The `streamGenerateContent` body: the conversation as `contents`, and the
/// system prompt, if any, as `systemInstruction`.
fn request_body(request: &ChatRequest) -> Value {
    let mut body = json!({ "contents": request.messages.iter().map(content).collect::<Vec<_>>() });
    if !request.system.trim().is_empty() {
        body["systemInstruction"] = json!({ "parts": [{ "text": request.system }] });
    }
    body
}

/// One turn: `assistant` is `model` here.
fn content(message: &Message) -> Value {
    let role = match message.role {
        Role::User => "user",
        Role::Assistant => "model",
    };
    json!({ "role": role, "parts": message.content.iter().map(part).collect::<Vec<_>>() })
}

fn part(content: &Content) -> Value {
    match content {
        Content::Text(text) => json!({ "text": text }),
        Content::Image { mime, data } | Content::Document { mime, data, .. } => {
            json!({ "inlineData": { "mimeType": mime, "data": data } })
        }
    }
}

/// Decode `GenerateContentResponse` chunks.
pub(super) fn decoder() -> impl FnMut(&Value) -> Vec<StreamEvent> {
    // Gemini says STOP whether or not the reply was tool calls, so count them.
    let mut calls = 0usize;
    move |value: &Value| {
        if let Some(message) = value.pointer("/error/message").and_then(Value::as_str) {
            return vec![StreamEvent::Failed(format!("Gemini: {message}"))];
        }
        let mut events = Vec::new();
        let candidate = &value["candidates"][0];
        for part in candidate
            .pointer("/content/parts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(text) = part["text"].as_str() {
                let text = text.to_string();
                events.push(if part["thought"] == true {
                    StreamEvent::ThinkingDelta(text)
                } else {
                    StreamEvent::TextDelta(text)
                });
            }
            if let Some(call) = part.get("functionCall") {
                calls += 1;
                events.push(StreamEvent::ToolCall {
                    id: call["id"]
                        .as_str()
                        .map_or_else(|| format!("call_{calls}"), String::from),
                    name: call["name"].as_str().unwrap_or_default().to_string(),
                    input: call.get("args").cloned().unwrap_or_else(|| json!({})),
                });
            }
        }
        if let Some(usage) = value.get("usageMetadata") {
            let count = |key: &str| usage.get(key).and_then(Value::as_u64);
            events.push(StreamEvent::Usage(Usage {
                input_tokens: count("promptTokenCount"),
                output_tokens: count("candidatesTokenCount"),
            }));
        }
        // Gemini rides the finish reason on the same chunk as the final text,
        // so both have to come out of one payload.
        let stop = match candidate["finishReason"].as_str() {
            None => None,
            Some("STOP") if calls > 0 => Some(StopReason::ToolUse),
            Some("STOP") => Some(StopReason::EndTurn),
            Some("MAX_TOKENS") => Some(StopReason::MaxTokens),
            // SAFETY, RECITATION and the rest: the answer is incomplete.
            Some(other) => Some(StopReason::Other(format!(
                "Gemini stopped the reply ({other})"
            ))),
        };
        events.extend(stop.map(StreamEvent::Done));
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::conformance::{self, fixture};

    fn replay(name: &str) -> (Vec<StreamEvent>, Result<Ending, String>) {
        conformance::replay(&fixture("google", name), Framing::Sse, decoder)
    }

    #[test]
    fn streams_text_and_usage() {
        let (events, ending) = replay("text.sse");
        assert_eq!(
            events,
            vec![
                StreamEvent::TextDelta("Hello".into()),
                StreamEvent::Usage(Usage {
                    input_tokens: Some(5),
                    output_tokens: Some(1)
                }),
                StreamEvent::TextDelta(", world.".into()),
                StreamEvent::Usage(Usage {
                    input_tokens: Some(5),
                    output_tokens: Some(4)
                }),
            ]
        );
        assert_eq!(ending, Ok(Ending::Done(StopReason::EndTurn)));
    }

    #[test]
    fn max_tokens_is_a_cutoff() {
        let (events, ending) = replay("max-tokens.sse");
        assert_eq!(conformance::text(&events), "Once upon");
        assert_eq!(ending, Ok(Ending::Done(StopReason::MaxTokens)));
    }

    /// SAFETY, RECITATION, and friends all mean the answer is incomplete.
    #[test]
    fn other_finish_reasons_are_cutoffs_too() {
        let (_, ending) = replay("safety.sse");
        assert_eq!(
            ending,
            Ok(Ending::Done(StopReason::Other(
                "Gemini stopped the reply (SAFETY)".into()
            )))
        );
    }

    #[test]
    fn a_mid_stream_error_keeps_the_text_so_far() {
        let (events, ending) = replay("error.sse");
        assert_eq!(conformance::text(&events), "Partial");
        assert_eq!(
            ending,
            Ok(Ending::Broken("Gemini: Internal error encountered.".into()))
        );
    }

    #[test]
    fn a_function_call_ends_as_tool_use() {
        let (events, ending) = replay("function-call.sse");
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
    fn thoughts_are_kept_apart_from_the_answer() {
        let (events, ending) = replay("thinking.sse");
        assert_eq!(conformance::thinking(&events), "The user wants a greeting.");
        assert_eq!(conformance::text(&events), "Hello!");
        assert_eq!(ending, Ok(Ending::Done(StopReason::EndTurn)));
    }

    /// The last chunk carries text AND the terminal signal; losing either one
    /// costs a word of the answer or the ability to tell a clean end from a
    /// dropped connection.
    #[test]
    fn final_chunk_yields_text_and_done() {
        let v = json!({
            "candidates": [{ "content": { "parts": [{ "text": "bye" }] }, "finishReason": "STOP" }]
        });
        assert_eq!(
            decoder()(&v),
            vec![
                StreamEvent::TextDelta("bye".into()),
                StreamEvent::Done(StopReason::EndTurn)
            ]
        );
    }

    #[test]
    fn maps_roles_to_gemini() {
        let body = request_body(&conformance::request());
        assert_eq!(body["contents"][0]["role"], "user");
        assert_eq!(body["contents"][1]["role"], "model"); // assistant -> model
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

    /// The shape of an entry in Gemini's model list, trimmed.
    #[test]
    fn a_model_entry_gives_its_limits_and_thinking() {
        let entry = json!({
            "name": "models/gemini-2.5-flash",
            "inputTokenLimit": 1_048_576,
            "outputTokenLimit": 65_536,
            "supportedGenerationMethods": ["generateContent", "countTokens"],
            "thinking": true,
        });
        assert_eq!(
            parse_model(&entry),
            Capabilities {
                vision: true,
                pdf: true,
                tools: true,
                thinking: true,
                context_window: Some(1_048_576),
                max_output: Some(65_536),
            }
        );
        // The entry's word on thinking beats the id's.
        let entry = json!({ "name": "models/gemini-2.5-flash-lite", "thinking": false });
        assert!(!parse_model(&entry).thinking);
    }

    #[test]
    fn gemini_models_are_known_by_id() {
        let flash = known("gemini-2.0-flash");
        assert!(flash.vision && flash.pdf && flash.tools && !flash.thinking);
        assert!(known("gemini-3-pro-preview").thinking);
        for id in [
            "gemini-2.5-flash-image",
            "gemini-2.5-flash-preview-tts",
            "gemini-live-2.5-flash",
            "gemma-3-27b-it",
        ] {
            assert_eq!(known(id), Capabilities::default(), "{id}");
        }
    }

    fn fixture_json(name: &str) -> Value {
        serde_json::from_slice(&fixture("google", name)).unwrap()
    }
}
