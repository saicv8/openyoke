//! The one-time upgrade from storage format 1 (everything in one
//! `conversations.json`) to format 2 (one file per conversation plus an index;
//! see `store.rs`).
//!
//! [`migrate_v1`] is the conversion, a pure function. [`run`] drives it when
//! the storage folder is opened. It does nothing unless the folder still holds
//! an unconverted version 1 file, and its steps are ordered so that stopping at
//! any point loses nothing:
//!
//! 1. Read and convert the version 1 file. If it doesn't parse, stop here:
//!    nothing has been written, and the file is never overwritten.
//! 2. Write the conversation files. The conversion is deterministic, so if a
//!    run was cut short here, the next one writes the same files again.
//! 3. Write the index. From here on the folder is version 2, and the
//!    migration won't run again.
//! 4. Move the version 1 file into `backup/`. If this step fails, the file is
//!    left where it was.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::model::{Conversation, ConversationMeta, Node, NodeStatus, TitleSource};
use crate::store::{needs_migration, Store, V1_FILE};

const BACKUP_DIR: &str = "backup";
const DEFAULT_TITLE: &str = "New conversation";
/// For a node marked truncated without saying why.
const UNKNOWN_CUTOFF: &str = "the reply ended before it was finished";

/// What a finished migration did, for the notice the user sees once.
#[derive(Debug, PartialEq)]
pub struct Report {
    pub conversations: usize,
    pub nodes: usize,
    /// Where the version 1 file went: `backup/conversations.v1.json`, or None
    /// if it couldn't be moved and is still beside the new files.
    pub backup: Option<PathBuf>,
}

impl Report {
    pub fn notice(&self) -> String {
        let moved = match self.backup.as_ref().and_then(|path| path.file_name()) {
            Some(name) => format!("The original file is kept in {BACKUP_DIR}/{}.", name.to_string_lossy()),
            None => format!("The original {V1_FILE} couldn't be moved to {BACKUP_DIR}/, so it's still in the folder."),
        };
        format!(
            "Upgraded {} conversation(s) and {} node(s) to the new storage format. {moved}",
            self.conversations, self.nodes
        )
    }
}

/// Convert the parsed contents of a version 1 `conversations.json`.
///
/// Every conversation and every node is kept:
/// - An answer becomes the node's one text part, and `truncated: "reason"`
///   becomes a truncated status with that reason.
/// - A conversation with a missing or repeated id gets a new one past the
///   highest id; so does a node with no id. A repeated node id is kept as it
///   is, since its children's `parentId`s can't say which copy they meant
///   (the tree code reads it exactly as version 1 did).
/// - A conversation stored under the old `messages` key, with no `nodes`,
///   comes through with no nodes, as version 1 showed it.
/// - Version 1 had no timestamps. They're made up from the file's modified
///   time as `mtime - (highest id - id)` seconds, which keeps the id order.
///
/// Fails only on a file whose shape isn't a list of conversations, each with
/// a list of nodes. A file like that is left for the user to look at.
pub fn migrate_v1(items: Vec<Value>, mtime_ms: u64) -> Result<Vec<Conversation>, String> {
    let objects = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            item.as_object()
                .ok_or_else(|| format!("item {} of the list isn't a conversation", i + 1))
        })
        .collect::<Result<Vec<_>, _>>()?;

    let ids = assign_ids(objects.iter().map(|c| c.get("id").and_then(Value::as_u64)), true);
    let highest = ids.iter().copied().max().unwrap_or(0);

    objects
        .into_iter()
        .zip(ids)
        .map(|(object, id)| {
            let nodes = migrate_nodes(object, id, mtime_ms)?;
            let created_at = synthesize(mtime_ms, highest, id);
            let latest = nodes.iter().max_by_key(|n| n.id);
            let title = object.get("title").and_then(Value::as_str).filter(|t| !t.trim().is_empty());
            let mut conversation = Conversation::new(ConversationMeta {
                id,
                title: title.unwrap_or(DEFAULT_TITLE).to_string(),
                title_source: TitleSource::Auto,
                created_at,
                updated_at: created_at,
                model: latest.map(|n| n.model.clone()).filter(|m| !m.is_empty()),
                active_leaf: latest.map(|n| n.id),
                ..Default::default()
            });
            conversation.nodes = nodes;
            conversation.normalize();
            Ok(conversation)
        })
        .collect()
}

