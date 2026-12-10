// The conversation list in the sidebar, and the cache of every conversation's
// nodes.
import { invoke } from './api.js';
import { confirmDialog } from './dialogs.js';
import { statusDiv } from './dom.js';
import { fitViewport, renderGraph } from './graph.js';
import { state } from './state.js';
import { renderPanel } from './transcript.js';
import { truncate } from './util.js';

const newConversationButton = document.getElementById('new-conversation');
const conversationList = document.getElementById('conversations');

// ============================================================================
// Conversations (each conversation is a tree of nodes)
// ============================================================================

export async function loadConversations() {
  try {
    const data = await invoke('list_conversations');
    state.conversationsCache = (data.conversations || []).map((c) => ({ ...c, nodes: c.nodes || [] }));
    renderConversationList();
    if (state.conversationsCache.length) {
      openConversation(state.conversationsCache[state.conversationsCache.length - 1].id);
    } else {
      await createConversation();
    }
  } catch (error) {
    statusDiv.textContent = `Could not load conversations: ${error}`;
  }
}

export function renderConversationList() {
  conversationList.innerHTML = '';
  // Newest first (ids are monotonic, so highest id = most recently created).
  const ordered = [...state.conversationsCache].sort((a, b) => b.id - a.id);
  ordered.forEach((conversation) => {
    const item = document.createElement('div');
    item.className = 'conversation-item';
    if (conversation.id === state.currentConversationId) item.classList.add('active');
    item.addEventListener('click', () => openConversation(conversation.id));

    const title = document.createElement('span');
    title.className = 'conversation-title';
    title.textContent = conversation.title;

    const del = document.createElement('button');
    del.className = 'conversation-delete';
    del.title = 'Delete conversation';
    del.innerHTML =
      '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14M10 11v4M14 11v4"/></svg>';
    del.addEventListener('click', (event) => {
      event.stopPropagation(); // don't open the conversation
      deleteConversation(conversation.id, conversation.title);
    });

    item.appendChild(title);
    item.appendChild(del);
    conversationList.appendChild(item);
  });
}

async function deleteConversation(id, title) {
  const ok = await confirmDialog(
    `This removes “${title}” and all of its branches, and can't be undone.`,
    { title: 'Delete conversation?', confirmLabel: 'Delete' }
  );
  if (!ok) return;
  try {
    await invoke('delete_conversation', { conversationId: id });
    state.conversationsCache = state.conversationsCache.filter((c) => c.id !== id);
    if (id === state.currentConversationId) {
      // The open conversation was deleted — fall back to the newest remaining, or a fresh one.
      if (state.conversationsCache.length) {
        openConversation(state.conversationsCache[state.conversationsCache.length - 1].id);
      } else {
        await createConversation();
      }
    } else {
      renderConversationList();
    }
    statusDiv.textContent = `Deleted "${title}".`;
  } catch (error) {
    statusDiv.textContent = `Could not delete conversation: ${error}`;
  }
}

export async function createConversation() {
  try {
    const conversation = await invoke('create_conversation', { title: 'New conversation' });
    conversation.nodes = conversation.nodes || [];
    state.conversationsCache.push(conversation);
    openConversation(conversation.id);
    statusDiv.textContent = `Conversation ${conversation.id} created.`;
    return conversation;
  } catch (error) {
    statusDiv.textContent = `Could not create conversation: ${error}`;
    return null;
  }
}

/// The `titleFrom` helper used to name a conversation after its first question.
export function titleFrom(question) {
  return truncate(question, 40) || 'New conversation';
}

// --- Load / render a conversation's tree ------------------------------------

export function openConversation(id) {
  state.currentConversationId = id;
  const conversation = state.conversationsCache.find((c) => c.id === id);
  state.nodeIndex = new Map();
  (conversation && Array.isArray(conversation.nodes) ? conversation.nodes : []).forEach((n) => {
    state.nodeIndex.set(n.id, n);
  });
  state.selectedNodeId = null;
  renderGraph();
  fitViewport();
  renderPanel();
  renderConversationList(); // the active highlight already shows what's selected
}

// --- Cache patching (nodes never go through syncConversation) ---------------

export function patchNode(conversationId, node) {
  const conversation = state.conversationsCache.find((c) => c.id === conversationId);
  if (conversation) {
    if (!Array.isArray(conversation.nodes)) conversation.nodes = [];
    conversation.nodes.push(node);
  }
}

export function pruneNodes(conversationId, removedIds) {
  const set = new Set(removedIds);
  const conversation = state.conversationsCache.find((c) => c.id === conversationId);
  if (conversation && Array.isArray(conversation.nodes)) {
    conversation.nodes = conversation.nodes.filter((n) => !set.has(n.id));
  }
  if (conversationId === state.currentConversationId) {
    removedIds.forEach((id) => state.nodeIndex.delete(id));
  }
}

/// Replace the cached copy of a whole conversation (rename/create only).
export function syncConversation(updated) {
  const index = state.conversationsCache.findIndex((c) => c.id === updated.id);
  const withNodes = { ...updated, nodes: updated.nodes || (state.conversationsCache[index]?.nodes ?? []) };
  if (index >= 0) state.conversationsCache[index] = withNodes;
  else state.conversationsCache.push(withNodes);
}

newConversationButton.addEventListener('click', createConversation);
