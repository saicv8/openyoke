//! Reading a provider's streamed reply, the same way for every provider.
//!
//! Each provider streams its answer as lines of JSON: Ollama as NDJSON (one
//! object per line), the cloud APIs as Server-Sent Events (`data: {…}` lines).
//! `read` does the reading for all of them. It splits the bytes into lines,
//! hands each parsed line to the provider's decoder, passes the decoded
//! `StreamEvent`s on, and stops at the first of: the provider saying it's
//! done, the provider reporting an error, the connection ending, or the
//! generation being cancelled.

use std::time::Duration;

use futures_util::{Stream, StreamExt};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::model::Usage;

/// How long a stream may go silent before we give up. Generous, because a
/// model that is still thinking sends nothing at all; bounded, because with no
/// timeout a half-open connection leaves the UI generating forever.
const IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// Client for streaming a chat. Deliberately has no *total* timeout — a long
/// reply legitimately takes minutes — but it does bound the gap between reads.
pub fn streaming_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .read_timeout(IDLE_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())
}

/// Reason text for hitting a per-reply output cap. Shared so every provider
/// words it the same way.
pub const OUTPUT_LIMIT: &str = "the model reached its output limit for one reply";

/// The reason given when a stream just stops without saying why.
pub const DROPPED: &str = "the connection closed before the reply finished";

/// The reason given when a generation is cancelled.
pub const STOPPED: &str = "the reply was stopped";

/// How the lines of a stream are framed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// Server-Sent Events. Payloads are on `data:` lines, and a `[DONE]`
    /// payload ends the stream. `event:` lines, comments and blank lines carry
    /// nothing a decoder needs.
    Sse,
    /// One JSON object per line.
    Ndjson,
}

/// One thing a provider said while streaming, in the same terms for every
/// provider.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamEvent {
    /// A piece of the visible answer.
    TextDelta(String),
    /// A piece of the model's reasoning, kept apart from the answer.
    ThinkingDelta(String),
    /// The model asks to call a tool. Sent once the call is complete, even
    /// when the provider streams its arguments in pieces.
    ToolCall {
        id: String,
        name: String,
        input: Value,
    },
    /// Token counts. A later report replaces the fields it has.
    Usage(Usage),
    /// The provider ended the reply, and said why.
    Done(StopReason),
    /// The provider reported an error mid-stream.
    Failed(String),
}

/// Why a reply ended, as the provider reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopReason {
    /// The model finished its answer.
    EndTurn,
    /// The model stopped to call a tool and is waiting for the result.
    ToolUse,
    /// The reply reached the model's output limit.
    MaxTokens,
    /// The conversation filled the model's context window.
    ContextWindow,
    /// The model declined to continue.
    Refusal,
    /// A content filter stopped the reply.
    ContentFilter,
    /// A provider-specific reason, already worded for the user.
    Other(String),
}

impl StopReason {
    /// Why the answer stops short, worded for the user. `None` when it doesn't.
    pub fn cutoff(&self) -> Option<String> {
        let reason = match self {
            StopReason::EndTurn | StopReason::ToolUse => return None,
            StopReason::MaxTokens => OUTPUT_LIMIT,
            StopReason::ContextWindow => "the model ran out of room in its context window",
            StopReason::Refusal => "the model declined to continue",
            StopReason::ContentFilter => "a content filter stopped the reply",
            StopReason::Other(reason) => reason,
        };
        Some(reason.to_string())
    }
}

/// How a stream ended. A stream that fails before any of the reply arrives is
/// an `Err` instead, so no empty answer is ever saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// The provider ended the reply itself.
    Done(StopReason),
    /// The stream broke off after some of the reply arrived: the connection
    /// dropped, or the provider reported an error. The reason is worded for
    /// the user.
    Broken(String),
    /// The generation was cancelled.
    Cancelled,
}

impl Ending {
    /// Why the answer stops short, worded for the user. `None` when it doesn't.
    pub fn cutoff(&self) -> Option<String> {
        match self {
            Ending::Done(reason) => reason.cutoff(),
            Ending::Broken(reason) => Some(reason.clone()),
            Ending::Cancelled => Some(STOPPED.to_string()),
        }
    }
}

