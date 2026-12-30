<div align="center">

<img src="docs/logo.png" alt="OpenYoke" width="96" height="96">

# OpenYoke

### A private, local-first desktop app for chatting with open-source AI models — with branching conversations you explore as a visual graph.

OpenYoke is an open-source **Ollama desktop GUI** and **private ChatGPT alternative**. Run open models locally via Ollama — no accounts, nothing leaves your machine — *or* bring your own API key to chat with **Claude, GPT, and Gemini** when you want a frontier model. Manage models, chat with streaming responses, and branch any conversation into a tree you can navigate like a canvas.

![License: MIT](https://img.shields.io/badge/License-MIT-14b8a6.svg)
![Platform](https://img.shields.io/badge/platform-macOS%20·%20Windows%20·%20Linux-4a5568)
![Built with Tauri](https://img.shields.io/badge/built%20with-Tauri%202-24c8db)
![Backend: Rust](https://img.shields.io/badge/backend-Rust-dea584)
![Models: Ollama](https://img.shields.io/badge/models-Ollama-000000)
![PRs Welcome](https://img.shields.io/badge/PRs-welcome-14b8a6.svg)

</div>

<p align="center">
  <img src="docs/screenshot.png" alt="OpenYoke: a conversation about choosing a backend language, with the chat in the centre and its branches as an interactive graph beside it" width="900">
</p>

<p align="center"><em>Branch a conversation from any point and explore each direction as a graph — every branch keeps its own context.</em></p>

---

## Why OpenYoke?

Most local-LLM tools give you a plain chat box. OpenYoke gives you a **thinking space**:

- 🌳 **Branching conversations, not a linear log.** Every exchange is a node in a tree. Ask a follow-up, or branch off in a new direction from *any* earlier point — then see the whole shape of your thinking as an interactive, n8n-style graph.
- 🧠 **Context stays on the path.** When you branch, the model only sees the messages along that branch — sibling branches never bleed into each other. Explore competing ideas in parallel without cross-contamination.
- 🔒 **100% local and private.** Your conversations and model weights live on your machine. Nothing is sent anywhere. Perfect for sensitive work and offline use.
- 🖥️ **No terminal required.** Browse a curated model library, download models with a live progress bar, and delete them — all from inside the app.
- ⚡ **Fast and lightweight.** A native [Tauri](https://tauri.app) shell with a Rust backend. No Electron bloat, no bundled Chromium.

## Features

- 🗂️ **Branching conversation graph** — a free-drag canvas of nodes (each node is one question + answer). Pan, zoom, drag to arrange; branch from any node.
- ✍️ **Streaming responses** — tokens render live as the model generates, like the tools you already love.
- 📚 **In-app model management** — browse open models (Llama, Qwen, Mistral, Gemma, Phi, DeepSeek, and more), pull them with progress, and remove them to reclaim disk.
- 💾 **Your data, your folder** — pick where conversations and settings are saved; everything persists across restarts as plain JSON.
- 🎨 **Calm, warm UI** — warm neutrals with a jade accent, answers set in a bundled serif (or sans, if you prefer), and every colour checked for WCAG AA contrast. **Light and dark themes** (explicit or following your system), an adjustable **text size**, and a sidebar you can slide shut with `⌘B` when you want the full window for thinking. The chat sits in a centred column with the graph in a pane beside it, which you can resize, hide, or expand to fill the window. **Settings** and **Models** are full pages, and settings save as you type.
- 🔌 **Local *and* cloud — your choice.** Run open models locally with Ollama, or bring your own API key for **Anthropic (Claude)**, **OpenAI (and any OpenAI-compatible API — OpenRouter, Groq, etc.)**, and **Google Gemini**. Pick any model per question, all in the same branching UI. Keys are stored locally and sent only to the provider.
- 🌐 **Web search for *any* model.** Toggle it on and OpenYoke searches the web itself and feeds cited results into the prompt — so even a local, offline-trained model can answer with current information. No search API key required.

## A look around

| Search everything with ⌘K | See where a question goes before you send it |
|---|---|
| <img src="docs/screenshot-search.png" alt="The search palette showing three matches for concurrency across two conversations"> | <img src="docs/screenshot-picker.png" alt="The model picker, with Ollama models marked Local and Anthropic models marked Cloud"> |
| **Start a new chat** | **Light theme** |
| <img src="docs/screenshot-new.png" alt="A new chat with a greeting, the question box and four suggestions"> | <img src="docs/screenshot-light.png" alt="A conversation and its graph in the light theme"> |

## How branching works

A conversation is a **tree**. Each card in the graph is one turn: your question and the model's answer.

### The model reads one path, not the whole tree

When you ask something, the model gets the turns from the first question down to the card you're on, and nothing from the other branches. That's the path lit in the graph, and it's also what the chat shows.

<p align="center">
  <img src="docs/branching-context.svg" alt="A conversation tree. The path from the first question, through Python, to Django or FastAPI is lit, and only those three turns are sent to the model. The two turns on the Go branch are not sent." width="820">
</p>

This isolation is enforced in the Rust backend, not just the UI.

### Three ways to grow it

<p align="center">
  <img src="docs/branching-ways.svg" alt="Follow up adds a card under the last one. Branch adds a second card under an earlier one. Retry or edit adds a new version beside the original." width="820">
</p>

### One conversation, two directions

Click a card and the chat switches to its branch. Here the same first question leads to Python on one side and Go on the other:

| On the Python branch | On the Go branch |
|---|---|
| <img src="docs/branch-python.png" alt="The Python branch is lit in the graph, and the chat shows the question about Django or FastAPI"> | <img src="docs/branch-go.png" alt="The Go branch is lit in the graph, and the chat shows the question about how Go handles many requests"> |

## Getting started

### Prerequisites

- [Rust toolchain](https://www.rust-lang.org/tools/install) (stable)
- [Node.js](https://nodejs.org) (for the Tauri CLI)
- [Ollama](https://ollama.com) running locally (install below)

### Install Ollama

Install once; after that you manage models entirely from OpenYoke's **Models** tab.

```bash
# macOS
brew install ollama                                   # or the .dmg from ollama.com/download

# Windows
winget install Ollama.Ollama                          # or the installer from ollama.com/download

# Linux
curl -fsSL https://ollama.com/install.sh | sh
```

Make sure it's running (`ollama serve`) — it listens on `http://127.0.0.1:11434`, the address OpenYoke connects to by default. You do **not** need to pull models from the terminal; do it from the **Models** page.

### Run the app

```bash
npm install
npx tauri dev
```

### Build a desktop bundle

```bash
npx tauri build
```

### Run the tests

```bash
cd src-tauri
cargo test
```

## Using OpenYoke

### 1. First launch — choose a storage folder

The first time you open OpenYoke it asks where to save your data. Click
**Choose…** to pick a folder, or type its full path (e.g. `/Users/you/OpenYoke`),
then click **Save & continue**.
Your conversations and settings live there; you can change it later from
**Settings → Storage**.

> **Where are the settings?** Everything configurable — system prompt,
> appearance, Ollama URL, cloud API keys, storage folder — is on the **Settings**
> page, from the button at the bottom of the sidebar. Changes save as you make
> them; there's no Save button. **Esc** takes you back to the chat.

### 2. Get a model to chat with

You can use local models, cloud models, or both.

**Local models (via Ollama)** — open **Models** in the sidebar. The dot beside
**Ollama** at the bottom of the sidebar is green when OpenYoke can reach it.
- **Model library** lists open models pulled live from Ollama. Type in the
  search box to filter, then click a size (e.g. `3B`) to download it — a progress
  bar shows the pull.
- Or use **Download a model** to pull any model by its exact name (e.g.
  `llama3.2:3b`).
- Downloaded models show under **Installed models** with what each can do
  (vision, tools, thinking, context size), and you can delete them there to
  reclaim disk.

**Cloud models (bring your own key)** — open **Settings → Providers** and
paste a key for **Anthropic**, **OpenAI**, and/or **Google Gemini** (OpenAI also
takes an optional base URL for OpenRouter/Groq/etc.). Keys save as you type, and
are stored locally and only sent to that provider.

### 3. Pick your model

Click the model name under the question box. It always says where your question
will go: **Local** (it stays on this computer) or **Cloud · Anthropic**, **Cloud ·
OpenAI** and so on. The list is grouped by provider, with icons for what each model
can do (vision, tools, thinking) and its context size; type to search, and use the
arrow keys and **Enter** to choose. **Manage models…** opens the Models page.

Each conversation remembers its model, and a new conversation starts with the last
one you chose. A retry with another model is for that one answer: the conversation
keeps its own. If a conversation's model isn't available (Ollama isn't running, or
a key was removed), OpenYoke says so and uses another for now, going back to the
conversation's own once it's there again. The stand-in is a local model whenever
one is installed, so a question never moves to the cloud without your choosing it.

### 4. Have a (branching) conversation

A conversation is a tree of nodes, each node being one question + answer. The
chat shows one path through it, from the first question down to the node you're
on; the graph beside it shows the whole tree, with that node highlighted.

- **Start:** click **New chat** (sidebar) or **+ New thread** (graph pane), type
  your question and press **Enter** (**Shift+Enter** for a new line). Your question
  becomes the first node and the answer streams in live.
- **Stop:** while an answer streams, the send button becomes **Stop** (or press
  **Esc**). What it has written so far is kept. You can type your next question
  meanwhile; **Enter** sends it once the answer is done.
- **Copy:** hover a question or an answer and click its copy icon. An answer is
  copied as the model wrote it (markdown), not as the page shows it.
- **Retry:** under each answer, **Retry** (↻) asks the same question again with the
  same model, and the **▾** beside it picks another one. The new answer is a sibling
  beside the original, which stays, so you can compare the two in the graph. An
  answer that failed or was stopped, with nothing asked under it, is replaced in
  its place instead.
- **Edit:** click **Edit** beside a question (or press **↑** in an empty box to
  edit the last one), change it, and click **Ask** (or **⌘Enter**). The edited
  question becomes a new branch beside the original, which stays as it was. **Esc** cancels.
- **Versions:** a turn that was retried or edited shows **‹ 2/3 ›** under its
  answer (thread roots count too). Step through the versions there; each shows
  the latest branch asked under it.
- **Sources:** an answer that used web search lists its sources as numbered chips
  under it, matching its `[1]`, `[2]` citations.
- **Code and maths:** code blocks are highlighted, with the language and a **Copy**
  button in their header. Maths written as `$…$` or `$$…$$` (or `\(…\)` and
  `\[…\]`) is typeset.
- **Links:** a link in an answer opens in your browser (hover it to see where it
  goes). Images in an answer are shown as links rather than loaded, so the image's
  host can't tell you read it.
- **Continue a line of thought:** click the node you want to build on, then ask —
  a new child node appears beneath it. Or click **Branch** under an earlier answer
  in the chat to ask from there.
- **Branch:** click an *earlier* node and ask something different. The composer
  says **↳ New branch from turn N** when a node already has a follow-up. That node
  now has two children — two independent directions. Each branch only ever sees the
  path from the root down to itself, so alternatives never contaminate each other.
- **Navigate the canvas:** drag the background to **pan**, scroll to **zoom**, and
  drag a node to **reposition** it (positions are saved). Click a node to read the
  path to it in the chat. A conversation reopens on the node you left it on.
- **Follow your place:** the path the chat shows is lit in the graph, from the
  thread's first question down to the node you're on. When you move to a node
  that's out of view (a new answer, another version, a branch), the canvas pans to it.
- **Fit and Tidy:** the buttons at the bottom right of the canvas. **Fit** brings
  the whole graph into view. **Tidy** lays it out as neat trees, one per thread,
  and saves the new positions (cards you placed by hand move too).
- **Fold a branch away:** hover a node with follow-ups and click the chevron on
  its bottom edge. The node then shows **+N** for what's folded under it; click
  that to unfold. Folds are saved, and a fold opens by itself when you move to
  a node inside it.
- **The graph pane:** drag its edge to resize it, **⤢** to expand it over the whole
  window (again to put it back), and **✕** to hide it. In a narrow window it slides
  over the chat instead; open it from the button at the top right of the chat.
- **Delete:** remove the node you're on and everything after it with the trash icon
  in the graph pane's toolbar.
- **From the keyboard:** press **⌘J** (**Ctrl+J**) to jump to the graph and back, then use the
  arrow keys to move around it, **Enter** to ask at the end of the branch, **B** to branch
  from that card, **Space** to fold, and **Delete** to delete. Press **⌘/** (**Ctrl+/**), or
  **?** outside a text box, for every shortcut.
- **Search everything:** press **⌘K** (**Ctrl+K** on Windows and Linux) to search every
  title, question and answer. Opening a result takes you to that exact spot in its graph.
- **Find your way back:** the sidebar lists conversations by when you last used them
  (Today, Yesterday, and so on), with starred ones at the top. Hover one and click
  **⋯** to star, rename or delete it. A new conversation is titled by the model that
  answered its first question (turn this off in **Settings → General**); a title you
  type is never replaced.

### 5. Web search (off until you turn it on)

The **Web** toggle in the composer is off by default, so nothing goes to a search
engine unless you ask. Each conversation remembers whether you turned it on. When
it's on, OpenYoke searches the web for your question and feeds the results — with
sources — into the prompt. This works with **any** model, including local ones, so
an offline model can still answer with current information. The sources are saved
with the answer, numbered the way it cites them. Toggle it off for a plain answer.

### 6. Tune the system prompt (optional)

Open **Settings → System prompt** to set an instruction applied to every model.
Leave it blank to use the built-in default (which nudges thorough, well-formatted
answers); paste your own to change how the assistant behaves.

> **Tip:** answers render full Markdown — headings, nested lists, quotes, task
> lists, tables, highlighted code and maths. Everything is saved to your storage
> folder, so you can quit and pick up exactly where you left off.

## Data & privacy

On first launch OpenYoke asks you to choose a **storage folder**. Your conversations (full history and branch structure) and settings are saved there as JSON, so nothing is lost between sessions.

- **Your data**: in the folder you pick, one JSON file per conversation (`conversations/<id>.json`), an `index.json` that lists them (rebuilt from those files if it's ever lost), and `settings.json`. A folder from an older version (a single `conversations.json`) is converted the first time OpenYoke opens it, and the original file is kept in `backup/`.
- **A tiny pointer**: a `config.json` in the OS app-data dir remembers *where* your folder is — the only thing stored outside it.
- **Model weights** are managed by Ollama in `~/.ollama/`, not by OpenYoke.

With **local models and web search off**, nothing leaves your machine. Anything that *does* go out is opt-in and goes only where you'd expect: prompts to a **cloud provider** if you select one of its models (using your key), and search queries to **DuckDuckGo** if you enable web search. There's no telemetry.

## Architecture

OpenYoke is a **pure Tauri** app — a Rust backend and a dependency-free web UI in one native binary. The frontend calls the backend over Tauri's `invoke` bridge; the backend talks to Ollama over HTTP.

```
┌──────────────────────────────────────┐
│  OpenYoke (native desktop app)        │
│                                       │
│  WebView UI (static/)                 │
│      │  invoke() / Channel            │
│      ▼                                │
│  Rust backend (src-tauri/)            │──HTTP──▶  Ollama (:11434)
│   • tree.rs   branching + context     │
│   • providers/ one file per model API │
│   • stream.rs  reading a reply stream │
│   • generation.rs  ask + save replies │
│   • storage.rs your data folder       │
│   • store.rs  conversations on disk   │
│   • catalog.rs model library          │
└──────────────────────────────────────┘
```

- `static/` — the graph + model-management UI (vanilla HTML/CSS/JS, no bundler).
- `src-tauri/src/tree.rs` — pure branching-tree logic and the context-isolation walk.
- `src-tauri/src/providers/` — one file per model provider (Ollama, Anthropic, OpenAI-compatible, Gemini) behind a shared `Provider` trait; `ollama.rs` also downloads and deletes local models.
- `src-tauri/src/stream.rs` — reads every provider's streamed reply the same way, and stops it on cancel.
- `src-tauri/src/generation.rs` — runs a generation: saves the node as soon as it's asked, saves the answer as it streams, and records how it ended (complete, cut off, stopped, interrupted or failed).
- `src-tauri/src/model.rs` — the typed conversation and node format stored on disk.
- `src-tauri/src/store.rs` — one file per conversation plus a rebuildable index.
- `src-tauri/src/storage.rs` — resolves the user-chosen storage folder.
- `src-tauri/src/catalog.rs` — the browsable model library (remote-refreshable, bundled fallback).

## Roadmap

Milestones, epics and what we've explicitly ruled out live in
**[ROADMAP.md](ROADMAP.md)**; the principles behind those calls are in
**[VISION.md](VISION.md)**.

Up next in **v0.3.0 — "Think, see, show"**: models' reasoning, attachments and
images, and artifacts beside the chat.

## Contributing

Contributions are welcome — issues, ideas, and pull requests all help. See [CONTRIBUTING.md](CONTRIBUTING.md) to get started.

## License

[MIT](LICENSE) © OpenYoke contributors.

---

<div align="center">

**Keywords:** local-first AI · Ollama GUI · private ChatGPT alternative · offline LLM · open-source models · branching conversations · conversation tree · tree of thought · llama · mistral · qwen · Tauri · Rust · desktop AI app

If OpenYoke is useful to you, consider giving it a ⭐ — it genuinely helps.

</div>
