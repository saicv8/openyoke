//! What a conversation and its nodes look like on disk (storage format 2).
//!
//! Every field is `#[serde(default)]` except a node's `id`, so a file written
//! before a field existed still loads. Unknown fields are ignored, so a file
//! that a later build added fields to loads too. A file whose `version` is
//! newer than [`FORMAT_VERSION`] is refused instead: saving it again would
//! silently drop whatever that version added.
//!
//! JSON keys are camelCase, matching what the frontend already reads.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// The storage format these types read and write. Version 1 was the single
/// `conversations.json`; see `store.rs` for the version 2 layout.
pub const FORMAT_VERSION: u32 = 2;

fn format_version() -> u32 {
    FORMAT_VERSION
}

/// Whether a title was made up by the app or typed by the user. An automatic
/// title never replaces one the user chose.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TitleSource {
    #[default]
    Auto,
    User,
}

/// Everything about a conversation except its nodes: what the sidebar lists.
/// `index.json` holds one of these per conversation.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMeta {
    /// Taken from the file name when a conversation is read, so it can't
    /// disagree with where the conversation is stored.
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub title_source: TitleSource,
    /// Unix time in milliseconds.
    #[serde(default)]
    pub created_at: u64,
    /// Unix time in milliseconds. Moves when nodes are added or deleted, not
    /// when the conversation is renamed, starred or rearranged.
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub project_id: Option<u64>,
    /// The model the conversation last asked, as `provider:id`.
    #[serde(default)]
    pub model: Option<String>,
    /// The node at the end of the path the chat shows.
    #[serde(default)]
    pub active_leaf: Option<u64>,
    /// Whether the composer's Web toggle is on in this conversation. Off
    /// unless turned on: nothing goes to a search engine by default.
    #[serde(default)]
    pub web_search: bool,
}

/// One conversation file: its metadata, flattened to the top level, and its
/// nodes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    #[serde(default = "format_version")]
    pub version: u32,
    #[serde(flatten)]
    pub meta: ConversationMeta,
    #[serde(default)]
    pub nodes: Vec<Node>,
}

impl Conversation {
    pub fn new(meta: ConversationMeta) -> Self {
        Conversation { version: FORMAT_VERSION, meta, nodes: Vec::new() }
    }

    /// Bring every node's derived fields in line (see [`Node::normalize`]).
    pub fn normalize(&mut self) {
        self.nodes.iter_mut().for_each(Node::normalize);
    }
}

/// One interaction: the user's question and everything the model sent back.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    /// Required: a node without an id can't be placed in the tree, so a file
    /// holding one is treated as corrupt rather than guessed at.
    pub id: u64,
    /// None for the first node of a thread (a child of the virtual root).
    #[serde(default)]
    pub parent_id: Option<u64>,
    /// Unix time in milliseconds.
    #[serde(default)]
    pub created_at: u64,
    /// `provider:id`. Empty on nodes from before models were recorded.
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// The reply, in the order it arrived. This is the source of truth.
    #[serde(default)]
    pub parts: Vec<Part>,
    /// The reply's text parts joined together. Derived from `parts`, and kept
    /// in the file so it stays readable and the graph can preview a node
    /// without walking its parts.
    #[serde(default)]
    pub answer: String,
    #[serde(default)]
    pub status: NodeStatus,
    #[serde(default)]
    pub usage: Option<Usage>,
    /// The web sources the answer cites as `[n]`.
    #[serde(default)]
    pub citations: Vec<Citation>,
    #[serde(default)]
    pub options: NodeOptions,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    /// Whether the follow-ups under this node are folded away in the graph.
    /// Left out of the file when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
}

impl Node {
    /// The reply as text: every text part, in order, separated by a blank line.
    pub fn text(&self) -> String {
        let texts: Vec<&str> = self
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        texts.join("\n\n")
    }

    /// Make `answer` agree with `parts`. A node with text in `answer` but no
    /// parts (hand-written, or older) gets that text as its one text part
    /// first, so nothing in `answer` is ever lost.
    pub fn normalize(&mut self) {
        if self.parts.is_empty() && !self.answer.is_empty() {
            self.parts.push(Part::Text { text: std::mem::take(&mut self.answer) });
        }
        self.answer = self.text();
    }
}

