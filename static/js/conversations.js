// The conversation list in the sidebar, and opening a conversation. The list
// holds metadata only; a conversation's nodes are fetched when it's opened.
import { invoke } from './api.js';
import { loadWebSearch } from './composer.js';
import { confirmDialog } from './dialogs.js';
import { statusDiv } from './dom.js';
import { fitViewport, renderGraph } from './graph.js';
import { icon } from './icons.js';
import { closeMenu, openMenu } from './menu.js';
import { showPage } from './pages.js';
import { useConversationModel } from './picker.js';
import { byRecency, groupConversations } from './recents.js';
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

/// The conversation to land on when none is chosen: the last one updated.
function newestConversation() {
  return [...state.conversations].sort(byRecency)[0] || null;
}

// The day the list was last grouped for. Overnight, "Today" goes stale.
let groupedOn = '';
// The row being renamed, if any: { id, input }. The input outlives a
// re-render, so an answer finishing meanwhile doesn't lose what's typed.
let renaming = null;
let rendering = false;
// The conversation whose menu is open, if any.
let menuFor = null;

/// Whether a title is being edited, so Esc cancels that rather than stopping
/// an answer (nodes.js).
export function renamingConversation() {
  return renaming !== null;
}

export function renderConversationList() {
  // Every row is rebuilt, so note where the focus was and put it back.
  const focused = document.activeElement;
  const focusedRow = conversationList.contains(focused) ? focused.closest('.conversation-item') : null;
  const typing = renaming && focused === renaming.input;
  const selection = typing && [renaming.input.selectionStart, renaming.input.selectionEnd];

  // Moving the title field to its new row blurs it; that isn't the user leaving it.
  rendering = true;
  const list = document.createDocumentFragment();
  groupConversations(state.conversations).forEach(({ label, conversations }) => {
    const section = document.createElement('section');
    section.className = 'conversation-group';
    section.setAttribute('aria-label', label);
    const heading = document.createElement('h3');
    heading.className = 'sidebar-heading';
    heading.textContent = label;
    section.appendChild(heading);
    conversations.forEach((conversation) => section.appendChild(rowFor(conversation)));
    list.appendChild(section);
  });
  conversationList.replaceChildren(list);
  rendering = false;
  groupedOn = new Date().toDateString();

  if (typing) {
    renaming.input.focus({ preventScroll: true });
    renaming.input.setSelectionRange(...selection);
  } else if (focusedRow) {
    const part = focused.classList.contains('conversation-more') ? '.conversation-more' : '.conversation-open';
    rowPart(Number(focusedRow.dataset.id), part)?.focus({ preventScroll: true });
  }
  renderChatTitle();
}

/// The element matching `selector` in a conversation's row.
function rowPart(id, selector) {
  return conversationList.querySelector(`.conversation-item[data-id="${id}"] ${selector}`);
}

function rowFor(conversation) {
  const { id, title } = conversation;
  const item = document.createElement('div');
  item.className = 'conversation-item';
  item.dataset.id = id;
  item.classList.toggle('active', id === state.currentConversationId);
  if (renaming?.id === id) {
    item.appendChild(renaming.input);
    return item;
  }

  const open = document.createElement('button');
  open.type = 'button';
  open.className = 'conversation-open';
  open.textContent = title;
  open.title = title;
  if (id === state.currentConversationId) open.setAttribute('aria-current', 'true');
  open.addEventListener('click', () => {
    showPage('chat');
    openConversation(id);
  });

  const more = document.createElement('button');
  more.type = 'button';
  more.className = 'conversation-more';
  more.title = 'More';
  more.setAttribute('aria-label', `More for “${title}”`);
  more.setAttribute('aria-haspopup', 'menu');
  more.setAttribute('aria-expanded', String(menuFor === id));
  more.innerHTML = icon('more');
  // Before the menu's own "click elsewhere" handler, so a second click on the
  // button closes the menu instead of closing and reopening it.
  more.addEventListener('mousedown', (event) => {
    if (menuFor === id) event.stopPropagation();
  });
  more.addEventListener('click', () => {
    if (menuFor === id) closeMenu();
    else openRowMenu(more, conversation);
  });

  item.append(open, more);
  return item;
}

