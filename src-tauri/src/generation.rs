//! Running a generation: from the question to a saved answer.
//!
//! A node is saved the moment it's asked, as `Streaming`, so the question is
//! never lost. The reply is saved onto it as it arrives, at most every
//! [`FLUSH_EVERY`], and once more when it ends, as `Complete`, `Truncated`,
//! `Stopped` or `Failed`. A reply that fails before any text arrives still
//! leaves its node, marked `Failed` with the reason, so it can be retried.
//!
//! If the app quits mid-reply, the node is left `Streaming` with the text
//! saved so far. [`recover`] marks such nodes `Interrupted` when their
//! conversation is next opened.
//!
//! The window watches over a channel of [`UiEvent`]s. If the window goes away
//! (it was reloaded or closed), the reply carries on and is saved all the
//! same.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::model::{Citation, Conversation, Node, NodeOptions, NodeStatus, Part, Usage};
use crate::providers::{ChatRequest, Provider};
use crate::store::Store;
use crate::stream::{Ending, StreamEvent};
use crate::{lock, tree, WriteLock};

/// How often a streaming reply is saved. A quit loses at most this much of it.
pub const FLUSH_EVERY: Duration = Duration::from_millis(1500);

/// What the window hears about a generation, in order: `started`, then any
/// number of `textDelta` and `usage`, then `finished` or `failed`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(
    tag = "event",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UiEvent {
    /// The node was saved, as `Streaming`.
    Started { node: Node },
    /// A piece of the answer.
    TextDelta { text: String },
    /// Token counts so far.
    Usage { usage: Usage },
    /// The reply ended and was saved: complete, cut off or stopped.
    Finished { node: Node },
    /// The reply failed and was saved as `Failed`. `error` is the reason.
    Failed { node: Node, error: String },
}

/// Where a generation's events go. An error means the window has gone away.
pub type Ui<'a> = dyn Fn(UiEvent) -> Result<(), String> + Send + Sync + 'a;

/// What to ask, and where to put the answer. The window sends it as
/// `send_message`'s `request`, with camelCase keys.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Job {
    /// Chosen by the window, so it can name the generation before it starts.
    pub generation_id: String,
    pub conversation_id: u64,
    /// None asks the first question of a new thread.
    #[serde(default)]
    pub parent_id: Option<u64>,
    #[serde(default)]
    pub question: String,
    /// `provider:id`.
    pub model: String,
    #[serde(default)]
    pub options: NodeOptions,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    /// Ask this node's question again, in place: it keeps its id, parent,
    /// question and position, and takes this job's model and options. Only a
    /// node that failed, was stopped or was interrupted, and has nothing
    /// under it, can be asked again this way.
    #[serde(default)]
    pub retry_of: Option<u64>,
    /// Ask beside this node: a new node under the same parent, so with the
    /// same context, and with this job's model, options and position. With
    /// no `question` it's the same question again (a retry); with one, it's
    /// the question edited. The original is left as it is.
    #[serde(default)]
    pub sibling_of: Option<u64>,
}

/// The generations running now, by id, so each can be stopped and so a node
/// that is still being written isn't mistaken for one a quit left behind.
#[derive(Default)]
pub struct GenerationRegistry {
    running: Mutex<HashMap<String, Running>>,
}

struct Running {
    cancel: CancellationToken,
    conversation_id: u64,
    node_id: u64,
}

impl GenerationRegistry {
    fn register(
        &self,
        generation_id: &str,
        conversation_id: u64,
        node_id: u64,
    ) -> Result<Registration<'_>, String> {
        let mut running = self
            .running
            .lock()
            .map_err(|_| "generation registry poisoned".to_string())?;
        if running.contains_key(generation_id) {
            return Err(format!("Generation {generation_id} is already running"));
        }
        let cancel = CancellationToken::new();
        running.insert(
            generation_id.to_string(),
            Running {
                cancel: cancel.clone(),
                conversation_id,
                node_id,
            },
        );
        Ok(Registration {
            registry: self,
            generation_id: generation_id.to_string(),
            cancel,
        })
    }

    /// Whether a generation running now is writing this node.
    pub fn is_running(&self, conversation_id: u64, node_id: u64) -> bool {
        self.running.lock().is_ok_and(|running| {
            running
                .values()
                .any(|r| r.conversation_id == conversation_id && r.node_id == node_id)
        })
    }

    /// Stop a running generation. False if there's none by that id (it
    /// finished, or hasn't started yet).
    pub fn cancel(&self, generation_id: &str) -> bool {
        match self.running.lock() {
            Ok(running) => running
                .get(generation_id)
                .map(|r| r.cancel.cancel())
                .is_some(),
            Err(_) => false,
        }
    }
}

/// A generation's place in the registry, given up when it's dropped: when the
/// generation ends, or when its task is dropped part-way.
struct Registration<'r> {
    registry: &'r GenerationRegistry,
    generation_id: String,
    cancel: CancellationToken,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        if let Ok(mut running) = self.registry.running.lock() {
            running.remove(&self.generation_id);
        }
    }
}

/// What a generation needs from the app.
pub struct Runner<'a> {
    /// The storage folder.
    pub root: &'a Path,
    pub write_lock: &'a WriteLock,
    pub registry: &'a GenerationRegistry,
    pub ui: &'a Ui<'a>,
    /// [`FLUSH_EVERY`], except in tests.
    pub flush_every: Duration,
}

impl<'a> Runner<'a> {
    /// Save the job's node as `Streaming` and tell the window. An error here
    /// means nothing was saved: the request itself was wrong, or the
    /// conversation couldn't be written.
    pub fn start(&self, job: &Job, now: u64) -> Result<Generation<'a>, String> {
        if job.model.trim().is_empty() {
            return Err("No model selected. Pick or download a model first.".to_string());
        }
        if job.retry_of.is_some() && job.sibling_of.is_some() {
            return Err(
                "A question is asked again either in place or beside itself, not both.".to_string(),
            );
        }
        let asked_before = job.retry_of.is_some() || job.sibling_of.is_some();
        if !asked_before && job.question.trim().is_empty() {
            return Err("Type a question first.".to_string());
        }

