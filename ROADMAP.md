# ROADMAP

Where OpenYoke is going and why. [VISION.md](VISION.md) says what we're
building and what we refuse to build; this file says **in what order**.

## How to read this

- Work is grouped into **milestones**. Each milestone holds a few **epics**; each epic becomes a `type: epic` issue whose child stories are the actual work. Epics are never implemented directly.
- Every epic names the **VISION principle** it serves and its primary **`area:` label**, so you can jump straight from a line here to the issues.
- **No dates.** A milestone ships when its epics close. Horizons are ordered (*Now → Next → Later*), not scheduled.
- Anything on this roadmap is at least `priority: P2` ("a committed roadmap item"). Priority and size are maintainer-set — see [CONTRIBUTING.md](CONTRIBUTING.md).

Status: ✅ shipped · 🚧 in progress · 📋 planned · 💡 candidate

## Direction

OpenYoke should feel as calm and capable as the best hosted chat apps — a centred
chat column, a composer with a model picker, stop / retry / edit, attachments,
thinking, artifacts, projects and tools — for **local open models and your own
frontier API keys**, with the **branching graph kept first-class** beside it.

The rule that ties the two together: **the chat column always shows exactly one
path through the graph — the path the next message will use as context.**
Clicking a node, pressing *Branch*, or flipping a `‹ 2/3 ›` sibling switcher
just moves which path that is. Retry and edit create sibling branches, never
overwrite. Everything new (attachments, thinking, tool calls, artifacts) is
stored on nodes, so it branches and stays isolated like the rest.

The look is our own: warm neutrals, serif answer text, generous spacing, and
OpenYoke's jade accent and logo — inspired by the genre, not a copy of anyone's
product.

---

## Shipped — v0.1.0

The base the rest of this builds on:

- ✅ Branching conversation graph — free-drag canvas, pan/zoom, saved node positions, branch from any node.
- ✅ Context isolation enforced in `src-tauri/src/tree.rs`, not in the UI.
- ✅ Streaming responses over Tauri channels (`stream.rs`).
- ✅ In-app Ollama model management — live catalog, pull with progress, delete.
- ✅ Bring-your-own-key cloud models: Anthropic, OpenAI-compatible (OpenRouter, Groq, …), Google Gemini.
- ✅ Web search for any model via DuckDuckGo + URL retrieval, with citations.
- ✅ Plain-JSON storage in a folder you choose; light/dark/system themes, text size, `⌘B` sidebar.
- ✅ 96 Rust unit tests covering the tree walk, providers, search and storage
  (plus 5 network-gated tests behind `#[ignore]`).

Since v0.1.0:

- ✅ A strict Content-Security-Policy on the webview, and sanitized link URLs in rendered Markdown.
- ✅ CI builds and tests every PR on macOS, Windows and Linux.

---

## Now — v0.2.0 · "A chat you can live in, a graph you can see"

The Claude-style shell, on top of foundations that make every later feature cheap.