fn migrate_nodes(conversation: &Map<String, Value>, conversation_id: u64, mtime_ms: u64) -> Result<Vec<Node>, String> {
    let values = match conversation.get("nodes") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(values)) => values,
        Some(_) => return Err(format!("conversation {conversation_id}'s nodes aren't a list")),
    };
    let objects = values
        .iter()
        .enumerate()
        .map(|(i, value)| {
            value
                .as_object()
                .ok_or_else(|| format!("node {} of conversation {conversation_id} isn't a node", i + 1))
        })
        .collect::<Result<Vec<_>, _>>()?;

    let ids = assign_ids(objects.iter().map(|n| n.get("id").and_then(Value::as_u64)), false);
    let highest = ids.iter().copied().max().unwrap_or(0);
    let text = |node: &Map<String, Value>, key: &str| {
        node.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
    };

    Ok(objects
        .into_iter()
        .zip(ids)
        .map(|(node, id)| Node {
            id,
            parent_id: node.get("parentId").and_then(Value::as_u64),
            created_at: synthesize(mtime_ms, highest, id),
            model: text(node, "model"),
            question: text(node, "question"),
            answer: text(node, "answer"),
            status: match node.get("truncated") {
                None | Some(Value::Null) | Some(Value::Bool(false)) => NodeStatus::Complete,
                Some(Value::String(reason)) if !reason.trim().is_empty() => {
                    NodeStatus::Truncated { reason: reason.clone() }
                }
                Some(_) => NodeStatus::Truncated { reason: UNKNOWN_CUTOFF.to_string() },
            },
            x: node.get("x").and_then(Value::as_f64).unwrap_or(0.0),
            y: node.get("y").and_then(Value::as_f64).unwrap_or(0.0),
            ..Default::default()
        })
        .collect())
}

/// Keep each id that's present, and give the rest new ones past the highest.
/// With `unique`, a repeat of an id already used also gets a new one.
fn assign_ids(ids: impl Iterator<Item = Option<u64>>, unique: bool) -> Vec<u64> {
    let ids: Vec<Option<u64>> = ids.collect();
    let mut next = ids.iter().flatten().copied().max().map_or(1, |max| max + 1);
    let mut used = HashSet::new();
    ids.into_iter()
        .map(|id| match id {
            Some(id) if used.insert(id) || !unique => id,
            _ => {
                next += 1;
                next - 1
            }
        })
        .collect()
}

/// `mtime - (highest - id)` seconds, in milliseconds.
fn synthesize(mtime_ms: u64, highest: u64, id: u64) -> u64 {
    mtime_ms.saturating_sub(highest.saturating_sub(id).saturating_mul(1000))
}

/// Convert the folder's version 1 file, if it has one that hasn't been
/// converted. Returns None when there was nothing to do.
pub fn run(root: &Path) -> Result<Option<Report>, String> {
    if !needs_migration(root) {
        return Ok(None);
    }
    let v1 = root.join(V1_FILE);
    let unchanged = "Nothing has been changed. Fix or move the file, or choose another folder.";

    // 1. Read and convert. Any failure here leaves the folder exactly as it was.
    let text = fs::read_to_string(&v1).map_err(|e| format!("Couldn't read {V1_FILE} to upgrade it: {e}. {unchanged}"))?;
    let items: Vec<Value> = if text.trim().is_empty() {
        Vec::new() // an empty file holds nothing to lose
    } else {
        serde_json::from_str(&text)
            .map_err(|e| format!("{V1_FILE} can't be upgraded because it is corrupt: {e}. {unchanged}"))?
    };
    let mtime_ms = fs::metadata(&v1)
        .and_then(|meta| meta.modified())
        .unwrap_or_else(|_| SystemTime::now())
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let mut conversations = migrate_v1(items, mtime_ms)
        .map_err(|e| format!("{V1_FILE} can't be upgraded: {e}. {unchanged}"))?;

    // 2. The conversation files. One that's already there must be this same
    //    conversation, left by a run that was cut short; anything else is
    //    someone's data, and is never overwritten.
    let store = Store::open_unchecked(root)?;
    for conversation in &mut conversations {
        let id = conversation.meta.id;
        if store.exists(id) {
            match store.get(id) {
                Ok(existing) if existing == *conversation => continue,
                _ => {
                    return Err(format!(
                        "Couldn't upgrade {V1_FILE}: conversations/{id}.json already exists and isn't \
                         the conversation the upgrade would write there, so it was not overwritten. \
                         Move the conversations folder somewhere else and restart OpenYoke."
                    ))
                }
            }
        }
        store.write_file(conversation)?;
    }

    // 3. The index. The folder is version 2 from here.
    store.write_index(conversations.iter().map(|c| c.meta.clone()).collect())?;

    // 4. Keep the original.
    let backup = match backup_path(root).and_then(|path| fs::rename(&v1, &path).map(|_| path).map_err(|e| e.to_string())) {
        Ok(path) => Some(path),
        Err(e) => {
            eprintln!("storage: upgraded, but couldn't move {V1_FILE} into {BACKUP_DIR}/ ({e}); leaving it in place");
            None
        }
    };

    Ok(Some(Report {
        conversations: conversations.len(),
        nodes: conversations.iter().map(|c| c.nodes.len()).sum(),
        backup,
    }))
}

