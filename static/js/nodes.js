// Asking a question (which creates a child of the selected node), stopping
// the answer, asking one again or edited, and deleting nodes.
import { announceAnswer, announceEnd, announceStart } from './announce.js';
import { renderAnswer } from './answer.js';
import { Channel, invoke } from './api.js';
import {
  createConversation,
  pruneNodes,
  renamingConversation,
  renderConversationList,
  syncConversation,
  titleFrom,
  touchConversation,
} from './conversations.js';
import { clearPrompt, syncSend } from './composer.js';
import { confirmDialog, confirmOpen } from './dialogs.js';
import { newThreadButton, nodeDelete, nodePrompt, transcript } from './dom.js';
import {
  addNodeCard,
  drawEdge,
  focusActiveCard,
  graphHasFocus,
  placeChild,
  refreshNodeCard,
  renderGraph,
  setCardAnswer,
  syncFolds,
} from './graph.js';
import { menuOpen } from './menu.js';
import { currentPage } from './pages.js';
import { askedWith, pickerOpen } from './picker.js';
import { baseUrl } from './settings.js';
import { searchOpen } from './search.js';
import { shortcutsOpen } from './shortcuts.js';
import { state } from './state.js';
import { dismissToast, toast, toastError } from './toast.js';
import { canRetryInPlace, renderPanel, selectNode } from './transcript.js';

const nodeForm = document.getElementById('node-form');
const nodeSend = document.getElementById('node-send');

// The generation running now, so Stop can name it: its id, and whether Stop
// has been asked for. Null when nothing is generating.
let running = null;

function setGenerating(generating) {
  state.generating = generating;
  if (generating) state.editingNodeId = null; // started events re-render the panel
  // While an answer streams, Send becomes Stop. The box stays open, so the
  // next question can be written meanwhile; it just can't be sent yet.
  nodeSend.disabled = false;
  nodeSend.classList.toggle('generating', generating);
  const label = generating ? 'Stop, keeping what it has written (Esc)' : 'Send (Enter)';
  nodeSend.title = label;
  nodeSend.setAttribute('aria-label', label);
  nodeDelete.disabled = generating;
  newThreadButton.disabled = generating;
  document.querySelectorAll('.msg-retry, .msg-retry-with, .msg-edit-open').forEach((control) => {
    control.disabled = generating;
  });
  syncSend();
}

/// Put a node the backend sent on screen, or bring the one there up to date.
/// Only for the conversation on screen: another one's nodes aren't held.
function showNode(conversationId, node) {
  if (conversationId !== state.currentConversationId) return;
  const shown = state.nodeIndex.get(node.id);
  if (shown) {
    // The card may have been dragged or folded meanwhile; what it is now wins.
    Object.assign(shown, node, { x: shown.x, y: shown.y, collapsed: shown.collapsed });
    refreshNodeCard(shown);
    return;
  }
  addNodeCard(node);
  const parent = node.parentId != null ? state.nodeIndex.get(node.parentId) : null;
  if (parent) drawEdge(parent, node);
  syncFolds(); // its parent may need a fold toggle now
}

/// Ask the backend to stop `generation`. It answers false when the generation
/// isn't registered yet; the `started` event asks again in that case.
function cancel(generation) {
  invoke('cancel_generation', { generationId: generation.id }).catch((error) => {
    toastError(`Could not stop: ${error}`);
  });
}

/// Stop the answer being written. What it has written so far is kept, and the
/// node is saved as stopped.
function stopGenerating() {
  if (!running || running.stopping) return;
  running.stopping = true;
  nodeSend.disabled = true;
  toast('Stopping…', { kind: 'progress', key: 'answer' });
  cancel(running);
}

