//! The model providers, behind one trait.
//!
//! A provider is one file here. It lists its models, says what they can do,
//! and streams a reply as `StreamEvent`s. Reading the stream and stopping it
//! are shared (`crate::stream`), and so is everything after: turning events
//! into an answer and a node is the same whichever provider produced them.
//!
//! CONTRIBUTING.md, "How to add a provider", walks through adding one.

pub mod anthropic;
pub mod google;
pub mod ollama;
pub mod openai;

#[cfg(test)]
mod conformance;
#[cfg(test)]
pub mod mock;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, OnceLock};

use futures_util::future::{join_all, BoxFuture};
use serde::Serialize;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::stream::{Ending, StreamEvent};
use crate::Settings;

/// Where a provider sends each event as it arrives.
pub type Sink<'a> = dyn FnMut(StreamEvent) + Send + 'a;

pub trait Provider: Send + Sync {
    /// The prefix that names this provider in a model reference: `ollama` in
    /// `ollama:llama3.2:1b`.
    fn id(&self) -> &'static str;

    /// The heading for this provider's models in the model picker.
    fn label(&self) -> &'static str;

    /// Whether its models run on this computer, so a prompt sent to them
    /// stays here.
    fn local(&self) -> bool {
        false
    }

    /// The models this provider offers.
    fn list_models(&self) -> BoxFuture<'_, Result<Vec<String>, String>>;

    /// Models to offer when `list_models` fails, so a provider that is set up
    /// still has something to pick.
    fn fallback_models(&self) -> Vec<String> {
        Vec::new()
    }

    /// What `model` can do: what the provider says where it says, otherwise
    /// what is known about the model id. Anything neither can tell reads as
    /// unknown, which is also the default for a provider that doesn't
    /// override this.
    fn capabilities<'a>(&'a self, model: &'a str) -> BoxFuture<'a, Capabilities> {
        let _ = model;
        Box::pin(async { Capabilities::default() })
    }

    /// Stream a reply to `request`, passing each event to `sink` as it
    /// arrives, and return how the stream ended. A failure before any of the
    /// reply arrives is an `Err`. Cancelling `cancel` stops the stream at the
    /// next line and drops the connection, which tells the provider to stop
    /// generating.
    fn stream<'a>(
        &'a self,
        request: &'a ChatRequest,
        sink: &'a mut Sink<'_>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Ending, String>>;
}

/// What a model can do. `false` and `None` also mean "can't tell".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    /// Reads images.
    pub vision: bool,
    /// Reads PDFs as they are, not just their extracted text.
    pub pdf: bool,
    /// Can call tools.
    pub tools: bool,
    /// Can think before it answers.
    pub thinking: bool,
    /// The most tokens it can take in, prompt and reply together where the
    /// provider counts them that way.
    pub context_window: Option<u64>,
    /// The most tokens it can write in one reply.
    pub max_output: Option<u64>,
}

/// One model, as the model picker lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    /// The model's id within its provider.
    pub id: String,
    /// The provider's id, which prefixes the model's in a model reference.
    pub provider: &'static str,
    /// Whether it runs on this computer.
    pub local: bool,
    pub capabilities: Capabilities,
}

/// A provider's models, and whether it answered when asked for them.
pub struct ModelList {
    pub models: Vec<ModelInfo>,
    /// False when the listing failed and the fallbacks stand in. For Ollama
    /// that means the server isn't running, or isn't at the URL set.
    pub reachable: bool,
}

/// A provider's models and what each can do. When the provider can't list
/// them, its fallback models stand in, so a provider that is set up still has
/// something to pick.
pub async fn models(provider: &dyn Provider) -> ModelList {
    let (ids, reachable) = match provider.list_models().await {
        Ok(ids) => (ids, true),
        Err(_) => (provider.fallback_models(), false),
    };
    let capabilities = join_all(ids.iter().map(|id| provider.capabilities(id))).await;
    let models = ids
        .into_iter()
        .zip(capabilities)
        .map(|(id, capabilities)| ModelInfo {
            id,
            provider: provider.id(),
            local: provider.local(),
            capabilities,
        })
        .collect();
    ModelList { models, reachable }
}