### Epic: Groundwork
**Outcome:** the frontend can grow without a framework or a bundler, and every piece of it can be tested.
*Principle 5 — native and light.* · `area: ui` · [#22](https://github.com/saicv8/OpenYoke/issues/22)

- ✅ Split `static/app.js` into native ES modules under `static/js/`.
- ✅ DOM-free JS unit tests with `node --test`, run in CI.
- ✅ A pinned vendor pipeline (`scripts/vendor.mjs` → `static/vendor/`, checked in CI) and `THIRD_PARTY_NOTICES.md`.

### Epic: Storage v2
**Outcome:** a versioned, typed storage format that a 1,000-node conversation doesn't slow down — migrated without losing a single node.
*Principle 6 — your data is plain files.* · `area: storage` · [#26](https://github.com/saicv8/OpenYoke/issues/26)

- ✅ Typed Rust structs for conversations and nodes (timestamps, starred, project, model, active path; node parts, status, usage, citations).
- ✅ One JSON file per conversation plus a rebuildable index.
- 📋 Attachments stored by content hash.
- ✅ One-time v1 → v2 migration with a backup; a corrupt file aborts and is never overwritten.
- ✅ Nodes are saved as they stream, so quitting mid-answer keeps the partial reply.
- ✅ Keep web-search sources on the node, so they can be shown as citations.

### Epic: Provider seam and control over a running generation
**Outcome:** no generation you can't stop, no answer you can't redo, and adding a provider is one file and a conformance test.
*Principle 3 — the graph is the product.* · `area: streaming` · [#30](https://github.com/saicv8/OpenYoke/issues/30)

- ✅ One `Provider` trait for list / capabilities / stream, with a shared, normalized stream-event and error contract.
- ✅ A conformance suite every provider must pass (recorded stream fixtures, golden request bodies).
- ✅ **Stop** cancels an in-flight stream and keeps the partial output.
- ✅ Regenerate an answer — as a sibling node, so the original survives (optionally with another model).
- ✅ Edit a question and re-ask it as a new branch from the same parent.
- ✅ Per-node error state with a one-click retry (network, bad key, model gone).
- ✅ Model capabilities (vision, tools, thinking, context window) from each provider — for Ollama, from `/api/show`.
- ✅ Document "how to add a provider" in CONTRIBUTING.

### Epic: Claude-style shell and design system
**Outcome:** OpenYoke looks and feels like a polished chat app, with the graph one glance away.
*Principle 3 — the graph is the product.* · `area: ui` · [#37](https://github.com/saicv8/OpenYoke/issues/37)

- ✅ New design tokens: warm neutrals (light and dark), jade accent, spacing and radius scales; bundled open-licensed fonts (serif for answers, sans for UI).
- ✅ Layout: sidebar · centred chat column · right pane with `Graph | Artifact`; the graph is open by default and can expand to fill the window. Settings and Models are full pages.
- ✅ Composer card: Enter to send, Shift+Enter for a newline, Send ↔ Stop, attach (from v0.3) and web controls; Think and Tools join with their epics.
- ✅ Model picker in the composer: grouped by provider, searchable, capability icons, **Local** vs **Cloud · Provider** shown before you send; remembered per conversation.
- ✅ Messages: user bubbles, serif assistant prose, hover actions (Copy, Retry ▾, Edit, Branch), `‹ 2/3 ›` sibling switcher, source chips.
- ✅ Markdown stack: nested lists, blockquotes, task lists, tables, syntax-highlighted code with Copy, and maths — all under the existing CSP. Links open in the system browser; images are shown as links, never loaded.
- ✅ Graph pane: active path highlighted, auto-pan to the current node, **Fit**, **Tidy** auto-layout, collapse / expand a subtree.
- 📋 Settings and Models become full pages; toasts replace the status line; Ollama connection indicator.
- ✅ Web search defaults to **off** (principle 1), remembered per conversation.
- 📋 Keyboard and accessibility: keyboard navigation between nodes, visible focus states, a shortcut cheat-sheet, screen-reader labels for canvas nodes and streaming regions, and a contrast audit of both themes.

### Epic: Organising conversations
**Outcome:** you can find any conversation, and any answer inside one, in seconds.
*Principle 3 — the graph is the product.* · `area: ui` · [#47](https://github.com/saicv8/OpenYoke/issues/47)

- ✅ Sidebar: Starred, then Recents grouped by Today / Yesterday / 7 days / 30 days / Older.
- ✅ Row menu: star, rename, delete (**Move to project** is there, disabled until v0.4.0).
- 📋 Search (`⌘K`) across all conversations; a hit opens the conversation at that node.
- 📋 Auto-titles generated by the chat's model; a title you set is never overwritten.

**Out of scope for v0.2.0:** attachments, thinking, artifacts, projects, tools.

---

## Next — v0.3.0 · "Think, see, show"

### Epic: Thinking and reasoning
**Outcome:** you can watch a model think, then fold it away.
*Principle 3 — the graph is the product.* · `area: cloud-providers` · [#51](https://github.com/saicv8/OpenYoke/issues/51)

- 📋 Collapsible "Thinking…" → "Thought for 12s" block, stored on the node.
- 📋 Claude extended thinking, OpenAI reasoning models, Gemini thoughts, Ollama `think`, and inline `<think>` tags (DeepSeek-R1, Qwen3).
- 📋 A Think toggle in the composer, shown only for models that support it.

### Epic: Attachments and vision
**Outcome:** drop an image, PDF or text file into a question and the model can use it.
*Principle 1 — local-first by default.* · `area: files` · [#52](https://github.com/saicv8/OpenYoke/issues/52)

- 📋 Drag, paste or pick files; chips in the composer; thumbnails in the message.
- 📋 Images to vision models (local and cloud); PDFs natively where the provider supports it, as extracted text elsewhere.
- 📋 A clear warning before you send when the selected model can't use an attachment.
- 📋 Attachments stored once, by hash, in your storage folder; orphans cleaned up.

### Epic: Artifacts
**Outcome:** code, HTML, SVG and diagrams the model writes open in their own pane — sandboxed, with no network and no access to the app.
*Principle 1 — local-first by default.* · `area: ui` · [#53](https://github.com/saicv8/OpenYoke/issues/53)

- 📋 Spike first: a sandboxed `artifact://` frame, plus an escape test that must fail on macOS, Windows and Linux.
- 📋 Artifact cards in messages; Preview / Code, Copy, Download in the pane.
- 📋 html, svg, mermaid, markdown and code kinds.
- 📋 Versions follow the branch — a branch never sees another branch's revision.

**Out of scope for v0.3.0:** React artifacts, artifacts with network access.

---

## Later — v0.4.0 · "Your knowledge, your tools"

### Epic: Projects
**Outcome:** group conversations around a topic with shared instructions and knowledge files — retrieved locally when they don't fit.
*Principle 1 — local-first by default.* · `area: files` · [#54](https://github.com/saicv8/OpenYoke/issues/54)

- 📋 Projects page; per-project instructions, knowledge files and conversations.
- 📋 Knowledge placed in context when it fits; otherwise local retrieval (Ollama embeddings, BM25 fallback). No cloud indexing.
- 📋 Move a conversation into or out of a project.

### Epic: MCP tools
**Outcome:** a model can call tools from MCP servers you configure — and nothing runs without your say-so.
*Principle 1 — local-first by default.* · `area: tools` · [#55](https://github.com/saicv8/OpenYoke/issues/55)

- 📋 Settings → Connectors: stdio and HTTP MCP servers, with status; import from an existing Claude Desktop config.
- 📋 Per-call approval (allow once / always / deny); every tool call shown as a collapsible card on the node.
- 📋 Web search becomes a built-in tool for tool-capable models.
- 📋 Off by default; the exact command is shown before a server is enabled.

### Epic: Compare models across branches
**Outcome:** ask one question of three models and read the answers side by side.
*Principle 3 — the graph is the product.* · `area: graph`

- 📋 Fan a question out to several models as sibling branches in one action.
- 📋 Side-by-side branch comparison view.
- 📋 Show which model produced each node, on the node itself.

### Epic: Know what a cloud call costs
**Outcome:** principle 2's promise is visible, not just written down.
*Principle 2 — know what that costs you.* · `area: cloud-providers`

- 📋 Token usage per node and per conversation.
- 📋 Estimated cost for cloud models; "local — free" for Ollama.

### Epic: Key handling hardening
**Outcome:** a leaked settings file is not a leaked API key.
*Principle 1 — local-first by default.* · `area: settings`

- 📋 Store cloud keys (and MCP server secrets) in the OS keychain instead of plain files.
- 📋 Migrate existing keys on upgrade.
- 📋 Redact keys from every error message, log line and export.

---

## Alongside — "Installs you can trust"

VISION's 12-month bar is one-click installers on every release. This track runs
in parallel with the milestones above and ships as its epics close.

### Epic: Continuous integration
**Outcome:** every PR is built and tested on all three platforms before merge.
*Principle 4 — guarantees are covered by tests.* · `area: packaging`

- ✅ `cargo test` on every PR.
- ✅ Build the Tauri app on macOS, Windows and Linux.
- ✅ Cached toolchains.
- 📋 `cargo clippy -D warnings` and `cargo fmt --check`.

### Epic: Signed releases
**Outcome:** a tag produces installers a stranger can safely run.
*Principle 5 — native and light.* · `area: packaging`

- 📋 Tag-triggered release: `.dmg`, `.msi`, `AppImage` + `.deb`.
- 📋 macOS code signing and notarization; Windows signing.
- 📋 Generated release notes and checksums.

### Epic: Updates and first run
**Outcome:** installing and updating never sends you to a terminal.
*Principle 1 — local-first by default.* · `area: packaging` · `area: ollama`

- 📋 Opt-in update check via the Tauri updater — no telemetry, ever.
- 📋 Show the version in **Settings → About**, so bug reports can cite it.
- 📋 First-run detects whether Ollama is installed and running, and guides you.
- 📋 Suggest and pull a starter model sized to the machine.
- 💡 Optionally bundle the Ollama runtime so there's no separate install.

**Out of scope:** auto-installing Ollama silently; any phone-home beyond the
explicit update check.

---

## Toward v1.0.0

1.0 is a quality bar, not a feature list. We ship it when:

- Signed installers for macOS, Windows and Linux ship on every release.
- The storage format is versioned, with a tested migration path.
- The provider seam is stable and documented.
- Artifacts pass the sandbox escape test on every platform.
- No open `priority: P0` or `P1` issues; median issue triage under 7 days.
- Accessibility pass complete on the chat, the graph and all dialogs.
- 10+ recurring contributors.

---

## Candidates — not scheduled

Good ideas that need a champion, a design, or a `needs: decision` call:

- 💡 A prompt / style library — reusable system prompts and response styles, per conversation.
- 💡 Memory across conversations, stored as a plain file you can read and edit.
- 💡 Voice input with a local speech-to-text model.
- 💡 React artifacts.
- 💡 OAuth for remote MCP servers.
- 💡 Alternate search backends (SearXNG, a self-hosted instance, BYO key).
- 💡 Summarize a long path to compress context before it overflows.
- 💡 Encryption at rest for the storage folder.
- 💡 Merge or diff two branches.
- 💡 Export a branch as Markdown.
- 💡 Localization.

Want one of these? Open a `type: feature` issue arguing the case against
VISION.md's principles — that's how something moves from here to a milestone.

## Not planned

Straight from [VISION.md](VISION.md)'s non-goals; issues asking for these get
closed `wontfix` with a link:

- Hosted SaaS or multi-user server deployments.
- Proxying or reselling model access — it's your key, your account, your bill.
- Autonomous background agents, schedulers, or workflow builders (tool calls
  inside a conversation, approved by you, are in scope — see v0.4.0).
- Training or fine-tuning models.
- Mobile apps.
- Telemetry or analytics of any kind.

---

## Helping

Pick anything marked 📋 — or find work by label:

| I want to… | Go here |
|---|---|
| Start small | [good first issues](https://github.com/saicv8/OpenYoke/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22+no%3Aassignee) |
| Take unclaimed work | [help wanted, unassigned](https://github.com/saicv8/OpenYoke/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22+no%3Aassignee+-label%3Aclaimed) |
| See the current milestone | [milestones](https://github.com/saicv8/OpenYoke/milestones) |
| See the epics | [type: epic](https://github.com/saicv8/OpenYoke/issues?q=is%3Aissue+is%3Aopen+label%3A%22type%3A+epic%22) |

This roadmap is a direction, not a delivery commitment. It changes by pull
request against this file — if you think the order is wrong, say so there.
