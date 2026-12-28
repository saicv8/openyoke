// The composer: the box the next question is typed in, and the bar under it.
// Enter sends and Shift+Enter starts a new line; the box grows with what's in
// it; Send turns into Stop while an answer is written (nodes.js owns that); the
// Web toggle is saved on the conversation; and a chip says when the question
// will start a new branch beside follow-ups that are already there.
import { invoke } from './api.js';
import { nodePrompt } from './dom.js';
import { STARTERS, withStarter } from './starters.js';
import { state } from './state.js';
import { childrenOf, turnNumber } from './tree.js';

const nodeForm = document.getElementById('node-form');
const nodeSend = document.getElementById('node-send');
const webToggle = document.getElementById('web-toggle');
const branchChip = document.getElementById('branch-chip');

// --- Typing -----------------------------------------------------------------

/// Fit the box to its text. The stylesheet caps the height; past that it
/// scrolls.
function autosize() {
  nodePrompt.style.height = 'auto';
  nodePrompt.style.height = `${nodePrompt.scrollHeight}px`;
}

/// Send is there to press only when there's something to send. While an
/// answer is written it's Stop instead, and nodes.js looks after it.
export function syncSend() {
  if (state.generating) return;
  nodeSend.disabled = !nodePrompt.value.trim();
}

/// Empty the box once its question is saved on a node. Anything typed since
/// it was sent stays.
export function clearPrompt(question) {
  if (nodePrompt.value.trim() !== question.trim()) return;
  nodePrompt.value = '';
  autosize();
  syncSend();
}

nodePrompt.addEventListener('input', () => {
  autosize();
  syncSend();
});

nodePrompt.addEventListener('keydown', (event) => {
  if (event.key !== 'Enter' || event.shiftKey || event.altKey) return;
  // The Enter that confirms an input method's composition (Japanese, Chinese,
  // Korean…) isn't a send. WebKit reports it as keyCode 229 even after the
  // composition has ended, so check both.
  if (event.isComposing || event.keyCode === 229) return;
  event.preventDefault();
  // Enter never stops an answer: Stop is a button and Esc, so a stray
  // Enter while typing the next question can't cut one off.
  if (!state.generating && nodePrompt.value.trim()) nodeForm.requestSubmit();
});

// --- A new chat's suggestions ------------------------------------------------

// Each starts a question for the user to finish: nothing is sent.
document.getElementById('starters').append(
  ...STARTERS.map(({ label, text }) => {
    const chip = document.createElement('button');
    chip.type = 'button';
    chip.className = 'starter';
    chip.textContent = label;
    chip.addEventListener('click', () => {
      nodePrompt.value = withStarter(nodePrompt.value, text);
      autosize();
      syncSend();
      nodePrompt.focus();
      nodePrompt.setSelectionRange(nodePrompt.value.length, nodePrompt.value.length);
    });
    return chip;
  }),
);

// --- Web search -------------------------------------------------------------

function showWebSearch() {
  webToggle.setAttribute('aria-pressed', String(state.webSearchOn));
  webToggle.title = state.webSearchOn
    ? 'Web search is on: the question is searched for and the results are used in the answer'
    : 'Search the web and use the results in the answer (works with any model)';
}

/// Show the toggle as the opened conversation left it. Off unless it was
/// turned on there.
export function loadWebSearch(on) {
  state.webSearchOn = Boolean(on);
  showWebSearch();
}

webToggle.addEventListener('click', () => {
  state.webSearchOn = !state.webSearchOn;
  showWebSearch();
  const conversationId = state.currentConversationId;
  if (conversationId == null) return;
  // If it can't be saved, the toggle still holds for this session.
  invoke('update_conversation', {
    conversationId,
    patch: { webSearch: state.webSearchOn },
  }).catch(() => {});
});

// --- Where the question goes ------------------------------------------------

/// Say where the next question will land. Asked under a node that already
/// has a follow-up, it starts a branch beside that follow-up.
export function renderComposer() {
  const leaf = state.activeLeaf;
  const branching = leaf != null && childrenOf(state.nodeIndex, leaf).length > 0;
  branchChip.classList.toggle('hidden', !branching);
  if (branching) {
    const turn = turnNumber(state.nodeIndex, leaf);
    branchChip.textContent = `↳ New branch from turn ${turn}`;
    branchChip.title = `Turn ${turn} already has a follow-up. This question starts another one beside it.`;
  }
  if (leaf != null) nodePrompt.placeholder = 'Ask a follow-up…';
  else if (state.nodeIndex.size) nodePrompt.placeholder = 'Ask a question to start a new thread…';
  else nodePrompt.placeholder = 'Ask a question…';
}

showWebSearch();
autosize();
syncSend();