/// Send a question to the backend and follow its answer as it streams. The
/// backend saves the node before anything else (the `started` event), so from
/// then on it's a real node on the canvas, whatever happens to the reply.
///
/// `retryOf` asks that unfinished node again in place, keeping its id and
/// position. `siblingOf` asks that node's question again as a new node beside
/// it, at `pos`. Otherwise a new node with `question` goes under `parentId` at
/// `pos`. The model and options default to what the composer has chosen.
async function send({
  conversationId,
  parentId,
  question,
  pos,
  retryOf = null,
  siblingOf = null,
  model = state.model,
  options = { webSearch: state.webSearchOn },
}) {
  const typed = retryOf == null && siblingOf == null; // a new question from the composer
  // Asked with the composer's model (a new question, or an edit), as opposed
  // to a retry: the backend makes this the conversation's model.
  const fromComposer = retryOf == null && (siblingOf == null || question.trim() !== '');
  const wasEmpty = typed && state.nodeIndex.size === 0;
  // The conversation's only question, asked for the first time or again.
  const onlyQuestion = wasEmpty || (retryOf != null && state.nodeIndex.size === 1);
  const generation = { id: crypto.randomUUID(), stopping: false };
  running = generation;
  setGenerating(true);
  announceStart();
  if (options.webSearch) toast('Searching the web…', { kind: 'progress', key: 'answer' });

  let nodeId = retryOf;
  let answer = '';
  let started = false; // the backend saved the node
  let settled = false; // the final node is on screen; later events are stale
  let repaintQueued = false;

  /// Show the final node. Called by the `finished`/`failed` event and again
  /// when the command returns, whichever comes first.
  const settle = (node) => {
    if (settled) return;
    settled = true;
    showNode(conversationId, node);
    if (conversationId !== state.currentConversationId) {
      announceEnd(node.status);
      return;
    }
    // Stay at the tail they were reading if they're still on this node;
    // otherwise don't move their view.
    renderPanel(state.activeLeaf === node.id ? 'bottom' : 'keep');
    const answerBox = transcript.querySelector(`.message.assistant[data-node-id="${node.id}"]`);
    if (answerBox) announceAnswer(answerBox, true);
    announceEnd(node.status);
  };

  // Repaint the answer at most once per frame. Markdown renders live, and
  // only the block still being written is redone; partial markdown (an
  // unclosed ** or $) shows literally until it closes.
  const repaint = () => {
    repaintQueued = false;
    if (settled || conversationId !== state.currentConversationId) return;
    // Looked up each time: reopening the conversation replaces its nodes.
    const node = state.nodeIndex.get(nodeId);
    if (!node) return;
    node.answer = answer;
    setCardAnswer(nodeId, answer);
    // Re-query rather than holding a reference: renderPanel() rebuilds the
    // transcript, so a captured element can be stale by now.
    const live = transcript.querySelector(`.message.assistant.streaming[data-node-id="${nodeId}"]`);
    if (live) {
      if (answer) {
        renderAnswer(live, answer);
        announceAnswer(live);
      } else live.textContent = '…';
      transcript.scrollTop = transcript.scrollHeight;
    }
  };

  const channel = new Channel();
  channel.onmessage = (event) => {
    if (settled) return;
    switch (event.event) {
      case 'started':
        started = true;
        nodeId = event.node.id;
        // The question is on its node now, whatever happens to the answer.
        if (typed) clearPrompt(question);
        if (fromComposer && conversationId === state.currentConversationId) askedWith(model);
        touchConversation(conversationId);
        showNode(conversationId, event.node);
        if (conversationId === state.currentConversationId) selectNode(nodeId);
        // Stop was pressed before the backend had registered the generation.
        if (generation.stopping) cancel(generation);
        break;
      case 'textDelta':
        if (!answer && !generation.stopping) dismissToast('answer'); // the search is over
        answer += event.text;
        if (!repaintQueued) {
          repaintQueued = true;
          requestAnimationFrame(repaint);
        }
        break;
      case 'finished':
      case 'failed':
        settle(event.node);
        break;
      default:
        break; // usage, and events this build doesn't show yet
    }
  };

  try {
    const node = await invoke('send_message', {
      baseUrl: baseUrl(),
      request: {
        generationId: generation.id,
        conversationId,
        parentId,
        question,
        model,
        options,
        x: pos.x,
        y: pos.y,
        retryOf,
        siblingOf,
      },
      channel,
    });
    settle(node);
    // The chat says how it ended, for anyone looking at it.
    const away = conversationId !== state.currentConversationId || currentPage() !== 'chat';
    if (away && node.status?.kind === 'failed') toastError(`Could not generate: ${node.status.error}`);

    if (wasEmpty) {
      // An automatic title: the backend keeps a title the user chose instead.
      const renamed = await invoke('update_conversation', {
        conversationId,
        patch: { title: titleFrom(question), titleSource: 'auto' },
      });
      syncConversation(renamed);
      renderConversationList();
    }
    // Not waited for: the next question can be asked meanwhile.
    if (onlyQuestion && node.status.kind === 'complete') nameConversation(conversationId);
  } catch (error) {
    toastError(`Could not generate: ${error}`);
    // Refused before anything was saved: nothing changed, and a new question
    // stays in the box to try again. Saved, but its answer couldn't be: say
    // so on the node.
    const shown = started && conversationId === state.currentConversationId && state.nodeIndex.get(nodeId);
    if (shown) settle({ ...shown, answer, status: { kind: 'failed', error: String(error) } });
  } finally {
    running = null;
    dismissToast('answer');
    setGenerating(false);
  }
}