        let guard = lock(self.write_lock)?;
        let store = Store::open(self.root)?;
        let mut conversation = store.get(job.conversation_id)?;
        let conversation_id = job.conversation_id;
        recover(&mut conversation, |id| {
            self.registry.is_running(conversation_id, id)
        });

        let model_before = conversation.meta.model.clone();
        let node = match (job.retry_of, job.sibling_of) {
            (Some(id), _) => ask_again(&mut conversation, id, job, now)?,
            (None, Some(id)) => ask_beside(&mut conversation, id, job, now)?,
            (None, None) => ask(&mut conversation, job, now)?,
        };
        // The conversation's model is the one its composer asks with. A
        // retry may use another model for that one answer, and leaves the
        // conversation's model as it was.
        if job.retry_of.is_some() || (job.sibling_of.is_some() && job.question.trim().is_empty()) {
            conversation.meta.model = model_before;
        }
        let path: Vec<Node> = tree::ancestor_path(&conversation.nodes, node.parent_id)
            .into_iter()
            .cloned()
            .collect();
        // Registered before it's saved, under the lock, so nothing can read
        // the new node as one a quit left behind.
        let registration = self
            .registry
            .register(&job.generation_id, conversation_id, node.id)?;
        store.save(&mut conversation)?;
        drop(guard);

        let mut generation = Generation {
            root: self.root,
            write_lock: self.write_lock,
            ui: self.ui,
            flush_every: self.flush_every,
            conversation_id,
            node_id: node.id,
            question: node.question.clone(),
            path,
            text: String::new(),
            usage: None,
            citations: Vec::new(),
            last_flush: Instant::now(),
            detached: false,
            registration,
        };
        generation.tell(UiEvent::Started { node });
        Ok(generation)
    }
}

/// A generation whose node is saved and which is waiting for, or receiving,
/// its reply.
pub struct Generation<'a> {
    root: &'a Path,
    write_lock: &'a WriteLock,
    ui: &'a Ui<'a>,
    flush_every: Duration,
    conversation_id: u64,
    node_id: u64,
    question: String,
    /// The ancestors whose questions and answers the model is shown.
    path: Vec<Node>,
    text: String,
    usage: Option<Usage>,
    citations: Vec<Citation>,
    last_flush: Instant,
    /// The window stopped listening. The reply carries on regardless.
    detached: bool,
    registration: Registration<'a>,
}

impl Generation<'_> {
    /// The question being asked.
    pub fn question(&self) -> &str {
        &self.question
    }

    /// The nodes from the thread's root down to this one's parent: what the
    /// model is shown before the question.
    pub fn path(&self) -> Vec<&Node> {
        self.path.iter().collect()
    }

    /// Cancelled when the generation should stop.
    pub fn cancel_token(&self) -> &CancellationToken {
        &self.registration.cancel
    }

    /// The web sources the model is about to be shown, kept with the answer.
    pub fn set_citations(&mut self, citations: Vec<Citation>) {
        self.citations = citations;
    }

    /// Stream the reply from `provider`, passing it to the window and saving
    /// it as it comes.
    pub async fn stream(
        &mut self,
        provider: &dyn Provider,
        request: &ChatRequest,
    ) -> Result<Ending, String> {
        let cancel = self.registration.cancel.clone();
        let mut sink = |event: StreamEvent| self.receive(event);
        provider.stream(request, &mut sink, &cancel).await
    }

    fn receive(&mut self, event: StreamEvent) {
        match event {
            StreamEvent::TextDelta(text) => {
                self.text.push_str(&text);
                self.tell(UiEvent::TextDelta { text });
            }
            StreamEvent::Usage(report) => {
                let usage = self.usage.get_or_insert_with(Usage::default);
                usage.input_tokens = report.input_tokens.or(usage.input_tokens);
                usage.output_tokens = report.output_tokens.or(usage.output_tokens);
                let usage = usage.clone();
                self.tell(UiEvent::Usage { usage });
            }
            // Thinking and tools aren't kept yet; they come with v0.3 and v0.4.
            _ => {}
        }
        if self.last_flush.elapsed() >= self.flush_every {
            self.flush();
        }
    }

    /// Save the reply so far. If its node has been deleted, stop: there's
    /// nowhere left to put the answer.
    fn flush(&mut self) {
        self.last_flush = Instant::now();
        match self.save(NodeStatus::Streaming) {
            Ok(Some(_)) => {}
            Ok(None) => self.registration.cancel.cancel(),
            Err(e) => {
                eprintln!("generation: couldn't save the reply so far ({e}); trying again later")
            }
        }
    }

    /// End the generation: save how it ended and tell the window. `outcome`
    /// is what streaming returned, or why it never got that far.
    pub fn finish(mut self, outcome: Result<Ending, String>) -> Result<Node, String> {
        let status = status_for(&self.text, outcome);
        let node = match self.save(status) {
            Ok(Some(node)) => node,
            Ok(None) => {
                return Err("The question was deleted before its answer finished.".to_string())
            }
            Err(e) => return Err(format!("Couldn't save the answer: {e}")),
        };
        match &node.status {
            NodeStatus::Failed { error } => {
                let error = error.clone();
                self.tell(UiEvent::Failed {
                    node: node.clone(),
                    error,
                });
            }
            _ => self.tell(UiEvent::Finished { node: node.clone() }),
        }
        Ok(node)
    }

    /// Write the reply onto the saved node, leaving everything else about it
    /// (where it was dragged, say) as it is on disk. None if the node, or
    /// its conversation, is gone.
    fn save(&self, status: NodeStatus) -> Result<Option<Node>, String> {
        let _guard = lock(self.write_lock)?;
        let store = Store::open(self.root)?;
        if !store.exists(self.conversation_id) {
            return Ok(None);
        }
        let mut conversation = store.get(self.conversation_id)?;
        let Some(node) = conversation.nodes.iter_mut().find(|n| n.id == self.node_id) else {
            return Ok(None);
        };
        node.parts = if self.text.is_empty() {
            Vec::new()
        } else {
            vec![Part::Text {
                text: self.text.clone(),
            }]
        };
        node.status = status;
        node.usage = self.usage.clone();
        node.citations = self.citations.clone();
        node.normalize();
        let node = node.clone();
        store.save(&mut conversation)?;
        Ok(Some(node))
    }

    /// Tell the window, unless it has gone away.
    fn tell(&mut self, event: UiEvent) {
        if !self.detached && (self.ui)(event).is_err() {
            self.detached = true;
        }
    }
}

