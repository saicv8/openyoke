//! Conversations on disk, storage format 2: one file per conversation plus an
//! index.
//!
//! ```text
//! <storage>/index.json                  { "version": 2, "conversations": [meta, …] }
//! <storage>/conversations/<id>.json     { "version": 2, …meta, "nodes": [node, …] }
//! ```
//!
//! The conversation files are the source of truth. The index only lets the
//! sidebar list conversations without opening every file, and it is rebuilt
//! from the files whenever it is missing, unreadable, or lists a different set
//! of conversations than the folder holds.
//!
//! A conversation file that can't be read is reported, never rewritten, and its
//! id is never handed to a new conversation.
//!
//! Nothing here locks. Callers hold the app's `WriteLock` around every
//! read-modify-write, as they did for the version 1 file.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{Conversation, ConversationMeta, TitleSource, FORMAT_VERSION};
use crate::storage::write_atomic;

/// The version 1 file. `migrate.rs` converts it when the folder is opened.
pub const V1_FILE: &str = "conversations.json";
pub const INDEX_FILE: &str = "index.json";
const CONVERSATIONS_DIR: &str = "conversations";

#[derive(Serialize, Deserialize, Default)]
struct Index {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    conversations: Vec<ConversationMeta>,
}

/// What the sidebar gets: every conversation that could be read, and a note
/// for each file that couldn't.
#[derive(Serialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub conversations: Vec<ConversationMeta>,
    pub unreadable: Vec<Unreadable>,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Unreadable {
    pub id: u64,
    pub error: String,
}

pub struct Store {
    root: PathBuf,
}

impl Store {
    /// Open the store in the user's storage folder, creating the
    /// `conversations/` folder if this is a fresh one.
    ///
    /// A folder whose version 1 file hasn't been converted yet is refused, so
    /// nothing starts an empty store next to it. The conversion runs when the
    /// app checks the folder at startup (`get_storage_status`).
    pub fn open(root: &Path) -> Result<Store, String> {
        if needs_migration(root) {
            return Err(format!(
                "This storage folder's {V1_FILE} is from an older version of OpenYoke and hasn't \
                 been converted yet, so it was left alone. Restart OpenYoke to convert it."
            ));
        }
        Store::open_unchecked(root)
    }

    /// [`Store::open`] without the version 1 check, for the migration that
    /// clears it.
    pub fn open_unchecked(root: &Path) -> Result<Store, String> {
        fs::create_dir_all(root.join(CONVERSATIONS_DIR)).map_err(|e| e.to_string())?;
        Ok(Store { root: root.to_path_buf() })
    }

    fn index_path(&self) -> PathBuf {
        self.root.join(INDEX_FILE)
    }

    fn conversation_path(&self, id: u64) -> PathBuf {
        self.root.join(CONVERSATIONS_DIR).join(format!("{id}.json"))
    }

    /// Ids of every conversation file in the folder, readable or not. Anything
    /// that isn't `<number>.json` (a temp file, a note the user left) is
    /// ignored.
    fn file_ids(&self) -> Result<BTreeSet<u64>, String> {
        let entries = fs::read_dir(self.root.join(CONVERSATIONS_DIR)).map_err(|e| e.to_string())?;
        let mut ids = BTreeSet::new();
        for entry in entries {
            let name = entry.map_err(|e| e.to_string())?.file_name();
            let id = name
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .filter(|stem| !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|stem| stem.parse::<u64>().ok());
            if let Some(id) = id {
                ids.insert(id);
            }
        }
        Ok(ids)
    }