function openRowMenu(button, { id, title, starred }) {
  const items = [
    { label: starred ? 'Unstar' : 'Star', run: () => setStarred(id, !starred) },
    { label: 'Rename', run: () => startRename(id) },
    { label: 'Move to project', soon: 'v0.4' },
    { label: 'Delete', danger: true, run: () => deleteConversation(id, title) },
  ];
  openMenu(button, `Actions for “${title}”`, items, (refocus) => {
    menuFor = null;
    // Looked up again: the row may have been re-rendered while it was open.
    const more = rowPart(id, '.conversation-more');
    more?.setAttribute('aria-expanded', 'false');
    if (refocus) more?.focus();
  });
  menuFor = id;
  button.setAttribute('aria-expanded', 'true');
}

async function setStarred(id, starred) {
  try {
    syncConversation(await invoke('update_conversation', { conversationId: id, patch: { starred } }));
    renderConversationList();
  } catch (error) {
    statusDiv.textContent = `Could not ${starred ? 'star' : 'unstar'} conversation: ${error}`;
  }
}

// --- Renaming, in the row ---------------------------------------------------

function startRename(id) {
  const conversation = state.conversations.find((c) => c.id === id);
  if (!conversation) return;
  const input = document.createElement('input');
  input.type = 'text';
  input.className = 'conversation-rename';
  input.value = conversation.title;
  input.setAttribute('aria-label', 'Conversation title');
  input.addEventListener('keydown', (event) => {
    if (event.isComposing) return; // Enter and Esc belong to the input method
    if (event.key === 'Enter') {
      event.preventDefault();
      finishRename(true, true);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation(); // Esc also leaves a page (pages.js)
      finishRename(false, true);
    }
  });
  // Clicking elsewhere keeps what was typed. Switching to another app isn't
  // leaving the field.
  input.addEventListener('blur', () => {
    if (!rendering && document.hasFocus()) finishRename(true, false);
  });
  renaming = { id, input };
  renderConversationList();
  input.focus();
  input.select();
}

/// Close the title field, saving it if `save`. A blank or unchanged title
/// changes nothing. `refocus` puts the focus back on the row.
async function finishRename(save, refocus) {
  if (!renaming) return;
  const { id, input } = renaming;
  renaming = null;
  const conversation = state.conversations.find((c) => c.id === id);
  const old = conversation?.title;
  const title = input.value.replace(/\s+/g, ' ').trim();
  const changed = save && conversation && title && title !== old;
  if (changed) conversation.title = title; // shown at once, put back if it can't be saved
  // Only this row is redrawn. Leaving the field by pressing the mouse on
  // another row would otherwise replace that row before its click arrives.
  if (conversation) input.closest('.conversation-item')?.replaceWith(rowFor(conversation));
  renderChatTitle();
  if (refocus) rowPart(id, '.conversation-open')?.focus();
  if (!changed) return;
  try {
    // From the user, so an automatic title never replaces it.
    const patch = { title, titleSource: 'user' };
    const meta = await invoke('update_conversation', { conversationId: id, patch });
    syncConversation(meta);
    // An automatic title can land just before this one is saved.
    if (rowPart(id, '.conversation-open')?.textContent !== meta.title) renderConversationList();
  } catch (error) {
    const meta = state.conversations.find((c) => c.id === id);
    if (meta) meta.title = old;
    renderConversationList();
    statusDiv.textContent = `Could not rename conversation: ${error}`;
  }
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
/// them (a conversation that was just created). Returns whether it's on screen:
/// not if it couldn't be read, or another was opened meanwhile.
export async function openConversation(id, loaded = null) {
  const request = ++openRequest;
  let conversation = loaded;
  if (!conversation) {
    try {
      conversation = await invoke('get_conversation', { conversationId: id });
    } catch (error) {
      // Leave the conversation that's on screen where it is.
      if (request === openRequest) statusDiv.textContent = `Could not open conversation: ${error}`;
      return false;
    }
  }
  if (request !== openRequest) return false; // another conversation was opened meanwhile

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
  return true;
}

/// Drop deleted nodes from the open conversation. Another conversation's nodes
/// aren't held anywhere, so there's nothing to prune for it.
export function pruneNodes(conversationId, removedIds) {
  if (conversationId !== state.currentConversationId) return;
  removedIds.forEach((id) => state.nodeIndex.delete(id));
}

/// A question was asked in a conversation, or nodes deleted from it. The backend
/// has dated it now; do the same here, so it moves up the list.
export function touchConversation(id) {
  const meta = state.conversations.find((c) => c.id === id);
  if (!meta) return;
  meta.updatedAt = Date.now();
  renderConversationList();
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

// Left open overnight, yesterday's conversations would still say Today.
window.addEventListener('focus', () => {
  if (groupedOn && groupedOn !== new Date().toDateString()) renderConversationList();
});