/// Run `work` unless the generation is stopped first. Stopping drops `work`
/// wherever it has got to: a web search, the request, or the stream, whose
/// connection closes, which tells the provider to stop generating.
pub async fn stoppable<F>(cancel: &CancellationToken, work: F) -> Result<Ending, String>
where
    F: std::future::Future<Output = Result<Ending, String>>,
{
    tokio::select! {
        biased;
        () = cancel.cancelled() => Ok(Ending::Cancelled),
        outcome = work => outcome,
    }
}

/// How a reply ended, as a node's status. Text that arrived is always kept:
/// a reply that breaks off after some of it is `Truncated`, not `Failed`.
fn status_for(text: &str, outcome: Result<Ending, String>) -> NodeStatus {
    let has_text = !text.trim().is_empty();
    match outcome {
        Ok(Ending::Done(reason)) => match reason.cutoff() {
            None => NodeStatus::Complete,
            Some(reason) if has_text => NodeStatus::Truncated { reason },
            Some(reason) => NodeStatus::Failed {
                error: format!("The reply was cut off before any text arrived — {reason}."),
            },
        },
        Ok(Ending::Cancelled) => NodeStatus::Stopped,
        Ok(Ending::Broken(reason)) | Err(reason) if has_text => NodeStatus::Truncated { reason },
        Ok(Ending::Broken(error)) | Err(error) => NodeStatus::Failed { error },
    }
}

/// Add the job's question to the conversation as a new `Streaming` node.
fn ask(conversation: &mut Conversation, job: &Job, now: u64) -> Result<Node, String> {
    if let Some(parent_id) = job.parent_id {
        let parent = tree::find_node(&conversation.nodes, parent_id)
            .ok_or_else(|| format!("Parent node {parent_id} not found"))?;
        match parent.status {
            NodeStatus::Streaming => {
                return Err(
                    "That answer is still being written. Wait for it to finish, then ask."
                        .to_string(),
                )
            }
            NodeStatus::Failed { .. } => {
                return Err(
                    "That question failed, so there's no answer to follow on from. Retry it first."
                        .to_string(),
                )
            }
            _ => {}
        }
    }
    let node = Node {
        id: tree::next_node_id(&conversation.nodes),
        parent_id: job.parent_id,
        created_at: now,
        model: job.model.clone(),
        question: job.question.clone(),
        status: NodeStatus::Streaming,
        options: job.options.clone(),
        x: job.x,
        y: job.y,
        ..Default::default()
    };
    add_node(conversation, node.clone());
    Ok(node)
}

/// Ask beside node `id`: a new `Streaming` node under the same parent, so the
/// model sees exactly what it saw the first time. The question is the job's
/// if it has one (an edit), otherwise the original's (a retry).
fn ask_beside(
    conversation: &mut Conversation,
    id: u64,
    job: &Job,
    now: u64,
) -> Result<Node, String> {
    let original =
        tree::find_node(&conversation.nodes, id).ok_or_else(|| format!("Node {id} not found"))?;
    let question = if job.question.trim().is_empty() {
        original.question.clone()
    } else {
        job.question.clone()
    };
    let job = Job {
        parent_id: original.parent_id,
        question,
        ..job.clone()
    };
    ask(conversation, &job, now)
}

/// Reset node `id` to ask its question again, as `Streaming`.
fn ask_again(
    conversation: &mut Conversation,
    id: u64,
    job: &Job,
    now: u64,
) -> Result<Node, String> {
    if conversation.nodes.iter().any(|n| n.parent_id == Some(id)) {
        return Err(
            "This question has follow-ups, so it can't be asked again in place.".to_string(),
        );
    }
    let node = conversation
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .ok_or_else(|| format!("Node {id} not found"))?;
    if !matches!(
        node.status,
        NodeStatus::Failed { .. } | NodeStatus::Stopped | NodeStatus::Interrupted
    ) {
        return Err("Only a question that failed, was stopped or was interrupted can be asked again in place.".to_string());
    }
    *node = Node {
        id: node.id,
        parent_id: node.parent_id,
        created_at: now,
        model: job.model.clone(),
        question: std::mem::take(&mut node.question),
        attachments: std::mem::take(&mut node.attachments),
        status: NodeStatus::Streaming,
        options: job.options.clone(),
        x: node.x,
        y: node.y,
        collapsed: node.collapsed,
        ..Default::default()
    };
    let node = node.clone();
    let meta = &mut conversation.meta;
    meta.active_leaf = Some(node.id);
    meta.model = Some(node.model.clone());
    meta.updated_at = now;
    Ok(node)
}

/// Add a new node to a conversation: it becomes the end of the active path,
/// its model becomes the conversation's, and the conversation counts as
/// updated.
pub fn add_node(conversation: &mut Conversation, node: Node) {
    let meta = &mut conversation.meta;
    meta.active_leaf = Some(node.id);
    meta.model = Some(node.model.clone());
    meta.updated_at = node.created_at;
    conversation.nodes.push(node);
}

