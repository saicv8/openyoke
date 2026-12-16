// The chat: the path from the root to the active node, read top to bottom.
import { invoke } from './api.js';
import { renderComposer } from './composer.js';
import { modelSelect, newThreadButton, nodeDelete, nodePrompt, transcript } from './dom.js';
import { cardById } from './graph.js';
import { renderMarkdown } from './markdown.js';
import { state } from './state.js';
import { PROVIDERS, splitModel } from './util.js';

// --- The active node and its path ------------------------------------------

function displayPath(id) {
  const chain = [];
  const seen = new Set();
  let current = id;
  let steps = 0;
  while (current != null && steps <= state.nodeIndex.size) {
    if (seen.has(current)) break;
    seen.add(current);
    const node = state.nodeIndex.get(current);
    if (!node) break;
    chain.push(node);
    current = node.parentId;
    steps += 1;
  }
  chain.reverse();
  return chain;
}

function bubble(text, role) {
  const node = document.createElement('div');
  node.className = `message ${role}`;
  // Assistant answers are markdown; render them. User text stays literal.
  if (role === 'assistant' && text) node.innerHTML = renderMarkdown(text);
  else node.textContent = text || '(empty)';
  return node;
}

/// What became of an answer that didn't finish normally, so a half-written
/// reply can't be mistaken for a complete one. Null for the normal case.
function statusText(status) {
  switch (status?.kind) {
    case 'truncated':
      return `This answer is incomplete — ${status.reason}.`;
    case 'stopped':
      return 'This answer was stopped.';
    case 'interrupted':
      return 'This answer was interrupted: OpenYoke closed while it was being written.';
    case 'failed':
      return `This question failed — ${status.error}`;
    default:
      return null;
  }
}

/// Whether a node can be asked again in place, as the backend allows: it didn't
/// finish, and nothing has been asked under it. Any other node is asked again
/// as a new sibling beside it.
export function canRetryInPlace(node) {
  if (!['failed', 'stopped', 'interrupted'].includes(node.status?.kind)) return false;
  return ![...state.nodeIndex.values()].some((n) => n.parentId === node.id);
}

/// The note under an answer that didn't finish normally, with a Retry button
/// where it can be asked again (nodes.js handles the click).
function statusNote(node) {
  const text = statusText(node.status);
  if (!text) return null;
  const note = document.createElement('div');
  note.className = 'msg-status';
  const words = document.createElement('span');
  words.textContent = text;
  note.appendChild(words);
  if (canRetryInPlace(node)) note.appendChild(retryButton(node));
  return note;
}

/// Retry: ask the question again with the same model and options. nodes.js
/// handles the click, in place or as a sibling (see canRetryInPlace).
function retryButton(node) {
  const retry = document.createElement('button');
  retry.type = 'button';
  retry.className = 'msg-retry';
  retry.dataset.retry = String(node.id);
  retry.textContent = 'Retry';
  retry.title = canRetryInPlace(node)
    ? 'Ask this question again in its place, with the same model'
    : 'Ask this question again beside this answer, with the same model. This answer stays.';
  retry.disabled = state.generating;
  return retry;
}

/// "Retry with…": the models the picker offers, grouped the same way. Picking
/// one asks the question again with that model.
function retryWithPicker(node) {
  const picker = document.createElement('select');
  picker.className = 'msg-retry-with';
  picker.dataset.retry = String(node.id);
  picker.setAttribute('aria-label', 'Retry with another model');
  picker.title = canRetryInPlace(node)
    ? 'Ask this question again in its place, with another model'
    : 'Ask this question again beside this answer, with another model. This answer stays.';
  const prompt = document.createElement('option');
  prompt.value = '';
  prompt.textContent = 'Retry with…';
  prompt.disabled = true;
  picker.appendChild(prompt);
  [...modelSelect.children].forEach((child) => picker.appendChild(child.cloneNode(true)));
  picker.selectedIndex = 0;
  picker.disabled = state.generating;
  return picker;
}

/// A question in the transcript, with an Edit button beside it. nodes.js
/// handles the click.
function questionTurn(node) {
  const turn = document.createElement('div');
  turn.className = 'turn-question';
  const edit = document.createElement('button');
  edit.type = 'button';
  edit.className = 'msg-edit-open';
  edit.dataset.edit = String(node.id);
  edit.textContent = 'Edit';
  edit.title = 'Edit this question and ask it as a new branch. The original stays. (↑ in an empty box edits the last one.)';
  edit.disabled = state.generating;
  turn.appendChild(edit);
  turn.appendChild(bubble(node.question, 'user'));
  return turn;
}

/// The question open for editing, in place of its bubble. Asking it adds a
/// new branch beside the original; Cancel or Esc leaves everything as it was.
/// nodes.js handles both.
function questionEditor(node) {
  const form = document.createElement('form');
  form.className = 'msg-edit';
  form.dataset.edit = String(node.id);
  const box = document.createElement('textarea');
  box.className = 'msg-edit-box';
  box.value = node.question;
  box.rows = Math.min(8, Math.max(2, node.question.split('\n').length));
  box.setAttribute('aria-label', 'Edit the question');
  form.appendChild(box);
  const row = document.createElement('div');
  row.className = 'msg-edit-actions';
  const hint = document.createElement('span');
  hint.className = 'msg-edit-hint';
  hint.textContent = 'Asks it as a new branch beside the original · Esc cancels';
  const cancel = document.createElement('button');
  cancel.type = 'button';
  cancel.className = 'msg-edit-cancel';
  cancel.textContent = 'Cancel';
  const ask = document.createElement('button');
  ask.type = 'submit';
  ask.className = 'primary';
  ask.textContent = 'Ask';
  row.append(hint, cancel, ask);
  form.appendChild(row);
  return form;
}

