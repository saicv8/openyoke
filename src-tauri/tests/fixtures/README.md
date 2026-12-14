# Provider fixtures

Each provider's folder holds the streams and request bodies its tests check
against (see `src/providers/conformance.rs`):

| File | What it is |
|---|---|
| `text` | A plain answer, ending normally. |
| `length` / `max-tokens` | A reply cut off by a limit. |
| `error` | An error from the provider after part of the answer. |
| `tool-call(s)` / `tool-use` / `function-call` | The model asking to call a tool. |
| `thinking` / `reasoning` | Reasoning streamed apart from the answer. |
| `safety` | Gemini stopping a reply for its own reasons. |
| `request.json` | The request body for a system prompt and a three-turn conversation, text only. |
| `request-attachments.json` | The request body for a question with an image and a document. |

## Where they come from

- **Ollama:** `text`, `length` and `tool-call` were recorded from a local
  Ollama with `llama3.2:1b`. `error` and `thinking` are written by hand,
  in the same shape, because they can't be produced on demand with that
  model.
- **Anthropic, OpenAI, Gemini:** written by hand from each provider's
  documented stream format.

To record a fresh one, stream a request with `curl -sN` and save the body
unchanged. For example, for Ollama:

```bash
curl -sN http://127.0.0.1:11434/api/chat \
  -d '{"model":"llama3.2:1b","messages":[{"role":"user","content":"Say hello in five words."}],"stream":true,"options":{"temperature":0,"seed":1}}' \
  > ollama/text.ndjson
```

Recordings must not contain API keys or real conversations.

## Checking against the real services

The `live_*` tests stream a short reply through the same code the app uses.
They're ignored by default. Run the Ollama ones with a local Ollama that has
`llama3.2:1b`, and the others with your own key:

```bash
cargo test -- --ignored live_ollama
OPENYOKE_ANTHROPIC_KEY=… cargo test -- --ignored live_anthropic
OPENYOKE_OPENAI_KEY=… cargo test -- --ignored live_openai
OPENYOKE_GOOGLE_KEY=… cargo test -- --ignored live_google
```

`OPENYOKE_ANTHROPIC_MODEL`, `OPENYOKE_OPENAI_MODEL`, `OPENYOKE_OPENAI_BASE_URL`
and `OPENYOKE_GOOGLE_MODEL` pick a different model or server.