/// Mark the nodes a quit or crash left `Streaming` as `Interrupted`, keeping
/// whatever text was saved. `running` says which nodes a generation is still
/// writing; those are left alone. Returns whether anything changed.
pub fn recover(conversation: &mut Conversation, running: impl Fn(u64) -> bool) -> bool {
    let mut changed = false;
    for node in &mut conversation.nodes {
        if node.status == NodeStatus::Streaming && !running(node.id) {
            node.status = NodeStatus::Interrupted;
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex as StdMutex};

    use futures_util::FutureExt;

    use super::*;
    use crate::model::{ConversationMeta, Usage};
    use crate::providers::mock::{text, MockProvider, Step};
    use crate::store::test_support::TempDir;
    use crate::stream::StopReason;

    /// A storage folder with one empty conversation, id 1.
    struct World {
        dir: TempDir,
        lock: Arc<WriteLock>,
        registry: Arc<GenerationRegistry>,
        events: Arc<StdMutex<Vec<UiEvent>>>,
    }

    impl World {
        fn new() -> Self {
            let dir = TempDir::new();
            Store::open(&dir.0).unwrap().create("t", 1).unwrap();
            World {
                dir,
                lock: Arc::new(WriteLock::new(())),
                registry: Arc::default(),
                events: Arc::default(),
            }
        }

        fn store(&self) -> Store {
            Store::open(&self.dir.0).unwrap()
        }

        fn conversation(&self) -> Conversation {
            self.store().get(1).unwrap()
        }

        fn node(&self, id: u64) -> Node {
            tree::find_node(&self.conversation().nodes, id)
                .cloned()
                .unwrap()
        }

        /// Put a node in conversation 1 as though an earlier run had saved it.
        fn add(&self, node: Node) {
            let store = self.store();
            let mut conversation = store.get(1).unwrap();
            add_node(&mut conversation, node);
            store.save(&mut conversation).unwrap();
        }

        /// The kinds of the events the window was sent, in order.
        fn heard(&self) -> Vec<&'static str> {
            self.events
                .lock()
                .unwrap()
                .iter()
                .map(|event| match event {
                    UiEvent::Started { .. } => "started",
                    UiEvent::TextDelta { .. } => "textDelta",
                    UiEvent::Usage { .. } => "usage",
                    UiEvent::Finished { .. } => "finished",
                    UiEvent::Failed { .. } => "failed",
                })
                .collect()
        }

        /// Ask `job` of `provider`, saving on every event.
        async fn send(
            &self,
            job: &Job,
            provider: &dyn Provider,
            ui: &Ui<'_>,
        ) -> Result<Node, String> {
            let runner = Runner {
                root: &self.dir.0,
                write_lock: &self.lock,
                registry: &self.registry,
                ui,
                flush_every: Duration::ZERO,
            };
            let mut generation = runner.start(job, 100)?;
            let request = ChatRequest::default();
            let ending = generation.stream(provider, &request).await;
            generation.finish(ending)
        }

        /// `send`, with the window listening.
        fn ask(&self, job: &Job, provider: &dyn Provider) -> Result<Node, String> {
            let events = self.events.clone();
            let ui = move |event: UiEvent| {
                events.lock().unwrap().push(event);
                Ok(())
            };
            block_on(self.send(job, provider, &ui))
        }
    }

    /// A window that isn't listening for anything in particular.
    fn deaf(_: UiEvent) -> Result<(), String> {
        Ok(())
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn job(question: &str) -> Job {
        Job {
            generation_id: "g1".into(),
            conversation_id: 1,
            question: question.into(),
            model: "ollama:m".into(),
            x: 10.0,
            y: 20.0,
            ..Default::default()
        }
    }

    fn answers(steps: Vec<Step>) -> MockProvider {
        MockProvider::new(steps, Ok(Ending::Done(StopReason::EndTurn)))
    }

    fn failed(error: &str) -> NodeStatus {
        NodeStatus::Failed {
            error: error.into(),
        }
    }

    /// Steps that read the node off disk, as a quit at that moment would
    /// leave it, into `seen`.
    fn look(dir: &Path, seen: &Arc<StdMutex<Vec<Node>>>) -> Step {
        let (dir, seen) = (dir.to_path_buf(), seen.clone());
        Step::Run(Box::new(move || {
            let conversation = Store::open(&dir).unwrap().get(1).unwrap();
            seen.lock()
                .unwrap()
                .push(conversation.nodes.last().cloned().unwrap());
        }))
    }

    #[test]
    fn a_reply_is_saved_as_it_streams_and_then_as_complete() {
        let world = World::new();
        let seen = Arc::default();
        let provider = answers(vec![
            look(&world.dir.0, &seen),
            text("Hel"),
            look(&world.dir.0, &seen),
            text("lo"),
        ]);

        let node = world.ask(&job("hi?"), &provider).unwrap();

        let seen = seen.lock().unwrap();
        assert_eq!(
            (seen[0].status.clone(), seen[0].answer.as_str()),
            (NodeStatus::Streaming, "")
        );
        assert_eq!(
            seen[0].question, "hi?",
            "the question is saved before any reply"
        );
        assert_eq!(
            (seen[1].status.clone(), seen[1].answer.as_str()),
            (NodeStatus::Streaming, "Hel")
        );
        assert_eq!(
            (node.id, node.status, node.answer.as_str()),
            (1, NodeStatus::Complete, "Hello")
        );
        assert_eq!(world.node(1).answer, "Hello");
        assert_eq!((world.node(1).x, world.node(1).y), (10.0, 20.0));
        assert_eq!(world.conversation().meta.active_leaf, Some(1));
        assert_eq!(
            world.heard(),
            ["started", "textDelta", "textDelta", "finished"]
        );
        assert!(
            !world.registry.is_running(1, 1),
            "a finished generation leaves the registry"
        );
    }

    #[test]
    fn a_failure_before_any_text_keeps_a_failed_node() {
        let world = World::new();
        let provider = MockProvider::new(vec![], Err("connection refused".into()));

        let node = world.ask(&job("hi?"), &provider).unwrap();

        assert_eq!(node.status, failed("connection refused"));
        assert_eq!(world.node(1).question, "hi?");
        assert_eq!(world.node(1).status, failed("connection refused"));
        assert_eq!(world.heard(), ["started", "failed"]);
        let events = world.events.lock().unwrap();
        assert!(
            matches!(&events[1], UiEvent::Failed { error, .. } if error == "connection refused")
        );
    }

    #[test]
    fn a_failure_after_some_text_keeps_the_partial_answer_as_truncated() {
        let world = World::new();
        let provider = MockProvider::new(
            vec![text("Half an")],
            Ok(Ending::Broken("the connection closed".into())),
        );
        let node = world.ask(&job("q"), &provider).unwrap();
        assert_eq!(
            node.status,
            NodeStatus::Truncated {
                reason: "the connection closed".into()
            }
        );
        assert_eq!(world.node(1).answer, "Half an");
        assert_eq!(world.heard(), ["started", "textDelta", "finished"]);
    }

    #[test]
    fn how_a_reply_ends_decides_its_status() {
        let done = |reason| Ok(Ending::Done(reason));
        assert_eq!(
            status_for("a", done(StopReason::EndTurn)),
            NodeStatus::Complete
        );
        assert_eq!(
            status_for("", done(StopReason::EndTurn)),
            NodeStatus::Complete,
            "an empty reply is still a reply"
        );
        assert_eq!(
            status_for("a", done(StopReason::MaxTokens)),
            NodeStatus::Truncated {
                reason: crate::stream::OUTPUT_LIMIT.into()
            }
        );
        assert_eq!(
            status_for(" ", done(StopReason::MaxTokens)),
            failed(&format!(
                "The reply was cut off before any text arrived — {}.",
                crate::stream::OUTPUT_LIMIT
            ))
        );
        assert_eq!(status_for("", Ok(Ending::Cancelled)), NodeStatus::Stopped);
        assert_eq!(status_for("a", Ok(Ending::Cancelled)), NodeStatus::Stopped);
        assert_eq!(
            status_for("a", Err("e".into())),
            NodeStatus::Truncated { reason: "e".into() }
        );
        assert_eq!(status_for("", Ok(Ending::Broken("e".into()))), failed("e"));
    }

    #[test]
    fn a_problem_before_streaming_still_keeps_a_failed_node() {
        let world = World::new();
        let runner = Runner {
            root: &world.dir.0,
            write_lock: &world.lock,
            registry: &world.registry,
            ui: &deaf,
            flush_every: Duration::ZERO,
        };
        let generation = runner.start(&job("q"), 100).unwrap();
        let error = "No Anthropic API key set — add it under Cloud API keys.";
        let node = generation.finish(Err(error.into())).unwrap();
        assert_eq!(node.status, failed(error));
        assert_eq!(world.node(1).status, failed(error));
    }

    /// The app quitting mid-reply is the generation's task being dropped.
    #[test]
    fn quitting_mid_stream_keeps_the_question_and_the_partial_answer() {
        let world = World::new();
        let provider = MockProvider::new(
            vec![text("Partial"), Step::WaitForCancel],
            Err("unreachable".into()),
        );

        let quit = world.send(&job("hi?"), &provider, &deaf).now_or_never();
        assert!(
            quit.is_none(),
            "the reply was still streaming when the app quit"
        );

        let mut conversation = world.conversation();
        assert_eq!(conversation.nodes[0].status, NodeStatus::Streaming);
        assert!(recover(&mut conversation, |id| world
            .registry
            .is_running(1, id)));
        let node = &conversation.nodes[0];
        assert_eq!(
            (node.question.as_str(), node.answer.as_str()),
            ("hi?", "Partial")
        );
        assert_eq!(node.status, NodeStatus::Interrupted);
    }

    #[test]
    fn only_nodes_no_generation_is_writing_count_as_interrupted() {
        let mut conversation = Conversation::new(ConversationMeta {
            id: 1,
            ..Default::default()
        });
        for (id, status) in [
            (1, NodeStatus::Streaming),
            (2, NodeStatus::Streaming),
            (3, NodeStatus::Complete),
        ] {
            conversation.nodes.push(Node {
                id,
                status,
                ..Default::default()
            });
        }
        assert!(recover(&mut conversation, |id| id == 2));
        let statuses: Vec<_> = conversation
            .nodes
            .iter()
            .map(|n| n.status.clone())
            .collect();
        assert_eq!(
            statuses,
            [
                NodeStatus::Interrupted,
                NodeStatus::Streaming,
                NodeStatus::Complete
            ]
        );
        assert!(
            !recover(&mut conversation, |id| id == 2),
            "nothing left to change"
        );
    }

    #[test]
    fn a_node_left_streaming_is_interrupted_when_the_next_question_is_asked() {
        let world = World::new();
        world.add(Node {
            id: 1,
            question: "old".into(),
            answer: "par".into(),
            status: NodeStatus::Streaming,
            ..Default::default()
        });
        world
            .ask(
                &Job {
                    parent_id: None,
                    ..job("new")
                },
                &answers(vec![text("a")]),
            )
            .unwrap();
        assert_eq!(world.node(1).status, NodeStatus::Interrupted);
        assert_eq!(world.node(1).answer, "par");
    }

    #[test]
    fn the_window_going_away_does_not_stop_the_reply() {
        let world = World::new();
        let calls = Arc::new(StdMutex::new(0));
        let counted = calls.clone();
        let ui = move |_: UiEvent| {
            *counted.lock().unwrap() += 1;
            Err("the window was closed".to_string())
        };
        let node =
            block_on(world.send(&job("q"), &answers(vec![text("a"), text("b")]), &ui)).unwrap();
        assert_eq!(
            (node.status, node.answer.as_str()),
            (NodeStatus::Complete, "ab")
        );
        assert_eq!(world.node(1).answer, "ab");
        assert_eq!(
            *calls.lock().unwrap(),
            1,
            "it stops sending once the window has gone"
        );
    }

    #[test]
    fn a_node_moved_mid_reply_stays_where_it_was_put() {
        let world = World::new();
        let (dir, lock) = (world.dir.0.clone(), world.lock.clone());
        let drag = Step::Run(Box::new(move || {
            let _guard = lock.lock().unwrap();
            let store = Store::open(&dir).unwrap();
            let mut conversation = store.get(1).unwrap();
            tree::set_position(&mut conversation.nodes, 1, 300.0, 400.0).unwrap();
            store.save(&mut conversation).unwrap();
        }));
        let node = world
            .ask(&job("q"), &answers(vec![text("a"), drag, text("b")]))
            .unwrap();
        assert_eq!((node.x, node.y), (300.0, 400.0));
        assert_eq!(
            (
                world.node(1).x,
                world.node(1).y,
                world.node(1).answer.as_str()
            ),
            (300.0, 400.0, "ab")
        );
    }

    #[test]
    fn deleting_the_node_mid_reply_stops_it_and_does_not_bring_it_back() {
        let world = World::new();
        let (dir, lock) = (world.dir.0.clone(), world.lock.clone());
        let delete = Step::Run(Box::new(move || {
            let _guard = lock.lock().unwrap();
            let store = Store::open(&dir).unwrap();
            let mut conversation = store.get(1).unwrap();
            conversation.nodes.clear();
            store.save(&mut conversation).unwrap();
        }));
        let provider = answers(vec![text("a"), delete, text("b"), Step::WaitForCancel]);
        let error = world.ask(&job("q"), &provider).unwrap_err();
        assert!(error.contains("deleted"), "{error}");
        assert!(world.conversation().nodes.is_empty());
    }

    #[test]
    fn a_stopped_reply_keeps_what_it_wrote() {
        let world = World::new();
        let registry = &world.registry;
        let runner = Runner {
            root: &world.dir.0,
            write_lock: &world.lock,
            registry,
            ui: &deaf,
            flush_every: Duration::ZERO,
        };
        let node = block_on(async {
            let mut generation = runner.start(&job("q"), 100).unwrap();
            let token = generation.cancel_token().clone();
            assert!(!token.is_cancelled());
            let stop = Step::Run(Box::new(move || {
                token.cancel();
            }));
            let provider = MockProvider::new(
                vec![text("so far"), stop, text(" and more")],
                Err("unreachable".into()),
            );
            let ending = generation.stream(&provider, &ChatRequest::default()).await;
            generation.finish(ending)
        })
        .unwrap();
        assert_eq!(
            (node.status, node.answer.as_str()),
            (NodeStatus::Stopped, "so far")
        );
        assert_eq!(world.node(1).answer, "so far");
    }

    #[test]
    fn a_running_generation_can_be_stopped_by_its_id() {
        let world = World::new();
        let runner = Runner {
            root: &world.dir.0,
            write_lock: &world.lock,
            registry: &world.registry,
            ui: &deaf,
            flush_every: Duration::ZERO,
        };
        let generation = runner.start(&job("q"), 100).unwrap();
        assert!(!world.registry.cancel("someone else"));
        assert!(world.registry.cancel("g1"));
        assert!(generation.cancel_token().is_cancelled());
        generation.finish(Ok(Ending::Cancelled)).unwrap();
        assert!(
            !world.registry.cancel("g1"),
            "a finished generation can't be stopped"
        );
    }

    /// What `cancel_generation` does, mid-reply.
    #[test]
    fn stopping_by_id_mid_reply_keeps_what_it_wrote() {
        let world = World::new();
        let registry = world.registry.clone();
        let stop = Step::Run(Box::new(move || {
            assert!(registry.cancel("g1"));
        }));
        let provider = MockProvider::new(
            vec![
                text("Once upon"),
                stop,
                text(" a time"),
                Step::WaitForCancel,
            ],
            Err("unreachable".into()),
        );
        let node = world.ask(&job("story?"), &provider).unwrap();
        assert_eq!(
            (node.status, node.answer.as_str()),
            (NodeStatus::Stopped, "Once upon")
        );
        assert_eq!(world.node(1).status, NodeStatus::Stopped);
        assert_eq!(world.node(1).answer, "Once upon");
        assert_eq!(world.heard(), ["started", "textDelta", "finished"]);
        assert!(!world.registry.cancel("g1"), "it has left the registry");
    }

    /// A web search, or anything else before the stream, ends as soon as
    /// the generation is stopped.
    #[test]
    fn stopping_before_any_text_ends_whatever_is_in_progress() {
        let world = World::new();
        let runner = Runner {
            root: &world.dir.0,
            write_lock: &world.lock,
            registry: &world.registry,
            ui: &deaf,
            flush_every: Duration::ZERO,
        };
        let node = block_on(async {
            let generation = runner.start(&job("q"), 100).unwrap();
            let searching = std::future::pending::<Result<Ending, String>>();
            world.registry.cancel("g1");
            let outcome = stoppable(generation.cancel_token(), searching).await;
            generation.finish(outcome)
        })
        .unwrap();
        assert_eq!(
            (node.status, node.answer.as_str()),
            (NodeStatus::Stopped, "")
        );
        assert_eq!(world.node(1).status, NodeStatus::Stopped);
    }

    #[test]
    fn work_that_finishes_is_not_stopped() {
        let cancel = CancellationToken::new();
        let done = async { Ok(Ending::Done(StopReason::EndTurn)) };
        assert_eq!(
            block_on(stoppable(&cancel, done)),
            Ok(Ending::Done(StopReason::EndTurn))
        );
    }

    #[test]
    fn usage_reports_are_merged() {
        let world = World::new();
        let report = |input, output| {
            Step::Send(StreamEvent::Usage(Usage {
                input_tokens: input,
                output_tokens: output,
            }))
        };
        let provider = answers(vec![
            report(Some(12), None),
            text("a"),
            report(None, Some(3)),
        ]);
        let node = world.ask(&job("q"), &provider).unwrap();
        assert_eq!(
            node.usage,
            Some(Usage {
                input_tokens: Some(12),
                output_tokens: Some(3)
            })
        );
    }

    #[test]
    fn retrying_a_failed_node_reuses_its_id_question_and_position() {
        let world = World::new();
        world
            .ask(
                &job("hi?"),
                &MockProvider::new(vec![], Err("connection refused".into())),
            )
            .unwrap();

        let retry = Job {
            retry_of: Some(1),
            question: String::new(),
            x: 0.0,
            y: 0.0,
            model: "anthropic:c".into(),
            generation_id: "g2".into(),
            ..job("")
        };
        let node = world.ask(&retry, &answers(vec![text("hello")])).unwrap();

        assert_eq!(
            (node.id, node.question.as_str(), node.x, node.y),
            (1, "hi?", 10.0, 20.0)
        );
        assert_eq!(
            (node.status, node.answer.as_str(), node.model.as_str()),
            (NodeStatus::Complete, "hello", "anthropic:c")
        );
        assert_eq!(world.conversation().nodes.len(), 1);
        assert_eq!(
            world.conversation().meta.model.as_deref(),
            Some("ollama:m"),
            "the conversation keeps the model its composer asked with"
        );
    }

    #[test]
    fn only_an_unfinished_question_with_no_follow_ups_is_retried_in_place() {
        let world = World::new();
        world.add(Node {
            id: 1,
            question: "done".into(),
            answer: "a".into(),
            ..Default::default()
        });
        world.add(Node {
            id: 2,
            question: "stopped".into(),
            status: NodeStatus::Stopped,
            ..Default::default()
        });
        world.add(Node {
            id: 3,
            parent_id: Some(2),
            question: "under".into(),
            ..Default::default()
        });
        let retry = |id| Job {
            retry_of: Some(id),
            ..job("")
        };

        let error = world.ask(&retry(1), &answers(vec![])).unwrap_err();
        assert!(
            error.contains("failed, was stopped or was interrupted"),
            "{error}"
        );
        let error = world.ask(&retry(2), &answers(vec![])).unwrap_err();
        assert!(error.contains("follow-ups"), "{error}");
        assert!(world
            .ask(&retry(9), &answers(vec![]))
            .unwrap_err()
            .contains("not found"));
        assert_eq!(world.conversation().nodes.len(), 3, "nothing was changed");
        assert!(world.heard().is_empty());
    }

    #[test]
    fn retrying_beside_a_node_keeps_the_original_and_its_context() {
        let world = World::new();
        world.add(Node {
            id: 1,
            question: "root".into(),
            answer: "r".into(),
            ..Default::default()
        });
        let mut original = Node {
            id: 2,
            parent_id: Some(1),
            question: "why?".into(),
            answer: "first".into(),
            model: "ollama:m".into(),
            x: 5.0,
            ..Default::default()
        };
        original.normalize(); // as it's saved
        world.add(original.clone());
        world.add(Node {
            id: 3,
            parent_id: Some(2),
            question: "and then?".into(),
            answer: "a".into(),
            model: "ollama:m".into(),
            ..Default::default()
        });
        let again = Job {
            sibling_of: Some(2),
            question: String::new(),
            parent_id: None,
            model: "anthropic:c".into(),
            x: 300.0,
            y: 40.0,
            ..job("")
        };

        let runner = Runner {
            root: &world.dir.0,
            write_lock: &world.lock,
            registry: &world.registry,
            ui: &deaf,
            flush_every: Duration::ZERO,
        };
        let mut generation = runner.start(&again, 100).unwrap();
        let shown: Vec<u64> = generation.path().iter().map(|n| n.id).collect();
        let first_time: Vec<u64> = tree::ancestor_path(&world.conversation().nodes, Some(1))
            .iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(
            shown, first_time,
            "the model sees what it saw the first time"
        );
        assert_eq!(generation.question(), "why?");
        let provider = answers(vec![text("second")]);
        let ending = block_on(generation.stream(&provider, &ChatRequest::default()));
        let node = generation.finish(ending).unwrap();

        assert_eq!((node.id, node.parent_id), (4, Some(1)));
        assert_eq!(
            (node.question.as_str(), node.answer.as_str()),
            ("why?", "second")
        );
        assert_eq!(
            (node.model.as_str(), node.x, node.y),
            ("anthropic:c", 300.0, 40.0)
        );
        assert_eq!(world.node(2), original, "the original survives untouched");
        assert_eq!(
            world.node(3).parent_id,
            Some(2),
            "and so does what was asked under it"
        );
        assert_eq!(world.conversation().meta.active_leaf, Some(4));
        assert_eq!(
            world.conversation().meta.model.as_deref(),
            Some("ollama:m"),
            "retrying with another model leaves the conversation's model"
        );
    }

    #[test]
    fn an_edited_question_is_asked_beside_the_original() {
        let world = World::new();
        world.add(Node {
            id: 1,
            question: "root".into(),
            answer: "r".into(),
            ..Default::default()
        });
        let mut original = Node {
            id: 2,
            parent_id: Some(1),
            question: "What is Rust?".into(),
            answer: "A language.".into(),
            ..Default::default()
        };
        original.normalize(); // as it's saved
        world.add(original.clone());
        world.add(Node {
            id: 3,
            parent_id: Some(2),
            question: "Who made it?".into(),
            answer: "Mozilla.".into(),
            ..Default::default()
        });
        let edited = Job {
            sibling_of: Some(2),
            parent_id: None,
            model: "anthropic:c".into(),
            ..job("What is Rust, in one sentence?")
        };
        let node = world
            .ask(&edited, &answers(vec![text("A systems language.")]))
            .unwrap();

        assert_eq!((node.id, node.parent_id), (4, Some(1)));
        assert_eq!(node.question, "What is Rust, in one sentence?");
        assert_eq!(world.node(2), original, "the original is untouched");
        assert_eq!(world.node(3).parent_id, Some(2), "and so is its branch");
        assert_eq!(
            world.conversation().meta.model.as_deref(),
            Some("anthropic:c"),
            "an edit is asked from the composer, so its model becomes the conversation's"
        );
    }

    #[test]
    fn retrying_beside_needs_a_node_and_cannot_also_be_in_place() {
        let world = World::new();
        world.add(Node {
            id: 1,
            question: "q".into(),
            status: NodeStatus::Stopped,
            ..Default::default()
        });
        let error = world
            .ask(
                &Job {
                    sibling_of: Some(9),
                    ..job("")
                },
                &answers(vec![]),
            )
            .unwrap_err();
        assert!(error.contains("not found"), "{error}");
        let both = Job {
            sibling_of: Some(1),
            retry_of: Some(1),
            ..job("")
        };
        let error = world.ask(&both, &answers(vec![])).unwrap_err();
        assert!(error.contains("not both"), "{error}");
        assert_eq!(world.conversation().nodes.len(), 1);
    }

    #[test]
    fn a_failed_or_unfinished_answer_cannot_be_followed_on_from() {
        let world = World::new();
        world.add(Node {
            id: 1,
            question: "x".into(),
            status: failed("e"),
            ..Default::default()
        });
        world.add(Node {
            id: 2,
            question: "y".into(),
            status: NodeStatus::Streaming,
            ..Default::default()
        });
        world
            .registry
            .register("other", 1, 2)
            .map(std::mem::forget)
            .unwrap();

        let error = world
            .ask(
                &Job {
                    parent_id: Some(1),
                    ..job("q")
                },
                &answers(vec![]),
            )
            .unwrap_err();
        assert!(error.contains("Retry it first"), "{error}");
        let error = world
            .ask(
                &Job {
                    parent_id: Some(2),
                    ..job("q")
                },
                &answers(vec![]),
            )
            .unwrap_err();
        assert!(error.contains("still being written"), "{error}");
        assert!(world
            .ask(
                &Job {
                    parent_id: Some(9),
                    ..job("q")
                },
                &answers(vec![])
            )
            .unwrap_err()
            .contains("not found"));
    }

    #[test]
    fn a_request_without_a_model_or_question_saves_nothing() {
        let world = World::new();
        let error = world
            .ask(
                &Job {
                    model: " ".into(),
                    ..job("q")
                },
                &answers(vec![]),
            )
            .unwrap_err();
        assert!(error.contains("No model selected"), "{error}");
        assert!(world
            .ask(&job("  "), &answers(vec![]))
            .unwrap_err()
            .contains("question"));
        assert!(world.conversation().nodes.is_empty());
    }

    #[test]
    fn two_generations_cannot_share_an_id() {
        let registry = GenerationRegistry::default();
        let first = registry.register("g", 1, 1).unwrap();
        assert!(registry.register("g", 1, 2).is_err());
        assert!(registry.is_running(1, 1));
        drop(first);
        assert!(!registry.is_running(1, 1));
        assert!(registry.register("g", 1, 2).is_ok());
    }

    #[test]
    fn adding_a_node_moves_the_active_path_and_the_conversation_forward() {
        let mut conversation = Conversation::new(ConversationMeta {
            id: 1,
            updated_at: 10,
            ..Default::default()
        });
        add_node(
            &mut conversation,
            Node {
                id: 1,
                model: "ollama:m".into(),
                created_at: 50,
                ..Default::default()
            },
        );
        assert_eq!(conversation.nodes.len(), 1);
        assert_eq!(conversation.meta.active_leaf, Some(1));
        assert_eq!(conversation.meta.model.as_deref(), Some("ollama:m"));
        assert_eq!(conversation.meta.updated_at, 50);
    }

    #[test]
    fn the_window_sends_a_job_in_camel_case() {
        let job: Job = serde_json::from_value(serde_json::json!({
            "generationId": "g",
            "conversationId": 3,
            "parentId": 2,
            "question": "why?",
            "model": "ollama:m",
            "options": { "webSearch": true },
            "x": 1.5,
            "y": 2.5,
            "retryOf": null,
            "siblingOf": 7,
        }))
        .unwrap();
        assert_eq!(
            job,
            Job {
                generation_id: "g".into(),
                conversation_id: 3,
                parent_id: Some(2),
                question: "why?".into(),
                model: "ollama:m".into(),
                options: NodeOptions { web_search: true },
                x: 1.5,
                y: 2.5,
                retry_of: None,
                sibling_of: Some(7),
            }
        );
        let typo = serde_json::json!({ "generationId": "g", "conversationId": 3, "model": "m", "retry_of": 1 });
        assert!(
            serde_json::from_value::<Job>(typo).is_err(),
            "a misspelt key is refused, not ignored"
        );
    }

    #[test]
    fn events_are_tagged_for_the_window() {
        let json = |event: UiEvent| serde_json::to_value(event).unwrap();
        assert_eq!(
            json(UiEvent::TextDelta { text: "hi".into() }),
            serde_json::json!({ "event": "textDelta", "text": "hi" })
        );
        assert_eq!(
            json(UiEvent::Usage {
                usage: Usage {
                    input_tokens: Some(1),
                    output_tokens: None
                }
            }),
            serde_json::json!({ "event": "usage", "usage": { "inputTokens": 1, "outputTokens": null } })
        );
        let node = Node {
            id: 4,
            status: failed("e"),
            ..Default::default()
        };
        let failed = json(UiEvent::Failed {
            node,
            error: "e".into(),
        });
        assert_eq!(failed["event"], "failed");
        assert_eq!(failed["error"], "e");
        assert_eq!(failed["node"]["id"], 4);
        assert_eq!(
            failed["node"]["status"],
            serde_json::json!({ "kind": "failed", "error": "e" })
        );
        assert_eq!(
            json(UiEvent::Started {
                node: Node::default()
            })["event"],
            "started"
        );
        assert_eq!(
            json(UiEvent::Finished {
                node: Node::default()
            })["event"],
            "finished"
        );
    }
}