    /// The index, or None if it's missing or can't be used.
    fn read_index(&self) -> Option<Index> {
        let text = match fs::read_to_string(self.index_path()) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return None,
            Err(e) => {
                eprintln!("storage: can't read {INDEX_FILE} ({e}); rebuilding it");
                return None;
            }
        };
        match serde_json::from_str::<Index>(&text) {
            Ok(index) if index.version <= FORMAT_VERSION => Some(index),
            Ok(index) => {
                eprintln!("storage: {INDEX_FILE} is format {}, newer than this build; rebuilding it", index.version);
                None
            }
            Err(e) => {
                eprintln!("storage: {INDEX_FILE} is corrupt ({e}); rebuilding it");
                None
            }
        }
    }

    pub fn write_index(&self, mut conversations: Vec<ConversationMeta>) -> Result<(), String> {
        conversations.sort_by_key(|meta| meta.id);
        let index = Index { version: FORMAT_VERSION, conversations };
        let body = serde_json::to_string_pretty(&index).map_err(|e| e.to_string())?;
        write_atomic(&self.index_path(), &body)
    }

    /// Read every conversation file and write a fresh index from them.
    fn rebuild_index(&self, ids: &BTreeSet<u64>) -> Result<Listing, String> {
        let mut listing = Listing::default();
        for &id in ids {
            match self.get(id) {
                Ok(conversation) => listing.conversations.push(conversation.meta),
                Err(error) => listing.unreadable.push(Unreadable { id, error }),
            }
        }
        self.write_index(listing.conversations.clone())?;
        Ok(listing)
    }

    /// Every conversation's metadata, sorted by id, plus the files that
    /// couldn't be read.
    pub fn list(&self) -> Result<Listing, String> {
        let on_disk = self.file_ids()?;
        if let Some(index) = self.read_index() {
            let indexed: BTreeSet<u64> = index.conversations.iter().map(|meta| meta.id).collect();
            if indexed == on_disk {
                let mut conversations = index.conversations;
                conversations.sort_by_key(|meta| meta.id);
                return Ok(Listing { conversations, unreadable: Vec::new() });
            }
        }
        // A file the index doesn't know, or an entry with no file: the index
        // is stale (an interrupted write, or a file added or removed by
        // hand). An unreadable file is never indexed, so while one is in the
        // folder this re-reads every file on each listing. That's the price
        // of reporting it rather than hiding it.
        self.rebuild_index(&on_disk)
    }

    pub fn get(&self, id: u64) -> Result<Conversation, String> {
        let file = format!("{CONVERSATIONS_DIR}/{id}.json");
        let text = match fs::read_to_string(self.conversation_path(id)) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(format!("Conversation {id} not found")),
            Err(e) => return Err(format!("Can't read {file}: {e}")),
        };
        // A parse error must stop the caller: a mutating command that went on
        // with an empty conversation would overwrite the user's file.
        let mut conversation: Conversation =
            serde_json::from_str(&text).map_err(|e| format!("{file} is corrupt: {e}"))?;
        if conversation.version > FORMAT_VERSION {
            return Err(format!(
                "{file} was written by a newer version of OpenYoke (storage format {}). This build \
                 reads format {FORMAT_VERSION}, and saving it would lose what the newer version added.",
                conversation.version
            ));
        }
        conversation.meta.id = id;
        conversation.normalize();
        Ok(conversation)
    }

    /// Every conversation that can be read, one at a time. The ones that can't
    /// are left out: `list` reports those.
    pub fn read_all(&self) -> Result<impl Iterator<Item = Conversation> + '_, String> {
        Ok(self.file_ids()?.into_iter().filter_map(|id| self.get(id).ok()))
    }

    pub fn exists(&self, id: u64) -> bool {
        self.conversation_path(id).exists()
    }

    /// Write a conversation's file and nothing else.
    pub fn write_file(&self, conversation: &mut Conversation) -> Result<(), String> {
        conversation.version = FORMAT_VERSION;
        conversation.normalize();
        let body = serde_json::to_string_pretty(conversation).map_err(|e| e.to_string())?;
        write_atomic(&self.conversation_path(conversation.meta.id), &body)
    }

    /// Write a conversation, then bring its index entry up to date. The file
    /// goes first: if the index write is lost, the next listing notices and
    /// rebuilds it from the files.
    pub fn save(&self, conversation: &mut Conversation) -> Result<(), String> {
        self.write_file(conversation)?;

        match self.read_index() {
            Some(index) => {
                let meta = &conversation.meta;
                if index.conversations.iter().any(|entry| entry == meta) {
                    return Ok(()); // e.g. a node was moved: nothing the index shows changed
                }
                let mut conversations: Vec<ConversationMeta> =
                    index.conversations.into_iter().filter(|entry| entry.id != meta.id).collect();
                conversations.push(meta.clone());
                self.write_index(conversations)
            }
            None => self.rebuild_index(&self.file_ids()?).map(|_| ()),
        }
    }

    /// Start a new, empty conversation. Its id is one past the highest id in
    /// use, counting unreadable files and index entries, so it can't land on
    /// top of a conversation that exists.
    pub fn create(&self, title: &str, now: u64) -> Result<Conversation, String> {
        let mut highest = self.file_ids()?.last().copied().unwrap_or(0);
        if let Some(index) = self.read_index() {
            highest = index.conversations.iter().map(|meta| meta.id).fold(highest, u64::max);
        }
        let mut conversation = Conversation::new(ConversationMeta {
            id: highest + 1,
            title: title.to_string(),
            title_source: TitleSource::Auto,
            created_at: now,
            updated_at: now,
            ..Default::default()
        });
        self.save(&mut conversation)?;
        Ok(conversation)
    }

    pub fn delete(&self, id: u64) -> Result<(), String> {
        match fs::remove_file(self.conversation_path(id)) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(format!("Conversation {id} not found")),
            Err(e) => return Err(e.to_string()),
        }
        match self.read_index() {
            Some(index) => self.write_index(index.conversations.into_iter().filter(|meta| meta.id != id).collect()),
            None => self.rebuild_index(&self.file_ids()?).map(|_| ()),
        }
    }
}

