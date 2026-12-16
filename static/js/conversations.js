// The conversation list in the sidebar, and opening a conversation. The list
// holds metadata only; a conversation's nodes are fetched when it's opened.
import { invoke } from './api.js';
import { loadWebSearch } from './composer.js';
import { confirmDialog } from './dialogs.js';
import { statusDiv } from './dom.js';
import { fitViewport, renderGraph } from './graph.js';
import { showPage } from './pages.js';
import { useConversationModel } from './picker.js';
import { state } from './state.js';
import { renderPanel } from './transcript.js';
import { truncate } from './util.js';

const newConversationButton = document.getElementById('new-conversation');
const conversationList = document.getElementById('conversations');
const chatTitle = document.getElementById('chat-title');

// ============================================================================
// Conversations (each conversation is a tree of nodes)
// ============================================================================

export async function loadConversations() {
  try {
    const listing = await invoke('list_conversations');
    state.conversations = listing.conversations;
    renderConversationList();
    const newest = newestConversation();
    if (newest) await openConversation(newest.id);
    else await createConversation();
    // Said last so nothing above overwrites it: a file that can't be read is
    // left untouched on disk, and the user should know it's there.
    if (listing.unreadable.length) {
      const files = listing.unreadable.map((u) => u.error).join(' · ');
      statusDiv.textContent = `Couldn't read ${listing.unreadable.length} conversation file(s), left as they are: ${files}`;
    }
  } catch (error) {
    statusDiv.textContent = `Could not load conversations: ${error}`;
  }
}

/// Ids only ever grow, so the highest id is the most recently created.
function newestConversation() {
  return state.conversations.reduce((newest, c) => (!newest || c.id > newest.id ? c : newest), null);
}

export function renderConversationList() {
  conversationList.innerHTML = '';
  // Newest first (ids are monotonic, so highest id = most recently created).
  const ordered = [...state.conversations].sort((a, b) => b.id - a.id);
  ordered.forEach((conversation) => {
    const item = document.createElement('div');
    item.className = 'conversation-item';
    if (conversation.id === state.currentConversationId) item.classList.add('active');
    item.addEventListener('click', () => {
      showPage('chat');
      openConversation(conversation.id);
    });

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
  renderChatTitle();
}

/// Head the chat with the open conversation's title.
function renderChatTitle() {
  const open = state.conversations.find((c) => c.id === state.currentConversationId);
  chatTitle.textContent = open ? open.title : 'New conversation';
}

async function deleteConversation(id, title) {
  const ok = await confirmDialog(
    `This removes “${title}” and all of its branches, and can't be undone.`,
    { title: 'Delete conversation?', confirmLabel: 'Delete' }
  );
  if (!ok) return;
  try {
    await invoke('delete_conversation', { conversationId: id });
    state.conversations = state.conversations.filter((c) => c.id !== id);
    if (id === state.currentConversationId) {
      // The open conversation was deleted — fall back to the newest remaining, or a fresh one.
      const newest = newestConversation();
      if (newest) await openConversation(newest.id);
      else await createConversation();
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
    state.conversations.push(metadataOf(conversation));
    await openConversation(conversation.id, conversation);
    statusDiv.textContent = `Conversation ${conversation.id} created.`;
    return conversation;
  } catch (error) {
    statusDiv.textContent = `Could not create conversation: ${error}`;
    return null;
  }
}

/// A conversation as the sidebar keeps it: everything but its nodes.
function metadataOf(conversation) {
  const { nodes, version, ...meta } = conversation;
  return meta;
}

/// The `titleFrom` helper used to name a conversation after its first question.
export function titleFrom(question) {
  return truncate(question, 40) || 'New conversation';
}

// --- Load / render a conversation's tree ------------------------------------

// Bumped on every open, so when the user clicks through conversations faster
// than they load, only the last one clicked is shown.
let openRequest = 0;

/// Show a conversation. Its nodes are fetched unless the caller already has
/// them (a conversation that was just created).
export async function openConversation(id, loaded = null) {
  const request = ++openRequest;
  let conversation = loaded;
  if (!conversation) {
    try {
      conversation = await invoke('get_conversation', { conversationId: id });
    } catch (error) {
      // Leave the conversation that's on screen where it is.
      if (request === openRequest) statusDiv.textContent = `Could not open conversation: ${error}`;
      return;
    }
  }
  if (request !== openRequest) return; // another conversation was opened meanwhile

  state.currentConversationId = id;
  state.nodeIndex = new Map();
  conversation.nodes.forEach((n) => state.nodeIndex.set(n.id, n));
  // Back where it was left. A file from before this was saved, or whose
  // active node has gone, starts on a new thread.
  state.activeLeaf = state.nodeIndex.has(conversation.activeLeaf) ? conversation.activeLeaf : null;
  loadWebSearch(conversation.webSearch);
  useConversationModel(conversation.model);
  renderGraph();
  fitViewport();
  renderPanel();
  renderConversationList(); // the active highlight already shows what's selected
}

/// Drop deleted nodes from the open conversation. Another conversation's nodes
/// aren't held anywhere, so there's nothing to prune for it.
export function pruneNodes(conversationId, removedIds) {
  if (conversationId !== state.currentConversationId) return;
  removedIds.forEach((id) => state.nodeIndex.delete(id));
}

/// Replace a conversation's metadata in the sidebar list (after a rename).
export function syncConversation(meta) {
  const index = state.conversations.findIndex((c) => c.id === meta.id);
  if (index >= 0) state.conversations[index] = meta;
  else state.conversations.push(meta);
}

newConversationButton.addEventListener('click', () => {
  showPage('chat');
  createConversation();
});