/// A piece of a reply. Stored as `{ "type": "text", ... }`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Part {
    Text {
        #[serde(default)]
        text: String,
    },
    /// The model's reasoning, shown collapsed above the answer.
    Thinking {
        #[serde(default)]
        text: String,
        /// Some providers sign their reasoning and want it sent back unchanged.
        #[serde(default)]
        signature: Option<String>,
        #[serde(default)]
        duration_ms: Option<u64>,
    },
    ToolUse {
        #[serde(default)]
        id: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        input: Value,
    },
    ToolResult {
        #[serde(default)]
        tool_use_id: String,
        #[serde(default)]
        content: String,
        #[serde(default)]
        is_error: bool,
    },
    Artifact {
        #[serde(default)]
        id: String,
        /// html, svg, mermaid, markdown or code.
        #[serde(default)]
        kind: String,
        #[serde(default)]
        title: String,
        /// For code artifacts.
        #[serde(default)]
        language: Option<String>,
        #[serde(default)]
        version: u32,
        #[serde(default)]
        content: String,
        /// False when the reply ended in the middle of the artifact.
        #[serde(default)]
        complete: bool,
    },
}

/// How a node's generation ended. Stored as `{ "kind": "complete" }`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum NodeStatus {
    /// Still generating.
    Streaming,
    #[default]
    Complete,
    /// The reply ended before the model was finished: an output cap, a
    /// content filter, a dropped connection. `reason` says which.
    Truncated {
        #[serde(default)]
        reason: String,
    },
    /// The user stopped it.
    Stopped,
    /// The app quit or crashed while it was streaming.
    Interrupted,
    Failed {
        #[serde(default)]
        error: String,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
}

/// A web source, numbered as the answer cites it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Citation {
    #[serde(default)]
    pub n: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
}

/// A file attached to the question. The bytes live in the attachment store,
/// named by their hash.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub size: u64,
}

/// What the user asked for when they sent the question.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NodeOptions {
    #[serde(default)]
    pub web_search: bool,
}

/// A change to a conversation's metadata. Fields left out stay as they are;
/// for the nullable ones, `null` clears the value.
#[derive(Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConversationPatch {
    pub title: Option<String>,
    /// Defaults to `user` when a title is given without one.
    pub title_source: Option<TitleSource>,
    pub starred: Option<bool>,
    #[serde(default, deserialize_with = "nullable")]
    pub project_id: Option<Option<u64>>,
    #[serde(default, deserialize_with = "nullable")]
    pub model: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    pub active_leaf: Option<Option<u64>>,
    pub web_search: Option<bool>,
}

/// Tells a field that's present but null (`Some(None)`) apart from one that's
/// absent (`None`, via `#[serde(default)]`).
fn nullable<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