/// True while the folder holds a version 1 file and no index: the state the
/// migration starts from. Once the index exists the folder is version 2, and a
/// `conversations.json` beside it (a backup restored by hand, say) is ignored.
pub fn needs_migration(root: &Path) -> bool {
    root.join(V1_FILE).exists() && !root.join(INDEX_FILE).exists()
}

#[cfg(test)]
pub mod test_support {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A fresh, empty folder under the system temp dir, removed on drop.
    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new() -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("openyoke-test-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::TempDir;
    use super::*;
    use crate::model::Node;

    fn store() -> (TempDir, Store) {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        (dir, store)
    }

    fn ids(listing: &Listing) -> Vec<u64> {
        listing.conversations.iter().map(|meta| meta.id).collect()
    }

    #[test]
    fn creates_lists_gets_and_deletes() {
        let (dir, store) = store();
        assert_eq!(store.list().unwrap(), Listing::default());

        let first = store.create("First", 100).unwrap();
        let second = store.create("Second", 200).unwrap();
        assert_eq!((first.meta.id, second.meta.id), (1, 2));
        assert!(dir.0.join("conversations/1.json").is_file());
        assert!(dir.0.join("index.json").is_file());

        let listing = store.list().unwrap();
        assert_eq!(ids(&listing), vec![1, 2]);
        assert_eq!(listing.conversations[1].title, "Second");
        assert_eq!(listing.conversations[1].created_at, 200);
        assert_eq!(store.get(2).unwrap(), second);

        store.delete(1).unwrap();
        assert_eq!(ids(&store.list().unwrap()), vec![2]);
        assert!(store.get(1).unwrap_err().contains("not found"));
        assert!(store.delete(1).unwrap_err().contains("not found"));
    }

    #[test]
    fn saving_nodes_keeps_them_in_the_conversation_file_only() {
        let (dir, store) = store();
        let mut conversation = store.create("t", 1).unwrap();
        conversation.nodes.push(Node { id: 1, question: "q".into(), answer: "a".into(), ..Default::default() });
        store.save(&mut conversation).unwrap();

        let back = store.get(conversation.meta.id).unwrap();
        assert_eq!(back.nodes.len(), 1);
        assert_eq!(back.nodes[0].answer, "a");
        let index = fs::read_to_string(dir.0.join("index.json")).unwrap();
        assert!(!index.contains("nodes"), "the index holds metadata only");
    }

    /// What storage v2 is for: a streaming reply saves the conversation every
    /// 1.5 s, so a big one must read and write in a small part of that. Timed,
    /// so not run by default, where a busy machine could fail it:
    /// `cargo test --release thousand -- --ignored --nocapture`
    #[test]
    #[ignore = "timing: run with --release"]
    fn a_thousand_node_conversation_saves_quickly() {
        let (dir, store) = store();
        let mut conversation = store.create("Big", 1).unwrap();
        conversation.nodes = (1..=1000)
            .map(|id| Node {
                id,
                parent_id: (id > 1).then_some(id / 2).filter(|&parent| parent > 0),
                question: format!("Question {id}"),
                answer: "A sentence of an answer, \"quoted\".\n".repeat(60),
                ..Default::default()
            })
            .collect();
        store.save(&mut conversation).unwrap();

        let rounds = 20;
        let started = std::time::Instant::now();
        for _ in 0..rounds {
            let mut back = store.get(conversation.meta.id).unwrap();
            assert_eq!(back.nodes.len(), 1000);
            store.save(&mut back).unwrap();
        }
        let each = started.elapsed() / rounds;
        let size = fs::metadata(dir.0.join("conversations/1.json")).unwrap().len();
        println!("1,000 nodes, {} KB: {each:?} to read and save", size / 1024);
        assert!(each < std::time::Duration::from_millis(150), "took {each:?}");
    }

    #[test]
    fn the_index_follows_metadata_changes() {
        let (_dir, store) = store();
        let mut conversation = store.create("Old", 1).unwrap();
        conversation.meta.title = "New".into();
        conversation.meta.starred = true;
        store.save(&mut conversation).unwrap();
        let listing = store.list().unwrap();
        assert_eq!(listing.conversations[0].title, "New");
        assert!(listing.conversations[0].starred);
    }

    #[test]
    fn a_missing_index_is_rebuilt_from_the_files() {
        let (dir, store) = store();
        store.create("a", 1).unwrap();
        store.create("b", 2).unwrap();
        fs::remove_file(dir.0.join("index.json")).unwrap();

        let listing = store.list().unwrap();
        assert_eq!(ids(&listing), vec![1, 2]);
        assert_eq!(listing.conversations[1].title, "b");
        assert!(dir.0.join("index.json").is_file(), "the rebuilt index is written back");
    }

    #[test]
    fn a_corrupt_index_is_rebuilt_from_the_files() {
        let (dir, store) = store();
        store.create("a", 1).unwrap();
        fs::write(dir.0.join("index.json"), "{ not json").unwrap();
        assert_eq!(ids(&store.list().unwrap()), vec![1]);
    }

    /// An interrupted write, or a file copied in or deleted by hand.
    #[test]
    fn a_stale_index_is_rebuilt_from_the_files() {
        let (dir, store) = store();
        store.create("a", 1).unwrap();
        store.create("b", 2).unwrap();
        fs::copy(dir.0.join("conversations/2.json"), dir.0.join("conversations/7.json")).unwrap();
        fs::remove_file(dir.0.join("conversations/1.json")).unwrap();
        assert_eq!(ids(&store.list().unwrap()), vec![2, 7]);
    }

    #[test]
    fn an_unreadable_conversation_is_reported_and_never_overwritten() {
        let (dir, store) = store();
        store.create("good", 1).unwrap();
        let broken = dir.0.join("conversations/5.json");
        fs::write(&broken, "{ \"nodes\": [ truncated").unwrap();

        let listing = store.list().unwrap();
        assert_eq!(ids(&listing), vec![1]);
        assert_eq!(listing.unreadable.len(), 1);
        assert_eq!(listing.unreadable[0].id, 5);
        assert!(listing.unreadable[0].error.contains("conversations/5.json is corrupt"));
        assert!(store.get(5).unwrap_err().contains("corrupt"));

        // The next conversation goes past it rather than reusing its id.
        assert_eq!(store.create("next", 2).unwrap().meta.id, 6);
        assert_eq!(fs::read_to_string(&broken).unwrap(), "{ \"nodes\": [ truncated");
    }

    #[test]
    fn a_conversation_from_a_newer_format_is_refused() {
        let (dir, store) = store();
        fs::write(dir.0.join("conversations/1.json"), r#"{ "version": 3, "id": 1, "nodes": [] }"#).unwrap();
        let error = store.get(1).unwrap_err();
        assert!(error.contains("newer version"), "{error}");
        assert_eq!(store.list().unwrap().unreadable.len(), 1);
    }

    #[test]
    fn the_file_name_decides_a_conversations_id() {
        let (dir, store) = store();
        fs::write(dir.0.join("conversations/4.json"), r#"{ "id": 99, "title": "copied", "nodes": [] }"#).unwrap();
        assert_eq!(store.get(4).unwrap().meta.id, 4);
        assert_eq!(ids(&store.list().unwrap()), vec![4]);
    }

    #[test]
    fn stray_files_are_ignored() {
        let (dir, store) = store();
        store.create("a", 1).unwrap();
        for name in ["notes.txt", "1.tmp", ".json", "x1.json", "-1.json"] {
            fs::write(dir.0.join("conversations").join(name), "junk").unwrap();
        }
        let listing = store.list().unwrap();
        assert_eq!(ids(&listing), vec![1]);
        assert!(listing.unreadable.is_empty());
    }

    #[test]
    fn ids_are_never_reused_while_the_index_remembers_them() {
        let (dir, store) = store();
        store.create("a", 1).unwrap();
        store.create("b", 2).unwrap();
        // The file is gone but the index still names it (a crash between the
        // two writes of a delete): the next id must still skip it.
        fs::remove_file(dir.0.join("conversations/2.json")).unwrap();
        assert_eq!(store.create("c", 3).unwrap().meta.id, 3);
    }

    #[test]
    fn writes_leave_no_temp_files_behind() {
        let (dir, store) = store();
        let mut conversation = store.create("a", 1).unwrap();
        store.save(&mut conversation).unwrap();
        for folder in [dir.0.clone(), dir.0.join("conversations")] {
            for entry in fs::read_dir(folder).unwrap() {
                let name = entry.unwrap().file_name().to_string_lossy().to_string();
                assert!(!name.ends_with(".tmp"), "left behind {name}");
            }
        }
    }

    #[test]
    fn a_version_1_folder_is_left_alone() {
        let dir = TempDir::new();
        let v1 = r#"[{ "id": 1, "title": "old", "nodes": [] }]"#;
        fs::write(dir.0.join("conversations.json"), v1).unwrap();

        let error = Store::open(&dir.0).err().unwrap();
        assert!(error.contains("hasn't been converted yet"), "{error}");
        assert_eq!(fs::read_to_string(dir.0.join("conversations.json")).unwrap(), v1);
        assert!(!dir.0.join("conversations").exists());
        assert!(!dir.0.join("index.json").exists());
    }

    /// Once a folder has an index, a leftover v1 file (a backup restored by
    /// hand, say) doesn't block it.
    #[test]
    fn a_version_2_folder_opens_even_with_a_v1_file_beside_it() {
        let (dir, store) = store();
        store.create("a", 1).unwrap();
        fs::write(dir.0.join("conversations.json"), "[]").unwrap();
        assert_eq!(ids(&Store::open(&dir.0).unwrap().list().unwrap()), vec![1]);
    }
}