/// `backup/conversations.v1.json`, or a numbered name beside it if that's
/// taken, so an earlier backup is never replaced.
fn backup_path(root: &Path) -> Result<PathBuf, String> {
    let dir = root.join(BACKUP_DIR);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut path = dir.join("conversations.v1.json");
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("conversations.v1.{n}.json"));
        n += 1;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Part;
    use crate::store::test_support::TempDir;
    use serde_json::json;

    const MTIME: u64 = 1_765_000_000_000;

    fn migrate(value: Value) -> Vec<Conversation> {
        let items = match value {
            Value::Array(items) => items,
            _ => panic!("fixture must be a list"),
        };
        migrate_v1(items, MTIME).unwrap()
    }

    /// A conversation the way version 1 wrote it.
    fn v1_fixture() -> Value {
        json!([
            { "id": 1, "title": "Colours", "nodes": [
                { "id": 1, "parentId": null, "question": "Name a colour.", "answer": "Blue.", "model": "ollama:llama3.2:1b", "x": 0, "y": 0 },
                { "id": 2, "parentId": 1, "question": "Why?", "answer": "Because", "model": "ollama:llama3.2:1b", "x": -160.5, "y": 220, "truncated": "the model hit its output limit" },
                { "id": 3, "parentId": 1, "question": "Another?", "answer": "Green.", "model": "anthropic:claude", "x": 160, "y": 220 }
            ] },
            { "id": 2, "title": "New conversation", "nodes": [] }
        ])
    }

    #[test]
    fn an_empty_list_migrates_to_nothing() {
        assert!(migrate(json!([])).is_empty());
    }

    #[test]
    fn every_node_answer_and_position_survives() {
        let conversations = migrate(v1_fixture());
        assert_eq!(conversations.len(), 2);
        let colours = &conversations[0];
        assert_eq!(colours.meta.title, "Colours");
        assert_eq!(colours.meta.title_source, TitleSource::Auto);
        assert_eq!(colours.nodes.len(), 3);

        let why = &colours.nodes[1];
        assert_eq!((why.id, why.parent_id), (2, Some(1)));
        assert_eq!(why.question, "Why?");
        assert_eq!(why.model, "ollama:llama3.2:1b");
        assert_eq!((why.x, why.y), (-160.5, 220.0));
        assert_eq!(colours.nodes[0].parent_id, None);
        assert!(conversations[1].nodes.is_empty());
    }

    #[test]
    fn an_answer_becomes_a_text_part() {
        let node = &migrate(v1_fixture())[0].nodes[0];
        assert_eq!(node.parts, vec![Part::Text { text: "Blue.".into() }]);
        assert_eq!(node.answer, "Blue.");
        assert_eq!(node.status, NodeStatus::Complete);
    }

    #[test]
    fn a_truncated_node_keeps_its_reason_as_its_status() {
        let nodes = &migrate(v1_fixture())[0].nodes;
        assert_eq!(nodes[1].status, NodeStatus::Truncated { reason: "the model hit its output limit".into() });
        assert_eq!(nodes[1].answer, "Because", "the partial text is kept");

        // Version 1 only ever wrote a reason, but be ready for anything else.
        let odd = migrate(json!([{ "id": 1, "nodes": [
            { "id": 1, "truncated": true },
            { "id": 2, "truncated": "" },
            { "id": 3, "truncated": false },
            { "id": 4, "truncated": null }
        ] }]));
        let statuses: Vec<&NodeStatus> = odd[0].nodes.iter().map(|n| &n.status).collect();
        let unknown = NodeStatus::Truncated { reason: UNKNOWN_CUTOFF.into() };
        assert_eq!(statuses, vec![&unknown, &unknown, &NodeStatus::Complete, &NodeStatus::Complete]);
    }

    #[test]
    fn the_legacy_messages_key_comes_through_with_no_nodes() {
        let conversations = migrate(json!([{ "id": 1, "title": "old", "messages": [{ "role": "user", "content": "hi" }] }]));
        assert_eq!(conversations[0].meta.title, "old");
        assert!(conversations[0].nodes.is_empty());
    }

    #[test]
    fn gaps_in_ids_are_kept_and_timestamps_follow_id_order() {
        let conversations = migrate(json!([
            { "id": 2, "nodes": [{ "id": 1 }, { "id": 7, "parentId": 1 }] },
            { "id": 9, "nodes": [] },
            { "id": 5, "nodes": [] }
        ]));
        let ids: Vec<u64> = conversations.iter().map(|c| c.meta.id).collect();
        assert_eq!(ids, vec![2, 9, 5]);

        // mtime - (highest - id) seconds: the newest conversation and node land
        // on the file's mtime, and each id step back is a second earlier.
        let created: Vec<u64> = conversations.iter().map(|c| c.meta.created_at).collect();
        assert_eq!(created, vec![MTIME - 7_000, MTIME, MTIME - 4_000]);
        assert_eq!(conversations[0].meta.updated_at, MTIME - 7_000);
        let nodes: Vec<u64> = conversations[0].nodes.iter().map(|n| n.created_at).collect();
        assert_eq!(nodes, vec![MTIME - 6_000, MTIME]);
    }

    #[test]
    fn the_latest_node_sets_the_active_path_and_model() {
        let meta = &migrate(v1_fixture())[0].meta;
        assert_eq!(meta.active_leaf, Some(3));
        assert_eq!(meta.model.as_deref(), Some("anthropic:claude"));

        let empty = &migrate(v1_fixture())[1].meta;
        assert_eq!((empty.active_leaf, empty.model.as_deref()), (None, None));
    }

    /// Hand-edited files: nothing is dropped, and no two conversations share
    /// an id (they'd share a file).
    #[test]
    fn missing_and_repeated_conversation_ids_get_new_ones() {
        let conversations = migrate(json!([
            { "id": 3, "title": "a" },
            { "title": "no id" },
            { "id": 3, "title": "repeat" },
            { "id": "4", "title": "string id" }
        ]));
        let ids: Vec<(u64, &str)> = conversations.iter().map(|c| (c.meta.id, c.meta.title.as_str())).collect();
        assert_eq!(ids, vec![(3, "a"), (4, "no id"), (5, "repeat"), (6, "string id")]);
    }

    #[test]
    fn a_node_without_an_id_gets_one_and_repeats_are_kept() {
        let nodes = &migrate(json!([{ "id": 1, "nodes": [
            { "id": 2, "question": "a" },
            { "question": "no id" },
            { "id": 2, "question": "repeat" }
        ] }]))[0]
            .nodes;
        let ids: Vec<(u64, &str)> = nodes.iter().map(|n| (n.id, n.question.as_str())).collect();
        assert_eq!(ids, vec![(2, "a"), (3, "no id"), (2, "repeat")]);
    }

    #[test]
    fn a_missing_title_gets_the_default() {
        let conversations = migrate(json!([{ "id": 1 }, { "id": 2, "title": "  " }, { "id": 3, "title": 7 }]));
        assert!(conversations.iter().all(|c| c.meta.title == DEFAULT_TITLE));
    }

    #[test]
    fn a_file_that_isnt_a_list_of_conversations_is_refused() {
        assert!(migrate_v1(vec![json!(5)], MTIME).unwrap_err().contains("item 1"));
        assert!(migrate_v1(vec![json!({ "id": 1, "nodes": "x" })], MTIME).unwrap_err().contains("aren't a list"));
        assert!(migrate_v1(vec![json!({ "id": 1, "nodes": [1] })], MTIME).unwrap_err().contains("node 1"));
    }

    // --- The driver, on real folders ------------------------------------------

    fn write_v1(dir: &TempDir, body: &str) {
        fs::write(dir.0.join(V1_FILE), body).unwrap();
    }

    #[test]
    fn run_converts_writes_the_index_and_keeps_a_backup() {
        let dir = TempDir::new();
        let body = serde_json::to_string_pretty(&v1_fixture()).unwrap();
        write_v1(&dir, &body);
        let mtime = mtime_of(&dir);

        let report = run(&dir.0).unwrap().unwrap();
        assert_eq!((report.conversations, report.nodes), (2, 3));
        let backup = report.backup.clone().unwrap();
        assert_eq!(backup, dir.0.join("backup/conversations.v1.json"));
        assert_eq!(fs::read_to_string(&backup).unwrap(), body, "the backup is the original, byte for byte");
        assert!(!dir.0.join(V1_FILE).exists());
        assert!(report.notice().contains("backup/conversations.v1.json"));

        let store = Store::open(&dir.0).unwrap();
        let listing = store.list().unwrap();
        assert_eq!(listing.conversations.iter().map(|m| m.id).collect::<Vec<_>>(), vec![1, 2]);
        assert!(listing.unreadable.is_empty());
        let expected = migrate_v1(v1_fixture().as_array().unwrap().clone(), mtime).unwrap();
        assert_eq!(store.get(1).unwrap(), expected[0]);
        assert_eq!(store.get(1).unwrap().meta.updated_at, mtime - 1_000);
    }

    #[test]
    fn running_again_does_nothing() {
        let dir = TempDir::new();
        write_v1(&dir, &v1_fixture().to_string());
        run(&dir.0).unwrap().unwrap();
        let index = fs::read_to_string(dir.0.join("index.json")).unwrap();

        assert_eq!(run(&dir.0).unwrap(), None);
        assert_eq!(fs::read_to_string(dir.0.join("index.json")).unwrap(), index);
    }

    #[test]
    fn a_fresh_folder_has_nothing_to_migrate() {
        let dir = TempDir::new();
        assert_eq!(run(&dir.0).unwrap(), None);
        assert!(fs::read_dir(&dir.0).unwrap().next().is_none(), "nothing was created");
    }

    #[test]
    fn a_corrupt_file_aborts_and_is_never_touched() {
        let dir = TempDir::new();
        let body = "[{ \"id\": 1, \"nodes\": [ { \"id\": 1, \"question\": \"cut off mid-wri";
        write_v1(&dir, body);

        let error = run(&dir.0).unwrap_err();
        assert!(error.contains("corrupt") && error.contains("Nothing has been changed"), "{error}");
        assert_eq!(fs::read_to_string(dir.0.join(V1_FILE)).unwrap(), body);
        let entries: Vec<_> = fs::read_dir(&dir.0).unwrap().collect();
        assert_eq!(entries.len(), 1, "no conversations/, index or backup was created");

        // And the store still refuses the folder rather than starting empty.
        assert!(Store::open(&dir.0).is_err());
    }

    #[test]
    fn a_file_of_the_wrong_shape_aborts_and_is_never_touched() {
        let dir = TempDir::new();
        write_v1(&dir, r#"{ "conversations": [] }"#);
        assert!(run(&dir.0).is_err());
        write_v1(&dir, r#"[1, 2]"#);
        assert!(run(&dir.0).unwrap_err().contains("isn't a conversation"));
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn an_empty_file_upgrades_to_an_empty_store() {
        let dir = TempDir::new();
        write_v1(&dir, "");
        let report = run(&dir.0).unwrap().unwrap();
        assert_eq!((report.conversations, report.nodes), (0, 0));
        assert!(dir.0.join("backup/conversations.v1.json").exists());
        assert!(Store::open(&dir.0).unwrap().list().unwrap().conversations.is_empty());
    }

    /// Stopped after writing some conversation files but before the index:
    /// the next run writes the same files and finishes.
    #[test]
    fn an_interrupted_run_finishes_next_time() {
        let dir = TempDir::new();
        write_v1(&dir, &v1_fixture().to_string());
        let store = Store::open_unchecked(&dir.0).unwrap();
        let mut first = migrate_v1(v1_fixture().as_array().unwrap().clone(), mtime_of(&dir)).unwrap().remove(0);
        store.write_file(&mut first).unwrap();

        let report = run(&dir.0).unwrap().unwrap();
        assert_eq!(report.conversations, 2);
        assert_eq!(Store::open(&dir.0).unwrap().list().unwrap().conversations.len(), 2);
    }

    fn mtime_of(dir: &TempDir) -> u64 {
        fs::metadata(dir.0.join(V1_FILE))
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }

    #[test]
    fn a_different_file_in_the_way_is_never_overwritten() {
        let dir = TempDir::new();
        write_v1(&dir, &v1_fixture().to_string());
        fs::create_dir_all(dir.0.join("conversations")).unwrap();
        let theirs = r#"{ "id": 1, "title": "someone else's", "nodes": [] }"#;
        fs::write(dir.0.join("conversations/1.json"), theirs).unwrap();

        let error = run(&dir.0).unwrap_err();
        assert!(error.contains("conversations/1.json already exists"), "{error}");
        assert_eq!(fs::read_to_string(dir.0.join("conversations/1.json")).unwrap(), theirs);
        assert!(dir.0.join(V1_FILE).exists());
        assert!(!dir.0.join("index.json").exists());
    }

    #[test]
    fn an_earlier_backup_is_never_replaced() {
        let dir = TempDir::new();
        fs::create_dir_all(dir.0.join("backup")).unwrap();
        fs::write(dir.0.join("backup/conversations.v1.json"), "earlier").unwrap();
        write_v1(&dir, "[]");

        let report = run(&dir.0).unwrap().unwrap();
        assert_eq!(report.backup.unwrap(), dir.0.join("backup/conversations.v1.2.json"));
        assert_eq!(fs::read_to_string(dir.0.join("backup/conversations.v1.json")).unwrap(), "earlier");
    }

    /// Checks a real version 1 file: run with
    /// `OPENYOKE_V1_FILE=/path/to/conversations.json cargo test -- --ignored real_v1_file`.
    /// The file is copied first and never modified.
    #[test]
    #[ignore]
    fn real_v1_file() {
        let source = std::env::var("OPENYOKE_V1_FILE").expect("set OPENYOKE_V1_FILE");
        let original = fs::read_to_string(&source).unwrap();
        let before: Vec<Value> = serde_json::from_str(&original).unwrap();

        let dir = TempDir::new();
        write_v1(&dir, &original);
        let report = run(&dir.0).unwrap().unwrap();
        assert_eq!(fs::read_to_string(report.backup.as_ref().unwrap()).unwrap(), original);

        let store = Store::open(&dir.0).unwrap();
        let listing = store.list().unwrap();
        assert!(listing.unreadable.is_empty());
        assert_eq!(listing.conversations.len(), before.len());

        let mut nodes_checked = 0;
        for old in &before {
            // A real file has unique ids, so each one is kept and can be looked up.
            let id = old["id"].as_u64().expect("every conversation has an id");
            let new = store.get(id).unwrap();
            assert_eq!(old["title"].as_str().filter(|t| !t.trim().is_empty()).unwrap_or(DEFAULT_TITLE), new.meta.title);
            let old_nodes = old.get("nodes").and_then(Value::as_array).cloned().unwrap_or_default();
            assert_eq!(old_nodes.len(), new.nodes.len(), "conversation {id}");
            for (o, n) in old_nodes.iter().zip(&new.nodes) {
                assert_eq!(o["id"].as_u64(), Some(n.id));
                assert_eq!(o["parentId"].as_u64(), n.parent_id);
                assert_eq!(o["question"].as_str().unwrap_or(""), n.question);
                assert_eq!(o["answer"].as_str().unwrap_or(""), n.answer);
                assert_eq!(o["model"].as_str().unwrap_or(""), n.model);
                assert_eq!((o["x"].as_f64().unwrap_or(0.0), o["y"].as_f64().unwrap_or(0.0)), (n.x, n.y));
                assert_eq!(o.get("truncated").is_some_and(|t| !t.is_null()), matches!(n.status, NodeStatus::Truncated { .. }));
                nodes_checked += 1;
            }
        }
        eprintln!("checked {} conversations and {nodes_checked} nodes", before.len());
    }
}