/// Capabilities looked up once per model and kept for the rest of the run.
/// Only what a provider actually said goes in, so a failed lookup is tried
/// again next time.
pub struct Cache(OnceLock<Mutex<HashMap<String, Capabilities>>>);

impl Cache {
    pub const fn new() -> Self {
        Cache(OnceLock::new())
    }

    fn map(&self) -> &Mutex<HashMap<String, Capabilities>> {
        self.0.get_or_init(Default::default)
    }

    pub fn get(&self, key: &str) -> Option<Capabilities> {
        self.map().lock().ok()?.get(key).cloned()
    }

    pub fn put(&self, key: String, capabilities: Capabilities) {
        if let Ok(mut map) = self.map().lock() {
            map.insert(key, capabilities);
        }
    }

    pub fn clear(&self) {
        if let Ok(mut map) = self.map().lock() {
            map.clear();
        }
    }
}

/// A reply to ask for: which model, the system prompt, and the conversation so
/// far, ending on the new question.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatRequest {
    /// The model's id within its provider, without the `provider:` prefix.
    pub model: String,
    /// Blank means no system prompt.
    pub system: String,
    pub messages: Vec<Message>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

impl Role {
    /// The name most APIs use for it.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub role: Role,
    pub content: Vec<Content>,
}

impl Message {
    pub fn user(text: impl Into<String>) -> Self {
        Message {
            role: Role::User,
            content: vec![Content::Text(text.into())],
        }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Message {
            role: Role::Assistant,
            content: vec![Content::Text(text.into())],
        }
    }

    /// The message's text, when it is nothing but one piece of text. Most
    /// APIs take that as a plain string, which keeps the request in the shape
    /// they have always been sent.
    pub fn plain_text(&self) -> Option<&str> {
        match self.content.as_slice() {
            [Content::Text(text)] => Some(text),
            _ => None,
        }
    }
}

/// One piece of a message.
#[allow(dead_code)] // images and documents come with attachments
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text(String),
    /// An image, base64-encoded.
    Image {
        mime: String,
        data: String,
    },
    /// A document such as a PDF, base64-encoded.
    Document {
        name: String,
        mime: String,
        data: String,
    },
}

impl Content {
    /// A `data:` URL for the base64 bytes of an image or document.
    pub fn data_url(mime: &str, data: &str) -> String {
        format!("data:{mime};base64,{data}")
    }
}

/// The provider a model reference names, and the model's id within it. A bare
/// id with no known prefix is an Ollama model, as every model was before
/// prefixes existed. A cloud provider without a key is an error that says
/// where to add one.
pub fn provider_for(
    model_ref: &str,
    settings: &Settings,
) -> Result<(Box<dyn Provider>, String), String> {
    let (prefix, id) = match model_ref.split_once(':') {
        Some((prefix, id)) if ["ollama", "anthropic", "openai", "google"].contains(&prefix) => {
            (prefix, id)
        }
        _ => ("ollama", model_ref),
    };
    let missing = |name: &str| format!("No {name} API key set — add it under Cloud API keys.");
    let provider: Box<dyn Provider> = match prefix {
        "anthropic" => Box::new(
            anthropic::Anthropic::new(&settings.anthropic_key)
                .ok_or_else(|| missing("Anthropic"))?,
        ),
        "openai" => Box::new(
            openai::OpenAi::new(&settings.openai_base_url, &settings.openai_key)
                .ok_or_else(|| missing("OpenAI"))?,
        ),
        "google" => {
            Box::new(google::Gemini::new(&settings.google_key).ok_or_else(|| missing("Google"))?)
        }
        _ => Box::new(ollama::Ollama::new(&settings.base_url)),
    };
    Ok((provider, id.to_string()))
}

/// Every provider that is set up, in the order the model picker lists them:
/// Ollama always, then each cloud provider that has a key.
pub fn configured(settings: &Settings) -> Vec<Box<dyn Provider>> {
    let mut providers: Vec<Box<dyn Provider>> =
        vec![Box::new(ollama::Ollama::new(&settings.base_url))];
    if let Some(p) = anthropic::Anthropic::new(&settings.anthropic_key) {
        providers.push(Box::new(p));
    }
    if let Some(p) = openai::OpenAi::new(&settings.openai_base_url, &settings.openai_key) {
        providers.push(Box::new(p));
    }
    if let Some(p) = google::Gemini::new(&settings.google_key) {
        providers.push(Box::new(p));
    }
    providers
}

