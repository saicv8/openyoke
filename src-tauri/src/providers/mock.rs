//! A provider that plays back a script, for testing what happens around a
//! stream without a network.

use futures_util::future::BoxFuture;
use tokio_util::sync::CancellationToken;

use super::{ChatRequest, Provider, Sink};
use crate::stream::{Ending, StreamEvent};

/// What a `MockProvider` does when asked for a reply.
pub enum Step {
    /// Send this event.
    Send(StreamEvent),
    /// Run this, as though time passed between events. Tests use it to look
    /// at, or change, what's on disk in the middle of a stream.
    Run(Box<dyn Fn() + Send + Sync>),
    /// Wait until the generation is cancelled, as a slow model would.
    WaitForCancel,
}

/// Plays its steps in order, then ends the stream with `ending`. A
/// cancellation seen between steps ends it as cancelled instead, as the real
/// stream reader does.
pub struct MockProvider {
    pub steps: Vec<Step>,
    pub ending: Result<Ending, String>,
}

impl MockProvider {
    pub fn new(steps: Vec<Step>, ending: Result<Ending, String>) -> Self {
        MockProvider { steps, ending }
    }
}

/// A piece of the answer.
pub fn text(text: &str) -> Step {
    Step::Send(StreamEvent::TextDelta(text.to_string()))
}

impl Provider for MockProvider {
    fn id(&self) -> &'static str {
        "mock"
    }

    fn label(&self) -> &'static str {
        "Mock"
    }

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<String>, String>> {
        Box::pin(async { Ok(vec!["mock".to_string()]) })
    }

    fn stream<'a>(
        &'a self,
        _request: &'a ChatRequest,
        sink: &'a mut Sink<'_>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Ending, String>> {
        Box::pin(async move {
            for step in &self.steps {
                if cancel.is_cancelled() {
                    return Ok(Ending::Cancelled);
                }
                match step {
                    Step::Send(event) => sink(event.clone()),
                    Step::Run(action) => action(),
                    Step::WaitForCancel => {
                        cancel.cancelled().await;
                        return Ok(Ending::Cancelled);
                    }
                }
            }
            if cancel.is_cancelled() {
                return Ok(Ending::Cancelled);
            }
            self.ending.clone()
        })
    }
}
