// Asking a question (which creates a child of the selected node) and deleting
// nodes.
import { Channel, invoke } from './api.js';
import {
  createConversation,
  pruneNodes,
  renderConversationList,
  syncConversation,
  titleFrom,
} from './conversations.js';
import { confirmDialog } from './dialogs.js';
import { modelSelect, newThreadButton, nodeDelete, nodePrompt, statusDiv, transcript } from './dom.js';
import {
  addNodeCard,
  cardById,
  clearPendingNode,
  drawEdge,
  PENDING_ID,
  placeChild,
  renderGraph,
} from './graph.js';
import { renderMarkdown } from './markdown.js';
import { baseUrl } from './settings.js';
import { state } from './state.js';
import { renderPanel, selectNode } from './transcript.js';
import { truncate } from './util.js';

const nodeForm = document.getElementById('node-form');
const nodeSend = document.getElementById('node-send');
const webToggle = document.getElementById('web-toggle');

// --- Ask next (create a child of the selected node) -------------------------

async function askNext(question) {
  if (state.generating) return;
  question = question.trim();
  if (!question) return;

  if (state.currentConversationId == null) {
    const created = await createConversation();
    if (!created) return;
  }

  const convId = state.currentConversationId;
  const parentId = state.selectedNodeId; // may be null (virtual root)
  const model = modelSelect.value;
  const wasEmpty = state.nodeIndex.size === 0;
  // A root started by double-clicking the canvas lands where it was clicked;
  // otherwise fall back to automatic layout. Consume it either way.
  const pos = parentId == null && state.newRootPos ? state.newRootPos : placeChild(parentId);
  state.newRootPos = null;

  state.generating = true;
  nodeSend.disabled = true;
  nodePrompt.disabled = true;
  nodeDelete.disabled = true;
  newThreadButton.disabled = true;
  statusDiv.textContent = state.webSearchOn ? 'Searching the web…' : 'Generating…';

  // Put a placeholder card on the canvas straight away, so the pending answer
  // is visible in the graph rather than living only in the side panel.
  state.pendingNode = { id: PENDING_ID, parentId, question, answer: '', model, x: pos.x, y: pos.y };
  addNodeCard(state.pendingNode);
  cardById.get(PENDING_ID)?.classList.add('pending');
  if (parentId != null) {
    const parent = state.nodeIndex.get(parentId);
    if (parent) drawEdge(parent, state.pendingNode);
  }
  selectNode(PENDING_ID); // renders the question + an empty streaming bubble

  // Accumulate tokens and repaint at most once per frame (markdown live-renders;
  // partial markdown just shows literally until it closes).
  let acc = '';
  let renderQueued = false;
  const channel = new Channel();
  channel.onmessage = (chunk) => {
    if (chunk.content) acc += chunk.content;
    // Set only on the final chunk, and only when the reply ended early. Shown
    // right away so the user isn't left wondering why the text stopped; the
    // saved node carries the same reason for later.
    if (chunk.error) {
      statusDiv.textContent = `Reply cut off — ${chunk.error}.`;
      if (state.pendingNode) state.pendingNode.status = { kind: 'truncated', reason: chunk.error };
    }
    if (renderQueued) return;
    renderQueued = true;
    requestAnimationFrame(() => {
      renderQueued = false;
      if (!state.pendingNode) return; // generation ended (or the user switched away)
      state.pendingNode.answer = acc;

      const preview = cardById.get(PENDING_ID)?.querySelector('.gnode-a');
      if (preview) preview.textContent = truncate(acc, 140) || '…';

      // Re-query rather than holding a reference: renderPanel() rebuilds the
      // transcript, so a captured element can be stale by now.
      const live = transcript.querySelector('.message.assistant.streaming');
      if (live) {
        live.innerHTML = renderMarkdown(acc) || '…';
        transcript.scrollTop = transcript.scrollHeight;
      }
    });
  };

  try {
    const node = await invoke('create_node', {
      baseUrl: baseUrl(),
      conversationId: convId,
      parentId,
      question,
      model,
      webSearch: state.webSearchOn,
      x: pos.x,
      y: pos.y,
      channel,
    });

    // Carry over a placeholder the user dragged while it was streaming, so the
    // finished card doesn't jump back to where the request started.
    const movedTo = state.pendingNode && (state.pendingNode.x !== pos.x || state.pendingNode.y !== pos.y)
      ? { x: state.pendingNode.x, y: state.pendingNode.y }
      : null;
    if (movedTo) {
      node.x = movedTo.x;
      node.y = movedTo.y;
    }

    // Only touch the canvas if the user hasn't switched conversations.
    if (convId === state.currentConversationId) {
      const wasFollowingPending = state.selectedNodeId === PENDING_ID;
      clearPendingNode();
      addNodeCard(node);
      if (node.parentId != null) {
        const parent = state.nodeIndex.get(node.parentId);
        if (parent) drawEdge(parent, node);
      }
      // Follow through to the finished node only if the user was still watching
      // it stream. If they clicked over to another card mid-generation, leave
      // them where they are rather than yanking the panel away.
      // Stay at the tail they were reading — anchoring back on the question
      // would scroll the finished answer they were watching out of view.
      if (wasFollowingPending) selectNode(node.id, 'bottom');
      else renderPanel('keep'); // they're on another node; don't move their view
    }

    if (movedTo) {
      invoke('update_node_position', { conversationId: convId, nodeId: node.id, ...movedTo })
        .catch((error) => { statusDiv.textContent = `Could not save position: ${error}`; });
    }

    if (wasEmpty) {
      // An automatic title: the backend keeps a title the user chose instead.
      const renamed = await invoke('update_conversation', {
        conversationId: convId,
        patch: { title: titleFrom(question), titleSource: 'auto' },
      });
      syncConversation(renamed);
      renderConversationList();
    }

    nodePrompt.value = '';
    // Don't overwrite the cut-off notice with "Done." — it wasn't.
    statusDiv.textContent = node.status.kind === 'truncated'
      ? `Reply cut off — ${node.status.reason}.`
      : 'Done.';
  } catch (error) {
    // Keep the question in the box so the user can retry; roll the transcript
    // back to its pre-ask state (drops the half-streamed bubble).
    statusDiv.textContent = `Could not generate: ${error}`;
    const wasFollowingPending = state.selectedNodeId === PENDING_ID;
    clearPendingNode();
    if (wasFollowingPending) {
      // Fall back to the node we were branching from (or any surviving node)
      // rather than dropping the user into a blank new-thread they didn't ask
      // for. Starting a new thread is now an explicit action (button /
      // double-click), so this stays a helpful default, not a hard rule.
      state.selectedNodeId = parentId != null && state.nodeIndex.has(parentId) ? parentId : null;
      if (state.selectedNodeId == null && state.nodeIndex.size > 0) {
        state.selectedNodeId = Math.max(...state.nodeIndex.keys());
      }
      cardById.get(state.selectedNodeId)?.classList.add('selected');
    }
    if (convId === state.currentConversationId) renderPanel();
  } finally {
    clearPendingNode(); // no-op on the paths that already cleared it
    state.generating = false;
    nodeSend.disabled = false;
    nodePrompt.disabled = false;
    nodeDelete.disabled = false;
    newThreadButton.disabled = false;
  }
}

