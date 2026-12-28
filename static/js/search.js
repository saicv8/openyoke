// The search palette: ⌘K (Ctrl+K elsewhere) or the sidebar's Search. The
// backend does the searching (find.rs); a hit opens its conversation at the
// node that matched. Before anything is typed it lists recent conversations,
// so it doubles as a quick way to switch.
import { invoke } from './api.js';
import { openConversation } from './conversations.js';
import { confirmOpen } from './dialogs.js';
import { nodePrompt } from './dom.js';
import { revealActiveNode } from './graph.js';
import { markWords } from './highlight-words.js';
import { closeMenu } from './menu.js';
import { showPage } from './pages.js';
import { byRecency } from './recents.js';
import { state } from './state.js';
import { selectNode } from './transcript.js';

const modal = document.getElementById('search-modal');
const input = document.getElementById('search-input');
const results = document.getElementById('search-results');
const note = document.getElementById('search-note');
const openButton = document.getElementById('nav-search');
const storageModal = document.getElementById('storage-modal');

const isMac = /mac/i.test(navigator.platform);
const SEARCH_DELAY = 120;
const RECENT = 8;
const MAX_HITS = 50; // as find.rs

let hits = [];
let active = -1;
let timer = null;
let latest = 0; // the newest search; answers to older ones are dropped
let waiting = false; // for the results of what's in the box
let goWhenReady = false; // Enter was pressed while waiting
let cameFrom = null; // what had the focus, to give it back

/// Whether the palette is open, so Esc closes it rather than stopping an
/// answer (nodes.js).
export function searchOpen() {
  return !modal.classList.contains('hidden');
}

function openSearch() {
  // The storage gate has to be answered first, and so does a confirmation.
  if (searchOpen() || confirmOpen() || !storageModal.classList.contains('hidden')) return;
  closeMenu(false);
  cameFrom = document.activeElement;
  input.value = '';
  modal.classList.remove('hidden');
  input.focus();
  showRecent();
}

function closeSearch(refocus = true) {
  clearTimeout(timer);
  latest += 1;
  waiting = false;
  goWhenReady = false;
  modal.classList.add('hidden');
  if (refocus && cameFrom?.isConnected) cameFrom.focus();
  cameFrom = null;
}

// --- Results --------------------------------------------------------------------

function showRecent() {
  const recent = [...state.conversations].sort(byRecency).slice(0, RECENT);
  show(recent.map(({ id, title }) => ({ conversationId: id, nodeId: null, title, snippet: '' })), '');
  note.textContent = recent.length ? '' : 'No conversations yet.';
}

async function search() {
  const query = input.value.trim();
  const request = ++latest;
  if (!query) {
    showRecent();
    return;
  }
  try {
    const found = await invoke('search_conversations', { query });
    if (request !== latest) return;
    show(found, query);
    if (!found.length) note.textContent = 'No matches.';
    else if (found.length >= MAX_HITS) note.textContent = `The first ${MAX_HITS} matches. Add a word to narrow them down.`;
    else note.textContent = '';
  } catch (error) {
    if (request !== latest) return;
    show([], '');
    note.textContent = `Could not search: ${error}`;
  }
}

/// `text` with the words of the query marked.
function marked(className, text, query) {
  const line = document.createElement('div');
  line.className = className;
  markWords(text, query).forEach((piece) => {
    if (!piece.match) {
      line.append(piece.text);
      return;
    }
    const mark = document.createElement('mark');
    mark.textContent = piece.text;
    line.appendChild(mark);
  });
  return line;
}

function show(found, query) {
  hits = found;
  waiting = false;
  results.replaceChildren(
    ...found.map((hit, index) => {
      const row = document.createElement('div');
      row.className = 'palette-hit';
      row.id = `search-hit-${index}`;
      row.setAttribute('role', 'option');
      row.appendChild(marked('palette-title', hit.title, query));
      if (hit.snippet) row.appendChild(marked('palette-snippet', hit.snippet, query));
      row.addEventListener('mousemove', () => setActive(index, false));
      row.addEventListener('click', () => go(hit));
      return row;
    }),
  );
  results.scrollTop = 0;
  setActive(0);
  if (goWhenReady && hits.length) go(hits[0]);
  goWhenReady = false;
}

function setActive(index, scroll = true) {
  active = hits.length ? Math.min(hits.length - 1, Math.max(0, index)) : -1;
  [...results.children].forEach((row, i) => {
    row.classList.toggle('active', i === active);
    row.setAttribute('aria-selected', String(i === active));
  });
  if (active < 0) {
    input.removeAttribute('aria-activedescendant');
    return;
  }
  input.setAttribute('aria-activedescendant', results.children[active].id);
  if (scroll) results.children[active].scrollIntoView({ block: 'nearest' });
}

/// Open a hit: its conversation, at the node that matched, with the graph
/// panned to it. A title opens the conversation where it was left.
async function go(hit) {
  closeSearch(false);
  showPage('chat');
  // The one on screen is kept as it is: an answer may be streaming into it.
  const here = hit.conversationId === state.currentConversationId || (await openConversation(hit.conversationId));
  if (here && hit.nodeId != null && state.nodeIndex.has(hit.nodeId)) {
    selectNode(hit.nodeId);
    revealActiveNode();
  }
  nodePrompt.focus();
}

// --- Events ---------------------------------------------------------------------

input.addEventListener('input', () => {
  clearTimeout(timer);
  waiting = true;
  goWhenReady = false;
  timer = setTimeout(search, input.value.trim() ? SEARCH_DELAY : 0);
});

modal.addEventListener('keydown', (event) => {
  if (event.isComposing || event.keyCode === 229) return; // an input method's own keys
  if (event.key === 'Escape') closeSearch();
  else if (event.key === 'ArrowDown') setActive(active + 1 < hits.length ? active + 1 : 0);
  else if (event.key === 'ArrowUp') setActive(active > 0 ? active - 1 : hits.length - 1);
  else if (event.key === 'Enter') {
    // Typed and entered in one go: the rows on show are for something else.
    if (waiting) goWhenReady = true;
    else if (hits[active]) go(hits[active]);
  } else if (event.key !== 'Tab') return; // Tab stays here: the box is the only stop
  event.preventDefault();
  event.stopPropagation(); // Esc also leaves a page (pages.js)
});

modal.addEventListener('mousedown', (event) => {
  if (event.target === modal) closeSearch();
  if (event.target !== input) event.preventDefault(); // keep the focus in the box
});

openButton.addEventListener('click', openSearch);
document.addEventListener('keydown', (event) => {
  // Not Ctrl+K on a Mac: that deletes to the end of the line in a text box.
  const held = isMac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  if (!held || event.altKey || event.shiftKey || event.key.toLowerCase() !== 'k') return;
  event.preventDefault();
  if (searchOpen()) closeSearch();
  else openSearch();
});

if (!isMac) document.getElementById('search-keys').textContent = 'Ctrl+K';