/// The line under an answer: a muted "● Provider · model-id" for the model
/// that wrote it (left out for nodes from before models were recorded), and,
/// once it has finished, the ways to ask it again. Plain Retry sits in the
/// status note instead when the answer would be replaced in place.
function answerFooter(node) {
  const { provider, id } = splitModel(node.model);
  const footer = document.createElement('div');
  footer.className = `msg-model provider-${provider}`;
  if (node.id === state.activeLeaf) footer.classList.add('current');
  if (id) {
    const dot = document.createElement('span');
    dot.className = 'model-dot';
    footer.appendChild(dot);
    footer.appendChild(document.createTextNode(`${PROVIDERS[provider] || provider} · ${id}`));
  }
  if (node.status?.kind !== 'streaming') {
    const actions = document.createElement('span');
    actions.className = 'msg-actions';
    if (!canRetryInPlace(node)) actions.appendChild(retryButton(node));
    actions.appendChild(retryWithPicker(node));
    footer.appendChild(actions);
  }
  return footer;
}

/// Land the panel on the turn the user just selected: its question at the top,
/// the answer reading downward from there. Ancestors stay above, scrolled out of
/// the way but still there. Falls back to the bottom when there's no turn to
/// anchor on (empty panel).
function scrollToTurn(questionEl) {
  if (!questionEl) {
    transcript.scrollTop = transcript.scrollHeight;
    return;
  }
  // Measured rather than offsetTop: the bubbles aren't positioned, so offsetTop
  // is relative to whatever ancestor happens to be.
  const delta = questionEl.getBoundingClientRect().top - transcript.getBoundingClientRect().top;
  transcript.scrollTop += delta - 6; // small gap so it isn't flush against the edge
}

/// `scroll` picks where the rebuilt transcript lands: 'question' anchors the
/// selected node's question (what you get when clicking a card), 'bottom' keeps
/// the tail in view (used when following a streaming answer through to its
/// finished node, so the read position doesn't jump backwards), 'keep' holds the
/// current position for re-renders that don't change what's on screen.
export function renderPanel(scroll = 'question') {
  const priorScroll = transcript.scrollTop;
  transcript.innerHTML = '';
  renderComposer();
  nodeDelete.classList.toggle('hidden', state.activeLeaf == null);
  // The button only makes sense when a node is selected — it's the way OUT of a
  // thread into a fresh one. With nothing selected you're already composing a
  // new thread, so it would be a no-op.
  newThreadButton.classList.toggle('hidden', state.activeLeaf == null);

  if (state.activeLeaf == null) {
    const hint = document.createElement('div');
    hint.className = 'panel-hint';
    hint.textContent = 'Starting a new, unconnected thread. Ask a question to create its first node.';
    transcript.appendChild(hint);
    return;
  }

  let selectedQuestion = null;
  displayPath(state.activeLeaf).forEach((n) => {
    const question = n.id === state.editingNodeId ? questionEditor(n) : questionTurn(n);
    // The selected node is the last link in the chain; mark its question so it
    // reads as "this is the turn you clicked" among its ancestors.
    if (n.id === state.activeLeaf) {
      question.classList.add('current');
      question.querySelector('.message.user')?.classList.add('current');
      selectedQuestion = question;
    }
    transcript.appendChild(question);
    // Tag the in-flight bubble so streaming tokens can find it again after any
    // re-render — that's what lets the user click away and back without losing
    // the live answer. An answer that ended with no text at all shows only the
    // note saying why.
    const streaming = n.status?.kind === 'streaming';
    if (n.answer || streaming || !statusText(n.status)) {
      const answer = bubble(n.answer, 'assistant');
      if (streaming) {
        answer.classList.add('streaming');
        answer.dataset.nodeId = String(n.id);
        if (!n.answer) answer.textContent = '…';
      }
      transcript.appendChild(answer);
    }
    const note = statusNote(n);
    if (note) transcript.appendChild(note);
    // Caption each answer with the model that produced it — a thread can mix
    // models turn to turn, so this isn't derivable from the active picker.
    transcript.appendChild(answerFooter(n));
  });
  if (scroll === 'bottom') transcript.scrollTop = transcript.scrollHeight;
  else if (scroll === 'keep') transcript.scrollTop = priorScroll;
  else scrollToTurn(selectedQuestion);
}

/// Make `id` the active node (null: a new thread) and show the path to it.
export function selectNode(id, scroll = 'question') {
  const previous = state.activeLeaf;
  if (previous != null) cardById.get(previous)?.classList.remove('selected');
  state.activeLeaf = id;
  state.editingNodeId = null; // an open edit belongs to the branch on screen
  if (id != null) cardById.get(id)?.classList.add('selected');
  renderPanel(scroll);
  if (id !== previous) rememberActiveLeaf(id);
}

/// Save which node the chat is on, so the conversation reopens there. The
/// backend moves it itself when it adds or deletes a node; this is for the
/// user moving around. If it can't be saved, the conversation just reopens
/// where it was: not worth interrupting anyone for.
function rememberActiveLeaf(id) {
  const conversationId = state.currentConversationId;
  if (conversationId == null) return;
  invoke('update_conversation', { conversationId, patch: { activeLeaf: id } }).catch(() => {});
}

/// Start a new, unconnected thread: deselect so the next question becomes a
/// root node. `pos` (world coords) pins where that root lands — passed when the
/// thread is started by double-clicking empty canvas; null lays it out
/// automatically beside any existing roots.
export function startNewThread(pos = null) {
  if (state.generating) return; // can't retarget an in-flight generation
  state.newRootPos = pos;
  selectNode(null);
  nodePrompt.focus();
}

newThreadButton.addEventListener('click', () => startNewThread());
