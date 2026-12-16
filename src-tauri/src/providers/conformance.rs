//! The checks every provider must pass, and the helpers its tests use.
//!
//! Each provider has stream fixtures in `tests/fixtures/<provider>/`: a plain
//! answer, a reply cut off by a limit, a mid-stream error, a tool call and,
//! where the provider has it, reasoning. Its tests replay them through its
//! decoder with `replay` and check the events and the ending. Two more checks
//! are shared, below: a stream that stops before its end must read as
//! dropped, and the same request must produce the provider's golden request
//! body (`request.json`, `request-attachments.json`).
//!
//! The `live_*` tests stream from the real services through the `Provider`
//! trait. They are ignored by default; see `tests/fixtures/README.md`.

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{
    anthropic, google, models, ollama, openai, provider_for, ChatRequest, Content, Message, Role,
};
use crate::stream::{self, Ending, Framing, StopReason, StreamEvent, DROPPED};
use crate::Settings;

/// The bytes of `tests/fixtures/<provider>/<name>`.
pub fn fixture(provider: &str, name: &str) -> Vec<u8> {
    let path = format!(
        "{}/tests/fixtures/{provider}/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Read `bytes` through the shared reader with a fresh decoder from
/// `decoder`, and return the events and the ending. The bytes are fed in
/// several chunk sizes, down to one byte at a time, and every split must give
/// the same result: a network can cut a stream anywhere.
pub fn replay<D>(
    bytes: &[u8],
    framing: Framing,
    decoder: impl Fn() -> D,
) -> (Vec<StreamEvent>, Result<Ending, String>)
where
    D: FnMut(&Value) -> Vec<StreamEvent>,
{
    let read_in = |size: usize| {
        let chunks: Vec<Result<Vec<u8>, String>> =
            bytes.chunks(size.max(1)).map(|c| Ok(c.to_vec())).collect();
        let mut events = Vec::new();
        let mut sink = |event| events.push(event);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let ending = runtime.block_on(stream::read(
            futures_util::stream::iter(chunks),
            framing,
            decoder(),
            &mut sink,
            &CancellationToken::new(),
        ));
        (events, ending)
    };
    let whole = read_in(bytes.len());
    for size in [1, 7, 64] {
        assert_eq!(
            read_in(size),
            whole,
            "a split into {size}-byte chunks read differently"
        );
    }
    whole
}

/// The answer text in `events`.
pub fn text(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter_map(|e| {
            if let StreamEvent::TextDelta(t) = e {
                Some(t.as_str())
            } else {
                None
            }
        })
        .collect()
}

/// The reasoning text in `events`.
pub fn thinking(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter_map(|e| {
            if let StreamEvent::ThinkingDelta(t) = e {
                Some(t.as_str())
            } else {
                None
            }
        })
        .collect()
}

/// The tool calls in `events`, as (id, name, input).
pub fn tool_calls(events: &[StreamEvent]) -> Vec<(String, String, Value)> {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ToolCall { id, name, input } => {
                Some((id.clone(), name.clone(), input.clone()))
            }
            _ => None,
        })
        .collect()
}

/// The request behind every provider's `request.json`: a system prompt and a
/// short conversation, text only. Those bodies are exactly what OpenYoke sent
/// before requests had parts.
pub fn request() -> ChatRequest {
    ChatRequest {
        model: "test-model".into(),
        system: "Be brief.".into(),
        messages: vec![
            Message::user("Hi"),
            Message::assistant("Hello! How can I help?"),
            Message::user("What's 2 + 2?"),
        ],
    }
}

/// The request behind `request-attachments.json`: text, an image and a
/// document in one question, with no system prompt.
pub fn request_with_attachments() -> ChatRequest {
    ChatRequest {
        model: "test-model".into(),
        system: String::new(),
        messages: vec![Message {
            role: Role::User,
            content: vec![
                Content::Text("What's in these?".into()),
                Content::Image {
                    mime: "image/png".into(),
                    data: "aW1hZ2U=".into(),
                },
                Content::Document {
                    name: "notes.pdf".into(),
                    mime: "application/pdf".into(),
                    data: "cGRm".into(),
                },
            ],
        }],
    }
}

/// `fixture` up to the start of the first line that contains `marker`.
fn cut_before(fixture: &[u8], marker: &str) -> Vec<u8> {
    let text = String::from_utf8(fixture.to_vec()).unwrap();
    let at = text
        .find(marker)
        .unwrap_or_else(|| panic!("{marker} not in the fixture"));
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    fixture[..line_start].to_vec()
}

/// A provider's plain answer, cut before the line that ends it, must keep the
/// text so far and say the connection dropped, never pass as finished.
fn check_cut_short<D>(
    provider: &str,
    name: &str,
    framing: Framing,
    decoder: impl Fn() -> D,
    end_marker: &str,
) where
    D: FnMut(&Value) -> Vec<StreamEvent>,
{
    let full = fixture(provider, name);
    let (whole, _) = replay(&full, framing, &decoder);
    let (events, ending) = replay(&cut_before(&full, end_marker), framing, &decoder);
    assert_eq!(
        ending,
        Ok(Ending::Broken(DROPPED.to_string())),
        "{provider}"
    );
    let (so_far, all) = (text(&events), text(&whole));
    assert!(
        !so_far.is_empty() && all.starts_with(&so_far),
        "{provider}: kept {so_far:?} of {all:?}"
    );
}