/// Have the chat's model title the conversation. The start of the question
/// stays as its title if titles are turned off or the model can't, and a
/// title the user typed is never replaced: the backend sees to all three.
async function nameConversation(conversationId) {
  try {
    const meta = await invoke('generate_title', { baseUrl: baseUrl(), conversationId });
    if (!meta || !state.conversations.some((c) => c.id === conversationId)) return;
    syncConversation(meta);
    renderConversationList();
  } catch {
    // It has a title already; not worth interrupting anyone for.
  }
}

/// Ask a new question under the selected node (or start a thread).
async function askNext(question) {
  if (state.generating) return;
  question = question.trim();
  if (!question) return;

  if (state.currentConversationId == null) {
    const created = await createConversation();
    if (!created) return;
  }
  const parentId = state.activeLeaf; // may be null (virtual root)
  // A root started by double-clicking the canvas lands where it was clicked;
  // otherwise fall back to automatic layout. Consume it either way.
  const pos = parentId == null && state.newRootPos ? state.newRootPos : placeChild(parentId);
  state.newRootPos = null;
  await send({ conversationId: state.currentConversationId, parentId, question, pos });
}

/// Ask a node's question again, with the same options and with `model`, or
/// the model that answered it. An unfinished answer with nothing under it is
/// replaced in place; any other gets a new sibling beside it, so the original
/// survives and the two can be compared.
async function retry(nodeId, model = null) {
  if (state.generating) return;
  const node = state.nodeIndex.get(nodeId);
  if (!node) return;
  const again = {
    conversationId: state.currentConversationId,
    parentId: node.parentId,
    question: node.question,
    // Nodes from before models were recorded fall back to the picker's.
    model: model || node.model || state.model,
    options: { webSearch: Boolean(node.options?.webSearch) },
  };
  if (canRetryInPlace(node)) {
    await send({ ...again, pos: { x: node.x, y: node.y }, retryOf: node.id });
  } else {
    // No question: the backend asks the original's, and knows it for a retry
    // rather than an edit, so the conversation keeps its model.
    await send({ ...again, question: '', pos: placeChild(node.parentId), siblingOf: node.id });
  }
}

// --- Editing a question ----------------------------------------------------

/// Open a question in the transcript for editing.
function startEdit(nodeId) {
  if (state.generating || !state.nodeIndex.has(nodeId)) return;
  state.editingNodeId = nodeId;
  renderPanel('keep');
  const box = transcript.querySelector('.msg-edit-box');
  if (box) {
    box.focus();
    box.setSelectionRange(box.value.length, box.value.length);
  }
}

/// Close the editor, changing nothing.
function cancelEdit() {
  if (state.editingNodeId == null) return;
  state.editingNodeId = null;
  renderPanel('keep');
  nodePrompt.focus();
}