/// Whether `base_url` is this computer, so a prompt sent there stays on it.
pub fn is_loopback(base_url: &str) -> bool {
    let Some(url) = reqwest::Url::parse(base_url.trim()).ok() else {
        return false;
    };
    match url.host_str() {
        Some(host) => {
            host.eq_ignore_ascii_case("localhost")
                || host
                    .trim_matches(['[', ']'])
                    .parse::<IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        }
        None => false,
    }
}

/// The key, or `None` when it is blank.
fn key(key: &str) -> Option<String> {
    (!key.trim().is_empty()).then(|| key.to_string())
}

/// Prepend a system message to a list of `{role, content}` messages, for the
/// APIs that take the system prompt inline (OpenAI and Ollama). No-op if
/// blank.
pub fn with_system(system: &str, messages: Vec<Value>) -> Vec<Value> {
    if system.trim().is_empty() {
        return messages;
    }
    let mut out = Vec::with_capacity(messages.len() + 1);
    out.push(json!({ "role": "system", "content": system }));
    out.extend(messages);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            base_url: "http://ollama.example".into(),
            ..Settings::default()
        }
    }

    fn resolve(model_ref: &str, settings: &Settings) -> Result<(&'static str, String), String> {
        provider_for(model_ref, settings).map(|(provider, id)| (provider.id(), id))
    }

    #[test]
    fn a_prefix_picks_the_provider() {
        let settings = Settings {
            anthropic_key: "a".into(),
            openai_key: "o".into(),
            google_key: "g".into(),
            ..settings()
        };
        assert_eq!(
            resolve("anthropic:claude-x", &settings),
            Ok(("anthropic", "claude-x".into()))
        );
        assert_eq!(
            resolve("openai:gpt-x", &settings),
            Ok(("openai", "gpt-x".into()))
        );
        assert_eq!(
            resolve("google:gemini-x", &settings),
            Ok(("google", "gemini-x".into()))
        );
        assert_eq!(
            resolve("ollama:llama3.2:1b", &settings),
            Ok(("ollama", "llama3.2:1b".into()))
        );
    }

    /// Model references saved before prefixes existed are Ollama models, tag
    /// and all.
    #[test]
    fn a_bare_id_is_an_ollama_model() {
        assert_eq!(
            resolve("llama3.2:1b", &settings()),
            Ok(("ollama", "llama3.2:1b".into()))
        );
        assert_eq!(
            resolve("mistral", &settings()),
            Ok(("ollama", "mistral".into()))
        );
    }

    #[test]
    fn a_cloud_model_without_a_key_says_where_to_add_one() {
        let blank = Settings {
            anthropic_key: "  ".into(),
            ..settings()
        };
        for (model, name) in [
            ("anthropic:c", "Anthropic"),
            ("openai:g", "OpenAI"),
            ("google:m", "Google"),
        ] {
            assert_eq!(
                resolve(model, &blank).unwrap_err(),
                format!("No {name} API key set — add it under Cloud API keys.")
            );
        }
    }

    #[test]
    fn only_providers_with_keys_are_listed() {
        let ids = |s: &Settings| configured(s).iter().map(|p| p.id()).collect::<Vec<_>>();
        assert_eq!(ids(&settings()), vec!["ollama"]);
        let settings = Settings {
            google_key: "g".into(),
            anthropic_key: "a".into(),
            ..settings()
        };
        assert_eq!(ids(&settings), vec!["ollama", "anthropic", "google"]);
    }

    #[test]
    fn only_this_computer_counts_as_local() {
        for url in [
            "http://localhost:11434",
            "http://LOCALHOST:11434/",
            "http://127.0.0.1:1234/v1",
            "http://[::1]:11434",
        ] {
            assert!(is_loopback(url), "{url}");
        }
        for url in [
            "http://192.168.1.20:11434",
            "https://api.openai.com/v1",
            "not a url",
            "",
        ] {
            assert!(!is_loopback(url), "{url}");
        }
    }

    #[test]
    fn with_system_prepends_once_and_skips_when_blank() {
        let messages = vec![json!({ "role": "user", "content": "hi" })];
        let out = with_system("be nice", messages.clone());
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], json!({ "role": "system", "content": "be nice" }));
        assert_eq!(with_system("   ", messages).len(), 1);
    }

    /// A provider whose listing works or fails on demand, and which can see
    /// images only for models named `*-vision`.
    struct Fake {
        listing: Result<Vec<String>, String>,
    }

    impl Provider for Fake {
        fn id(&self) -> &'static str {
            "fake"
        }

        fn label(&self) -> &'static str {
            "Fake"
        }

        fn local(&self) -> bool {
            true
        }

        fn list_models(&self) -> BoxFuture<'_, Result<Vec<String>, String>> {
            let listing = self.listing.clone();
            Box::pin(async move { listing })
        }

        fn fallback_models(&self) -> Vec<String> {
            vec!["spare-vision".into()]
        }

        fn capabilities<'a>(&'a self, model: &'a str) -> BoxFuture<'a, Capabilities> {
            Box::pin(async move {
                Capabilities {
                    vision: model.ends_with("-vision"),
                    ..Capabilities::default()
                }
            })
        }

        fn stream<'a>(
            &'a self,
            _: &'a ChatRequest,
            _: &'a mut Sink<'_>,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<Ending, String>> {
            unreachable!("listing never streams")
        }
    }

    fn list(provider: &Fake) -> ModelList {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(models(provider))
    }

    fn listed(provider: &Fake) -> Vec<(String, bool, bool)> {
        list(provider)
            .models
            .into_iter()
            .map(|m| {
                assert_eq!(m.provider, "fake");
                (m.id, m.local, m.capabilities.vision)
            })
            .collect()
    }

    #[test]
    fn each_listed_model_carries_its_capabilities() {
        let provider = Fake {
            listing: Ok(vec!["text".into(), "eyes-vision".into()]),
        };
        assert_eq!(
            listed(&provider),
            vec![
                ("text".into(), true, false),
                ("eyes-vision".into(), true, true)
            ]
        );
    }

    #[test]
    fn a_failed_listing_offers_the_fallbacks_with_capabilities() {
        let provider = Fake {
            listing: Err("offline".into()),
        };
        assert_eq!(listed(&provider), vec![("spare-vision".into(), true, true)]);
    }

    #[test]
    fn a_listing_says_whether_the_provider_answered() {
        let answered = Fake {
            listing: Ok(Vec::new()),
        };
        let offline = Fake {
            listing: Err("connection refused".into()),
        };
        // Answering with no models is still answering: Ollama is up, with
        // nothing installed yet.
        assert!(list(&answered).reachable);
        assert!(!list(&offline).reachable);
    }

    #[test]
    fn model_info_is_camel_case_for_the_frontend() {
        let info = ModelInfo {
            id: "m".into(),
            provider: "ollama",
            local: true,
            capabilities: Capabilities {
                vision: true,
                context_window: Some(8192),
                ..Capabilities::default()
            },
        };
        assert_eq!(
            serde_json::to_value(info).unwrap(),
            json!({
                "id": "m",
                "provider": "ollama",
                "local": true,
                "capabilities": {
                    "vision": true,
                    "pdf": false,
                    "tools": false,
                    "thinking": false,
                    "contextWindow": 8192,
                    "maxOutput": null,
                },
            })
        );
    }

    #[test]
    fn the_cache_keeps_what_it_is_given_until_cleared() {
        let cache = Cache::new();
        assert_eq!(cache.get("m"), None);
        let seen = Capabilities {
            tools: true,
            ..Capabilities::default()
        };
        cache.put("m".into(), seen.clone());
        assert_eq!(cache.get("m"), Some(seen));
        cache.clear();
        assert_eq!(cache.get("m"), None);
    }

    #[test]
    fn plain_text_is_only_for_a_single_text_part() {
        assert_eq!(Message::user("hi").plain_text(), Some("hi"));
        let image = Content::Image {
            mime: "image/png".into(),
            data: "aW1n".into(),
        };
        let mixed = Message {
            role: Role::User,
            content: vec![Content::Text("hi".into()), image],
        };
        assert_eq!(mixed.plain_text(), None);
    }
}