impl ConversationPatch {
    pub fn apply(self, meta: &mut ConversationMeta) {
        if let Some(title) = self.title {
            let source = self.title_source.unwrap_or(TitleSource::User);
            // Never let an automatic title replace one the user typed.
            if !(source == TitleSource::Auto && meta.title_source == TitleSource::User) {
                meta.title = title;
                meta.title_source = source;
            }
        } else if let Some(source) = self.title_source {
            meta.title_source = source;
        }
        if let Some(starred) = self.starred {
            meta.starred = starred;
        }
        if let Some(project_id) = self.project_id {
            meta.project_id = project_id;
        }
        if let Some(model) = self.model {
            meta.model = model;
        }
        if let Some(active_leaf) = self.active_leaf {
            meta.active_leaf = active_leaf;
        }
        if let Some(web_search) = self.web_search {
            meta.web_search = web_search;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn full_node() -> Node {
        Node {
            id: 7,
            parent_id: Some(3),
            created_at: 1_765_000_000_000,
            model: "ollama:llama3.2:1b".into(),
            question: "q".into(),
            attachments: vec![Attachment {
                sha256: "ab".repeat(32),
                name: "photo.png".into(),
                mime: "image/png".into(),
                size: 1234,
            }],
            parts: vec![
                Part::Thinking { text: "hmm".into(), signature: Some("sig".into()), duration_ms: Some(1200) },
                Part::ToolUse { id: "t1".into(), name: "web__search".into(), input: json!({ "q": "x" }) },
                Part::ToolResult { tool_use_id: "t1".into(), content: "result".into(), is_error: false },
                Part::Text { text: "first".into() },
                Part::Artifact {
                    id: "a1".into(),
                    kind: "code".into(),
                    title: "Script".into(),
                    language: Some("rust".into()),
                    version: 2,
                    content: "fn main() {}".into(),
                    complete: true,
                },
                Part::Text { text: "second".into() },
            ],
            answer: "first\n\nsecond".into(),
            status: NodeStatus::Truncated { reason: "output cap".into() },
            usage: Some(Usage { input_tokens: Some(10), output_tokens: Some(20) }),
            citations: vec![Citation { n: 1, title: "Example".into(), url: "https://example.com".into() }],
            options: NodeOptions { web_search: true },
            x: 12.5,
            y: -40.0,
            collapsed: true,
        }
    }

    #[test]
    fn a_full_conversation_round_trips_unchanged() {
        let conversation = Conversation {
            version: FORMAT_VERSION,
            meta: ConversationMeta {
                id: 4,
                title: "Trip".into(),
                title_source: TitleSource::User,
                created_at: 1,
                updated_at: 2,
                starred: true,
                project_id: Some(9),
                model: Some("anthropic:claude".into()),
                active_leaf: Some(7),
                web_search: true,
            },
            nodes: vec![full_node()],
        };
        let text = serde_json::to_string_pretty(&conversation).unwrap();
        let back: Conversation = serde_json::from_str(&text).unwrap();
        assert_eq!(back, conversation);
    }

    /// The shape on disk is part of the format: camelCase keys, metadata at
    /// the top level, and tagged parts and statuses.
    #[test]
    fn the_file_shape_is_camel_case_and_flat() {
        let conversation = Conversation {
            version: FORMAT_VERSION,
            meta: ConversationMeta { id: 4, title: "Trip".into(), active_leaf: Some(7), ..Default::default() },
            nodes: vec![full_node()],
        };
        let value = serde_json::to_value(&conversation).unwrap();
        assert_eq!(value["version"], 2);
        assert_eq!(value["id"], 4);
        assert_eq!(value["titleSource"], "auto");
        assert_eq!(value["activeLeaf"], 7);
        assert_eq!(value["webSearch"], false);
        assert!(value.get("meta").is_none(), "metadata is flattened");

        let node = &value["nodes"][0];
        assert_eq!(node["parentId"], 3);
        assert_eq!(node["createdAt"], 1_765_000_000_000u64);
        assert_eq!(node["status"], json!({ "kind": "truncated", "reason": "output cap" }));
        assert_eq!(node["parts"][0]["type"], "thinking");
        assert_eq!(node["parts"][0]["durationMs"], 1200);
        assert_eq!(node["parts"][2]["toolUseId"], "t1");
        assert_eq!(node["parts"][3], json!({ "type": "text", "text": "first" }));
        assert_eq!(node["options"], json!({ "webSearch": true }));
        assert_eq!(node["usage"], json!({ "inputTokens": 10, "outputTokens": 20 }));
        assert_eq!(node["citations"], json!([{ "n": 1, "title": "Example", "url": "https://example.com" }]));
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let conversation: Conversation = serde_json::from_value(json!({
            "version": 2,
            "id": 1,
            "title": "t",
            "someFutureField": { "a": 1 },
            "nodes": [{
                "id": 1,
                "question": "q",
                "anotherFutureField": [1, 2, 3],
                "status": { "kind": "complete", "extra": true },
                "parts": [{ "type": "text", "text": "a", "extra": 1 }],
            }],
        }))
        .unwrap();
        assert_eq!(conversation.meta.title, "t");
        assert_eq!(conversation.nodes[0].question, "q");
        assert_eq!(conversation.nodes[0].parts, vec![Part::Text { text: "a".into() }]);
    }

    #[test]
    fn missing_fields_get_their_defaults() {
        let conversation: Conversation = serde_json::from_value(json!({ "nodes": [{ "id": 1 }] })).unwrap();
        assert_eq!(conversation.version, FORMAT_VERSION);
        assert_eq!(conversation.meta, ConversationMeta::default());
        assert_eq!(conversation.nodes[0], Node { id: 1, ..Default::default() });

        let node = &conversation.nodes[0];
        assert_eq!(node.parent_id, None);
        assert_eq!(node.status, NodeStatus::Complete);
        assert!(node.parts.is_empty() && node.citations.is_empty() && node.attachments.is_empty());
        assert_eq!(node.options, NodeOptions { web_search: false });
        assert_eq!((node.x, node.y), (0.0, 0.0));

        // Nothing at all is a valid, empty conversation.
        let empty: Conversation = serde_json::from_value(json!({})).unwrap();
        assert!(empty.nodes.is_empty());

        // And each part and status variant fills its own fields in.
        let part: Part = serde_json::from_value(json!({ "type": "artifact" })).unwrap();
        assert!(matches!(part, Part::Artifact { version: 0, complete: false, .. }));
        let status: NodeStatus = serde_json::from_value(json!({ "kind": "failed" })).unwrap();
        assert_eq!(status, NodeStatus::Failed { error: String::new() });
    }

    #[test]
    fn a_folded_node_says_so_and_an_unfolded_one_leaves_it_out() {
        let unfolded = serde_json::to_value(Node {
            id: 1,
            ..Default::default()
        })
        .unwrap();
        assert!(unfolded.get("collapsed").is_none(), "{unfolded}");
        let folded = serde_json::to_value(Node {
            id: 1,
            collapsed: true,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(folded["collapsed"], json!(true));
        let read: Node = serde_json::from_value(json!({ "id": 1, "collapsed": true })).unwrap();
        assert!(read.collapsed);
        let old: Node = serde_json::from_value(json!({ "id": 1 })).unwrap();
        assert!(!old.collapsed);
    }

    #[test]
    fn a_node_without_an_id_is_rejected() {
        let result = serde_json::from_value::<Conversation>(json!({ "nodes": [{ "question": "q" }] }));
        assert!(result.is_err());
    }

    #[test]
    fn answer_is_derived_from_the_text_parts() {
        let mut node = full_node();
        node.answer = "stale".into();
        node.normalize();
        assert_eq!(node.answer, "first\n\nsecond");
        assert_eq!(node.text(), "first\n\nsecond");
    }

    /// A node with only `answer` keeps that text, as its one text part.
    #[test]
    fn an_answer_without_parts_becomes_a_text_part() {
        let mut node = Node { id: 1, answer: "hello".into(), ..Default::default() };
        node.normalize();
        assert_eq!(node.parts, vec![Part::Text { text: "hello".into() }]);
        assert_eq!(node.answer, "hello");

        let mut empty = Node { id: 2, ..Default::default() };
        empty.normalize();
        assert!(empty.parts.is_empty());
        assert_eq!(empty.answer, "");
    }

    fn patch(value: Value) -> ConversationPatch {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_patch_changes_only_what_it_names() {
        let mut meta = ConversationMeta {
            id: 1,
            title: "Old".into(),
            starred: true,
            project_id: Some(3),
            model: Some("m".into()),
            active_leaf: Some(5),
            ..Default::default()
        };
        patch(json!({ "starred": false })).apply(&mut meta);
        assert!(!meta.starred);
        assert_eq!(meta.title, "Old");
        assert_eq!(meta.project_id, Some(3));
        assert_eq!(meta.model.as_deref(), Some("m"));
        assert_eq!(meta.active_leaf, Some(5));
    }

    #[test]
    fn null_clears_a_nullable_field_and_absent_leaves_it() {
        let mut meta = ConversationMeta { project_id: Some(3), model: Some("m".into()), active_leaf: Some(5), ..Default::default() };
        patch(json!({ "projectId": null, "activeLeaf": 8 })).apply(&mut meta);
        assert_eq!(meta.project_id, None);
        assert_eq!(meta.active_leaf, Some(8));
        assert_eq!(meta.model.as_deref(), Some("m"));
    }

    #[test]
    fn a_rename_is_the_users_unless_marked_automatic() {
        let mut meta = ConversationMeta { title: "New conversation".into(), ..Default::default() };
        patch(json!({ "title": "From the question", "titleSource": "auto" })).apply(&mut meta);
        assert_eq!(meta.title, "From the question");
        assert_eq!(meta.title_source, TitleSource::Auto);

        patch(json!({ "title": "Mine" })).apply(&mut meta);
        assert_eq!(meta.title, "Mine");
        assert_eq!(meta.title_source, TitleSource::User);
    }

    #[test]
    fn an_automatic_title_never_replaces_the_users() {
        let mut meta = ConversationMeta { title: "Mine".into(), title_source: TitleSource::User, ..Default::default() };
        patch(json!({ "title": "Generated", "titleSource": "auto" })).apply(&mut meta);
        assert_eq!(meta.title, "Mine");
        assert_eq!(meta.title_source, TitleSource::User);
    }

    #[test]
    fn web_search_is_off_until_turned_on_and_a_patch_sets_it() {
        // A file from before the toggle was saved per conversation.
        let old: ConversationMeta =
            serde_json::from_value(json!({ "id": 1, "title": "Old" })).unwrap();
        assert!(!old.web_search);

        let mut meta = ConversationMeta {
            active_leaf: Some(5),
            ..Default::default()
        };
        patch(json!({ "webSearch": true })).apply(&mut meta);
        assert!(meta.web_search);
        assert_eq!(meta.active_leaf, Some(5));
        patch(json!({ "webSearch": false })).apply(&mut meta);
        assert!(!meta.web_search);
    }

    #[test]
    fn a_patch_with_an_unknown_field_is_rejected() {
        assert!(serde_json::from_value::<ConversationPatch>(json!({ "titel": "typo" })).is_err());
    }
}