/// Ask the edited question as a new node beside the original, with the model
/// and options the composer has chosen, as for any new question. The
/// original and its branch stay as they are. An unchanged question changes
/// nothing (Retry asks the same question again).
async function submitEdit(nodeId, text) {
  const node = state.nodeIndex.get(nodeId);
  const question = text.trim();
  if (!node || !question || state.generating) return;
  if (question === node.question.trim()) {
    cancelEdit();
    return;
  }
  state.editingNodeId = null;
  await send({
    conversationId: state.currentConversationId,
    parentId: node.parentId,
    question,
    pos: placeChild(node.parentId),
    siblingOf: node.id,
  });
}

async function deleteSelectedNode() {
  if (state.generating) return; // don't race a delete against a generation
  if (state.activeLeaf == null) return;
  const node = state.nodeIndex.get(state.activeLeaf);
  if (!node) return;
  const ok = await confirmDialog('This deletes the node and all of its follow-ups.', {
    title: 'Delete node?',
    confirmLabel: 'Delete',
  });
  if (!ok) return;

  const convId = state.currentConversationId;
  const parentId = node.parentId;
  const fromGraph = graphHasFocus(); // deleted with the keyboard: stay on the graph
  try {
    const result = await invoke('delete_node', { conversationId: convId, nodeId: state.activeLeaf });
    pruneNodes(convId, result.removedIds);
    touchConversation(convId);
    if (convId === state.currentConversationId) {
      state.activeLeaf = null;
      renderGraph();
      // Land on the parent, else any surviving node. Leaving nothing selected
      // while the canvas still has nodes would re-expose root-level creation,
      // which is only allowed on an empty canvas.
      let next = parentId != null && state.nodeIndex.has(parentId) ? parentId : null;
      if (next == null && state.nodeIndex.size > 0) next = Math.max(...state.nodeIndex.keys());
      selectNode(next);
      if (fromGraph) focusActiveCard();
    }
  } catch (error) {
    toastError(`Could not delete node: ${error}`);
  }
}

nodeForm.addEventListener('submit', (event) => {
  event.preventDefault();
  if (state.generating) stopGenerating(); // the button reads Stop meanwhile
  else askNext(nodePrompt.value);
});
// Esc stops an answer, unless a dialog, another page, the model picker, a
// conversation's menu or its title field, the search palette or the list of
// shortcuts is open: then Esc closes that, in the file each belongs to. Listening on window
// in the capture phase runs this first, while the dialog is still there to see.
window.addEventListener('keydown', (event) => {
  if (event.key !== 'Escape' || !state.generating) return;
  if (confirmOpen() || currentPage() !== 'chat' || pickerOpen()) return;
  if (menuOpen() || renamingConversation() || searchOpen() || shortcutsOpen()) return;
  event.preventDefault();
  stopGenerating();
}, true);
nodeDelete.addEventListener('click', deleteSelectedNode);
transcript.addEventListener('click', (event) => {
  const button = event.target.closest('.msg-retry');
  if (button) retry(Number(button.dataset.retry));
});
transcript.addEventListener('click', (event) => {
  const open = event.target.closest('.msg-edit-open');
  if (open) startEdit(Number(open.dataset.edit));
  if (event.target.closest('.msg-edit-cancel')) cancelEdit();
});
transcript.addEventListener('submit', (event) => {
  const form = event.target.closest('.msg-edit');
  if (!form) return;
  event.preventDefault();
  submitEdit(Number(form.dataset.edit), form.querySelector('.msg-edit-box').value);
});
transcript.addEventListener('keydown', (event) => {
  if (!event.target.closest('.msg-edit-box')) return;
  if (event.key === 'Escape') {
    event.preventDefault();
    cancelEdit();
  } else if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
    event.preventDefault();
    event.target.closest('.msg-edit').requestSubmit();
  }
});
// ↑ in an empty composer opens the last question on screen for editing.
nodePrompt.addEventListener('keydown', (event) => {
  if (event.key !== 'ArrowUp' || event.shiftKey || event.altKey || event.metaKey || event.ctrlKey) return;
  if (nodePrompt.value !== '' || state.generating || state.activeLeaf == null) return;
  event.preventDefault();
  startEdit(state.activeLeaf);
});
transcript.addEventListener('change', (event) => {
  const picker = event.target.closest('.msg-retry-with');
  if (picker?.value) retry(Number(picker.dataset.retry), picker.value);
});