/// Send a request, unless the generation is cancelled first. `None` means it
/// was cancelled.
pub async fn send(
    request: reqwest::RequestBuilder,
    cancel: &CancellationToken,
) -> Result<Option<reqwest::Response>, String> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Ok(None),
        response = request.send() => response.map(Some).map_err(|e| e.to_string()),
    }
}

/// Read a streamed reply to its end. Each line's JSON goes to `decode`, and
/// every event it returns goes to `sink`, apart from the ending, which is
/// returned. Empty text and thinking deltas are dropped.
///
/// The distinction that matters is the provider's own `Done` versus
/// everything else: without it, a stream that simply stops (a dropped
/// connection, a proxy timeout, a server error) would look exactly like a
/// finished answer, and a half-written reply would be saved as if it were
/// whole.
pub async fn read<S, B, E, D>(
    bytes: S,
    framing: Framing,
    decode: D,
    sink: &mut (dyn FnMut(StreamEvent) + Send),
    cancel: &CancellationToken,
) -> Result<Ending, String>
where
    S: Stream<Item = Result<B, E>>,
    B: AsRef<[u8]>,
    E: std::fmt::Display,
    D: FnMut(&Value) -> Vec<StreamEvent>,
{
    let mut bytes = std::pin::pin!(bytes);
    let mut lines = Lines {
        framing,
        decode,
        sink,
        produced: false,
    };
    let mut buffer: Vec<u8> = Vec::new();

    loop {
        let chunk = tokio::select! {
            biased;
            () = cancel.cancelled() => return Ok(Ending::Cancelled),
            chunk = bytes.next() => chunk,
        };
        let Some(chunk) = chunk else { break };
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(e) => return lines.broke_off(e.to_string()),
        };
        buffer.extend_from_slice(chunk.as_ref());

        while let Some(newline) = buffer.iter().position(|&b| b == b'\n') {
            if cancel.is_cancelled() {
                return Ok(Ending::Cancelled);
            }
            let line: Vec<u8> = buffer.drain(..=newline).collect();
            if let Some(ending) = lines.read(&line) {
                return ending;
            }
        }
    }

    // A last line that wasn't newline-terminated.
    if !buffer.is_empty() {
        if let Some(ending) = lines.read(&buffer) {
            return ending;
        }
    }
    lines.broke_off(DROPPED.to_string())
}

/// The per-line half of `read`.
struct Lines<'s, D> {
    framing: Framing,
    decode: D,
    sink: &'s mut (dyn FnMut(StreamEvent) + Send),
    /// Whether any of the reply (text or a tool call) has arrived yet.
    produced: bool,
}