async function deleteSelectedNode() {
  if (state.generating) return; // don't race a delete against an in-flight create_node
  if (state.selectedNodeId == null) return;
  const node = state.nodeIndex.get(state.selectedNodeId);
  if (!node) return;
  const ok = await confirmDialog('This deletes the node and all of its follow-ups.', {
    title: 'Delete node?',
    confirmLabel: 'Delete',
  });
  if (!ok) return;

  const convId = state.currentConversationId;
  const parentId = node.parentId;
  try {
    const result = await invoke('delete_node', { conversationId: convId, nodeId: state.selectedNodeId });
    pruneNodes(convId, result.removedIds);
    if (convId === state.currentConversationId) {
      state.selectedNodeId = null;
      renderGraph();
      // Land on the parent, else any surviving node. Leaving nothing selected
      // while the canvas still has nodes would re-expose root-level creation,
      // which is only allowed on an empty canvas.
      let next = parentId != null && state.nodeIndex.has(parentId) ? parentId : null;
      if (next == null && state.nodeIndex.size > 0) next = Math.max(...state.nodeIndex.keys());
      selectNode(next);
    }
    statusDiv.textContent = `Deleted ${result.removedIds.length} node(s).`;
  } catch (error) {
    statusDiv.textContent = `Could not delete node: ${error}`;
  }
}

nodeForm.addEventListener('submit', (event) => {
  event.preventDefault();
  askNext(nodePrompt.value);
});
nodeDelete.addEventListener('click', deleteSelectedNode);
webToggle.addEventListener('click', () => {
  state.webSearchOn = !state.webSearchOn;
  webToggle.classList.toggle('active', state.webSearchOn);
  webToggle.title = state.webSearchOn
    ? 'Web search is ON — results are searched and used in the answer'
    : 'Search the web and use the results in the answer (works with any model)';
});
webToggle.classList.toggle('active', state.webSearchOn); // reflect the default-on state