#[test]
fn every_provider_reports_a_stream_cut_short_as_dropped() {
    check_cut_short(
        "ollama",
        "text.ndjson",
        Framing::Ndjson,
        ollama::decoder,
        "\"done\":true",
    );
    check_cut_short(
        "anthropic",
        "text.sse",
        Framing::Sse,
        anthropic::decoder,
        "event: message_delta",
    );
    check_cut_short(
        "openai",
        "text.sse",
        Framing::Sse,
        openai::decoder,
        "\"finish_reason\":\"stop\"",
    );
    check_cut_short(
        "google",
        "text.sse",
        Framing::Sse,
        google::decoder,
        "\"finishReason\"",
    );
}

// --- Live checks against the real services ----------------------------------

/// Stream a short reply from a real service through the `Provider` trait and
/// check it arrives whole. First list the models, as the model picker does,
/// and check the provider can say how much the model can take in: every
/// model these checks use has a known context window.
async fn live(model_ref: &str, settings: Settings) {
    let (provider, model) = provider_for(model_ref, &settings).unwrap();
    assert!(
        !models(provider.as_ref()).await.models.is_empty(),
        "no models listed"
    );
    let capabilities = provider.capabilities(&model).await;
    assert!(
        capabilities.context_window.is_some(),
        "{model_ref}: {capabilities:?}"
    );

    let request = ChatRequest {
        model,
        system: "Be brief.".into(),
        messages: vec![Message::user("Say hello in five words.")],
    };
    let mut events = Vec::new();
    let mut sink = |event| events.push(event);
    let ending = provider
        .stream(&request, &mut sink, &CancellationToken::new())
        .await;
    assert_eq!(
        ending,
        Ok(Ending::Done(StopReason::EndTurn)),
        "events: {events:?}"
    );
    assert!(!text(&events).trim().is_empty(), "no text in {events:?}");
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}

fn local_ollama() -> Settings {
    Settings {
        base_url: env_or("OPENYOKE_OLLAMA_URL", "http://127.0.0.1:11434"),
        ..Settings::default()
    }
}

#[tokio::test]
#[ignore = "needs a running Ollama with llama3.2:1b"]
async fn live_ollama() {
    live("ollama:llama3.2:1b", local_ollama()).await;
}

/// What Ollama 0.31 says about llama3.2:1b, through the model listing.
#[tokio::test]
#[ignore = "needs a running Ollama with llama3.2:1b"]
async fn live_ollama_capabilities() {
    let (provider, _) = provider_for("ollama:llama3.2:1b", &local_ollama()).unwrap();
    let listed = models(provider.as_ref()).await;
    assert!(listed.reachable);
    let model = listed
        .models
        .iter()
        .find(|m| m.id == "llama3.2:1b")
        .expect("llama3.2:1b is installed");
    assert!(model.local);
    assert!(model.capabilities.tools && !model.capabilities.vision);
    assert_eq!(model.capabilities.context_window, Some(131_072));
}

/// Cancelling drops the connection, which is what makes Ollama stop.
#[tokio::test]
#[ignore = "needs a running Ollama with llama3.2:1b"]
async fn live_ollama_cancel() {
    let (provider, model) = provider_for("ollama:llama3.2:1b", &local_ollama()).unwrap();
    let request = ChatRequest {
        model,
        messages: vec![Message::user("Count from 1 to 500.")],
        ..ChatRequest::default()
    };
    let cancel = CancellationToken::new();
    let mut deltas = 0;
    let mut sink = |event| {
        if matches!(event, StreamEvent::TextDelta(_)) {
            deltas += 1;
            cancel.cancel();
        }
    };
    let ending = provider.stream(&request, &mut sink, &cancel).await;
    assert_eq!(ending, Ok(Ending::Cancelled));
    assert_eq!(deltas, 1);
}

#[tokio::test]
#[ignore = "needs OPENYOKE_ANTHROPIC_KEY"]
async fn live_anthropic() {
    let settings = Settings {
        anthropic_key: env("OPENYOKE_ANTHROPIC_KEY"),
        ..Settings::default()
    };
    live(
        &format!(
            "anthropic:{}",
            env_or("OPENYOKE_ANTHROPIC_MODEL", "claude-haiku-4-5")
        ),
        settings,
    )
    .await;
}

#[tokio::test]
#[ignore = "needs OPENYOKE_OPENAI_KEY"]
async fn live_openai() {
    let settings = Settings {
        openai_key: env("OPENYOKE_OPENAI_KEY"),
        openai_base_url: env_or("OPENYOKE_OPENAI_BASE_URL", ""),
        ..Settings::default()
    };
    live(
        &format!("openai:{}", env_or("OPENYOKE_OPENAI_MODEL", "gpt-4o-mini")),
        settings,
    )
    .await;
}

#[tokio::test]
#[ignore = "needs OPENYOKE_GOOGLE_KEY"]
async fn live_google() {
    let settings = Settings {
        google_key: env("OPENYOKE_GOOGLE_KEY"),
        ..Settings::default()
    };
    live(
        &format!(
            "google:{}",
            env_or("OPENYOKE_GOOGLE_MODEL", "gemini-2.0-flash")
        ),
        settings,
    )
    .await;
}