impl<D: FnMut(&Value) -> Vec<StreamEvent>> Lines<'_, D> {
    /// Read one line. `Some` means the stream is over.
    fn read(&mut self, raw: &[u8]) -> Option<Result<Ending, String>> {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim();
        let payload = match self.framing {
            Framing::Sse => line.strip_prefix("data:")?.trim(),
            Framing::Ndjson => line,
        };
        if payload.is_empty() {
            return None;
        }
        if self.framing == Framing::Sse && payload == "[DONE]" {
            return Some(Ok(Ending::Done(StopReason::EndTurn)));
        }
        // A line that isn't JSON carries nothing we can use.
        let value: Value = serde_json::from_str(payload).ok()?;

        for event in (self.decode)(&value) {
            match event {
                StreamEvent::Done(reason) => return Some(Ok(Ending::Done(reason))),
                StreamEvent::Failed(message) => return Some(self.broke_off(message)),
                StreamEvent::TextDelta(ref text) | StreamEvent::ThinkingDelta(ref text)
                    if text.is_empty() => {}
                event => {
                    if matches!(
                        event,
                        StreamEvent::TextDelta(_) | StreamEvent::ToolCall { .. }
                    ) {
                        self.produced = true;
                    }
                    (self.sink)(event);
                }
            }
        }
        None
    }

    /// The stream ended before the provider said it was done. With part of
    /// the reply already here, keep it and say where it broke off; with
    /// nothing, it's a failure, so no empty answer is saved.
    fn broke_off(&self, reason: String) -> Result<Ending, String> {
        if self.produced {
            Ok(Ending::Broken(reason))
        } else {
            Err(reason)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;

    /// Decodes `{"text": …}` lines, `{"done": true}` and `{"error": …}`.
    fn toy(value: &Value) -> Vec<StreamEvent> {
        if let Some(error) = value.get("error").and_then(Value::as_str) {
            return vec![StreamEvent::Failed(error.to_string())];
        }
        let mut events = Vec::new();
        if let Some(text) = value.get("text").and_then(Value::as_str) {
            events.push(StreamEvent::TextDelta(text.to_string()));
        }
        if value.get("done").is_some() {
            events.push(StreamEvent::Done(StopReason::EndTurn));
        }
        events
    }

    /// Read `chunks` with the toy decoder; returns the events and the ending.
    fn run(
        chunks: Vec<Result<&'static str, String>>,
        framing: Framing,
        cancel: &CancellationToken,
    ) -> (Vec<StreamEvent>, Result<Ending, String>) {
        let mut events = Vec::new();
        let mut sink = |event| events.push(event);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let ending = runtime.block_on(read(stream::iter(chunks), framing, toy, &mut sink, cancel));
        (events, ending)
    }

    fn ok(chunks: &[&'static str]) -> Vec<Result<&'static str, String>> {
        chunks.iter().map(|c| Ok(*c)).collect()
    }

    fn text(t: &str) -> StreamEvent {
        StreamEvent::TextDelta(t.to_string())
    }

    #[test]
    fn reads_lines_split_across_chunks() {
        let (events, ending) = run(
            ok(&[
                "{\"text\":\"He",
                "llo\"}\n{\"te",
                "xt\":\" you\"}\n{\"done\":1}\n",
            ]),
            Framing::Ndjson,
            &CancellationToken::new(),
        );
        assert_eq!(events, vec![text("Hello"), text(" you")]);
        assert_eq!(ending, Ok(Ending::Done(StopReason::EndTurn)));
    }

    #[test]
    fn sse_reads_data_lines_and_skips_the_rest() {
        let body = "event: x\r\n: a comment\r\ndata: {\"text\":\"a\"}\r\n\r\ndata:{\"text\":\"b\"}\n\ndata: not json\n\n";
        let (events, ending) = run(
            ok(&[body, "data: [DONE]\n\n"]),
            Framing::Sse,
            &CancellationToken::new(),
        );
        assert_eq!(events, vec![text("a"), text("b")]);
        assert_eq!(ending, Ok(Ending::Done(StopReason::EndTurn)));
    }

    /// Nothing after the provider's own end is read.
    #[test]
    fn stops_at_the_first_done() {
        let (events, _) = run(
            ok(&["{\"text\":\"a\",\"done\":1}\n{\"text\":\"late\"}\n"]),
            Framing::Ndjson,
            &CancellationToken::new(),
        );
        assert_eq!(events, vec![text("a")]);
    }

    #[test]
    fn a_last_line_without_a_newline_still_counts() {
        let (events, ending) = run(
            ok(&["{\"text\":\"a\"}\n{\"done\":1}"]),
            Framing::Ndjson,
            &CancellationToken::new(),
        );
        assert_eq!(events, vec![text("a")]);
        assert_eq!(ending, Ok(Ending::Done(StopReason::EndTurn)));
    }

    #[test]
    fn a_stream_that_just_stops_was_dropped() {
        let (_, ending) = run(
            ok(&["{\"text\":\"half\"}\n"]),
            Framing::Ndjson,
            &CancellationToken::new(),
        );
        assert_eq!(ending, Ok(Ending::Broken(DROPPED.to_string())));
    }

    /// A failure with nothing to show for it is an error, so no empty answer
    /// is saved; with part of the reply here, the part is kept.
    #[test]
    fn a_failure_is_an_error_only_before_any_text() {
        let (_, before) = run(
            ok(&["{\"error\":\"overloaded\"}\n"]),
            Framing::Ndjson,
            &CancellationToken::new(),
        );
        assert_eq!(before, Err("overloaded".to_string()));
        let (_, after) = run(
            ok(&["{\"text\":\"a\"}\n{\"error\":\"overloaded\"}\n"]),
            Framing::Ndjson,
            &CancellationToken::new(),
        );
        assert_eq!(after, Ok(Ending::Broken("overloaded".to_string())));

        let (_, nothing) = run(ok(&[]), Framing::Ndjson, &CancellationToken::new());
        assert_eq!(nothing, Err(DROPPED.to_string()));
    }

    #[test]
    fn a_transport_error_follows_the_same_rule() {
        let (_, before) = run(
            vec![Err("connection reset".to_string())],
            Framing::Ndjson,
            &CancellationToken::new(),
        );
        assert_eq!(before, Err("connection reset".to_string()));
        let (_, after) = run(
            vec![
                Ok("{\"text\":\"a\"}\n"),
                Err("connection reset".to_string()),
            ],
            Framing::Ndjson,
            &CancellationToken::new(),
        );
        assert_eq!(after, Ok(Ending::Broken("connection reset".to_string())));
    }

    #[test]
    fn empty_deltas_are_dropped() {
        let (events, _) = run(
            ok(&["{\"text\":\"\"}\n{\"text\":\"a\"}\n{\"done\":1}\n"]),
            Framing::Ndjson,
            &CancellationToken::new(),
        );
        assert_eq!(events, vec![text("a")]);
    }

    #[test]
    fn a_cancelled_generation_reads_nothing() {
        let cancel = CancellationToken::new();
        cancel.cancel();
        let (events, ending) = run(ok(&["{\"text\":\"a\"}\n"]), Framing::Ndjson, &cancel);
        assert!(events.is_empty());
        assert_eq!(ending, Ok(Ending::Cancelled));
    }

    /// Cancelling takes effect at the next line, even mid-chunk, and doesn't
    /// wait for a stream that has gone quiet.
    #[test]
    fn cancelling_mid_stream_stops_at_the_next_line() {
        let cancel = CancellationToken::new();
        let mut events = Vec::new();
        let mut sink = |event: StreamEvent| {
            events.push(event);
            cancel.cancel();
        };
        let chunks = stream::iter(vec![Ok::<_, String>(
            "{\"text\":\"a\"}\n{\"text\":\"b\"}\n",
        )])
        .chain(stream::pending());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let ending = runtime.block_on(read(chunks, Framing::Ndjson, toy, &mut sink, &cancel));
        assert_eq!(events, vec![text("a")]);
        assert_eq!(ending, Ok(Ending::Cancelled));
    }

    #[test]
    fn a_finished_reply_has_no_cutoff() {
        assert_eq!(Ending::Done(StopReason::EndTurn).cutoff(), None);
        assert_eq!(Ending::Done(StopReason::ToolUse).cutoff(), None);
    }

    #[test]
    fn every_other_ending_says_why_the_answer_stops_short() {
        assert_eq!(
            Ending::Done(StopReason::MaxTokens).cutoff().as_deref(),
            Some(OUTPUT_LIMIT)
        );
        assert_eq!(
            Ending::Broken(DROPPED.into()).cutoff().as_deref(),
            Some(DROPPED)
        );
        assert_eq!(Ending::Cancelled.cutoff().as_deref(), Some(STOPPED));
        assert_eq!(
            Ending::Done(StopReason::Other(
                "Gemini stopped the reply (SAFETY)".into()
            ))
            .cutoff()
            .as_deref(),
            Some("Gemini stopped the reply (SAFETY)")
        );
        for reason in [
            StopReason::ContextWindow,
            StopReason::Refusal,
            StopReason::ContentFilter,
        ] {
            assert!(reason.cutoff().is_some(), "{reason:?}");
        }
    }
}
