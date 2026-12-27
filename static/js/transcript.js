// The chat: the path from the root to the active node, read top to bottom.
import { renderAnswer } from './answer.js';
import { invoke } from './api.js';
import { renderComposer } from './composer.js';
import { newThreadButton, nodeDelete, nodePrompt, transcript } from './dom.js';
import { followActiveNode } from './graph.js';
import { icon } from './icons.js';
import { SAFE_LINK_SCHEME } from './markdown.js';
import { fillModelOptions } from './picker.js';
import { greeting } from './starters.js';
import { state } from './state.js';
import { toastError } from './toast.js';
import { descendLatest, siblingsOf } from './tree.js';
import { PROVIDERS, splitModel } from './util.js';

// --- The active node and its path ------------------------------------------

const chatArea = document.getElementById('chat-area');

/// What a conversation with nothing in it shows, over the centred composer.
function welcome() {
  const hero = document.createElement('div');
  hero.className = 'welcome';
  const logo = document.createElement('img');
  logo.src = 'logo.png';
  logo.alt = '';
  logo.width = 56;
  logo.height = 56;
  const words = document.createElement('p');
  words.className = 'welcome-words';
  words.textContent = `${greeting(new Date().getHours())}. What's on your mind?`;
  hero.append(logo, words);
  return hero;
}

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
  node.setAttribute('role', 'article');
  node.setAttribute('aria-label', role === 'user' ? 'Your question' : 'Answer');
  // Assistant answers are markdown; render them. User text stays literal.
  if (role === 'assistant' && text) renderAnswer(node, text);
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

// --- Message actions ---------------------------------------------------------

/// A small icon button for a message. Its label is its tooltip and its name.
function iconButton(className, iconName, label) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = `msg-icon ${className}`;
  button.title = label;
  button.setAttribute('aria-label', label);
  button.innerHTML = icon(iconName);
  return button;
}

/// Copy a question or an answer, as typed and as written (the answer's
/// markdown, not the rendered page).
function copyButton(node, what) {
  const button = iconButton('msg-copy', 'copy', what === 'question' ? 'Copy the question' : 'Copy the answer');
  button.dataset.copy = String(node.id);
  button.dataset.what = what;
  return button;
}

/// Retry: ask the question again with the same model and options. nodes.js
/// handles the click, in place or as a sibling (see canRetryInPlace). In the
/// status note it's a word, so a failed answer says plainly what to do; in
/// the actions under an answer it's an icon.
function retryButton(node, compact = false) {
  const words = canRetryInPlace(node)
    ? 'Ask this question again in its place, with the same model'
    : 'Ask this question again beside this answer, with the same model. This answer stays.';
  const retry = compact ? iconButton('msg-retry', 'retry', words) : document.createElement('button');
  if (!compact) {
    retry.type = 'button';
    retry.className = 'msg-retry';
    retry.textContent = 'Retry';
    retry.title = words;
  }
  retry.dataset.retry = String(node.id);
  retry.disabled = state.generating;
  return retry;
}

/// "Retry with…": the models the picker offers, grouped the same way. Picking
/// one asks the question again with that model. It's a native menu, laid
/// invisibly over a ▾ (or over "Retry with ▾" when plain Retry is elsewhere),
/// so it keeps the system's menu and keyboard handling.
function retryWith(node, alone) {
  const more = document.createElement('span');
  more.className = `msg-retry-more${alone ? ' alone' : ''}`;
  more.innerHTML = `${alone ? '<span>Retry with</span>' : ''}${icon('chevron')}`;
  const picker = document.createElement('select');
  picker.className = 'msg-retry-with';
  picker.dataset.retry = String(node.id);
  picker.setAttribute('aria-label', 'Retry with another model');
  more.title = canRetryInPlace(node)
    ? 'Ask this question again in its place, with another model'
    : 'Ask this question again beside this answer, with another model. This answer stays.';
  const prompt = document.createElement('option');
  prompt.value = '';
  prompt.textContent = 'Retry with…';
  prompt.disabled = true;
  picker.appendChild(prompt);
  fillModelOptions(picker);
  picker.selectedIndex = 0;
  picker.disabled = state.generating;
  more.appendChild(picker);
  return more;
}

/// ‹ n/m › for a turn that was asked more than once (retried, or edited), or
/// a thread root among several. Each version is the same place in the
/// conversation answered another way; switching shows that version's
/// latest branch. Null when the turn has no siblings.
function siblingSwitcher(node) {
  const siblings = siblingsOf(state.nodeIndex, node.id);
  if (siblings.length < 2) return null;
  const at = siblings.findIndex((sibling) => sibling.id === node.id);
  const switcher = document.createElement('span');
  switcher.className = 'msg-siblings';
  switcher.dataset.node = String(node.id);
  switcher.setAttribute('role', 'group');
  switcher.setAttribute('aria-label', `Version ${at + 1} of ${siblings.length} of this turn`);
  const step = (direction, target, label) => {
    const button = iconButton(`msg-sibling ${direction}`, direction, label);
    if (target) button.dataset.go = String(target.id);
    else button.disabled = true;
    return button;
  };
  const count = document.createElement('span');
  count.className = 'msg-siblings-count';
  count.textContent = `${at + 1}/${siblings.length}`;
  count.setAttribute('aria-hidden', 'true');
  switcher.append(
    step('prev', siblings[at - 1], 'Previous version'),
    count,
    step('next', siblings[at + 1], 'Next version')
  );
  return switcher;
}

/// The web sources an answer used, numbered the way it cites them. Each is
/// a link when its address is one a link may go to.
function sourceChips(node) {
  if (!node.citations?.length) return null;
  const row = document.createElement('div');
  row.className = 'msg-sources';
  row.setAttribute('role', 'group');
  row.setAttribute('aria-label', 'Sources');
  [...node.citations]
    .sort((a, b) => a.n - b.n)
    .forEach((citation) => {
      const linkable = SAFE_LINK_SCHEME.test(citation.url);
      const chip = document.createElement(linkable ? 'a' : 'span');
      chip.className = 'source-chip';
      if (linkable) chip.href = citation.url; // opened in the browser by links.js
      chip.title = [citation.title, citation.url].filter(Boolean).join('\n');
      const number = document.createElement('span');
      number.className = 'source-n';
      number.textContent = String(citation.n);
      const name = document.createElement('span');
      name.className = 'source-name';
      name.textContent = siteName(citation.url) || citation.title || citation.url;
      chip.append(number, name);
      row.appendChild(chip);
    });
  return row;
}

/// "example.com" from a source's address, or '' if it isn't one.
function siteName(url) {
  try {
    return new URL(url).hostname.replace(/^www\./, '');
  } catch {
    return '';
  }
}

/// A question in the transcript, with Copy and Edit beside it (shown on the
/// turn you're on, and on others while the pointer or keyboard is there).
/// nodes.js handles Edit; this file handles Copy.
function questionTurn(node) {
  const turn = document.createElement('div');
  turn.className = 'turn-question';
  const actions = document.createElement('span');
  actions.className = 'msg-question-actions';
  const edit = iconButton(
    'msg-edit-open',
    'edit',
    'Edit this question and ask it as a new branch. The original stays. (↑ in an empty box edits the last one.)'
  );
  edit.dataset.edit = String(node.id);
  edit.disabled = state.generating;
  actions.append(copyButton(node, 'question'), edit);
  turn.appendChild(actions);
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

/// The line under an answer: ‹ n/m › if the turn has other versions, a
/// muted "● Provider · model-id" for the model that wrote it (left out for
/// nodes from before models were recorded), and, once it has finished, its
/// actions: Copy, Retry ▾, and Branch on any turn but the last. Plain Retry
/// sits in the status note instead when the answer would be replaced in place.
function answerFooter(node) {
  const { provider, id } = splitModel(node.model);
  const footer = document.createElement('div');
  footer.className = `msg-model provider-${provider}`;
  if (node.id === state.activeLeaf) footer.classList.add('current');
  const switcher = siblingSwitcher(node);
  if (switcher) footer.appendChild(switcher);
  if (id) {
    const caption = document.createElement('span');
    caption.className = 'msg-caption';
    const dot = document.createElement('span');
    dot.className = 'model-dot';
    caption.appendChild(dot);
    caption.appendChild(document.createTextNode(`${PROVIDERS[provider] || provider} · ${id}`));
    footer.appendChild(caption);
  }
  if (node.status?.kind !== 'streaming') {
    const actions = document.createElement('span');
    actions.className = 'msg-actions';
    if (node.answer) actions.appendChild(copyButton(node, 'answer'));
    const split = document.createElement('span');
    split.className = 'msg-retry-split';
    const inPlace = canRetryInPlace(node);
    if (!inPlace) split.appendChild(retryButton(node, true));
    split.appendChild(retryWith(node, inPlace));
    actions.appendChild(split);
    if (node.id !== state.activeLeaf) {
      const branch = iconButton('msg-branch', 'branch', 'Ask a new question from here, as a new branch. What came after stays.');
      branch.dataset.branch = String(node.id);
      actions.appendChild(branch);
    }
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

  const empty = state.nodeIndex.size === 0;
  chatArea.classList.toggle('empty', empty);
  if (empty) {
    transcript.appendChild(welcome());
    return;
  }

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
      answer.dataset.nodeId = String(n.id);
      if (streaming) {
        answer.classList.add('streaming');
        answer.setAttribute('aria-busy', 'true');
        if (!n.answer) answer.textContent = '…';
      }
      transcript.appendChild(answer);
    }
    const note = statusNote(n);
    if (note) transcript.appendChild(note);
    const sources = sourceChips(n);
    if (sources) transcript.appendChild(sources);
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
  state.activeLeaf = id;
  state.editingNodeId = null; // an open edit belongs to the branch on screen
  followActiveNode(previous);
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

// --- Copy, Branch, and switching versions ----------------------------------------

/// Show a Copy button as done for a moment.
function showCopied(button) {
  const label = button.getAttribute('aria-label');
  button.classList.add('copied');
  button.innerHTML = icon('check');
  button.title = 'Copied';
  button.setAttribute('aria-label', 'Copied');
  setTimeout(() => {
    button.classList.remove('copied');
    button.innerHTML = icon('copy');
    button.title = label;
    button.setAttribute('aria-label', label);
  }, 1500);
}

async function copy(button) {
  const node = state.nodeIndex.get(Number(button.dataset.copy));
  if (!node) return;
  const text = button.dataset.what === 'question' ? node.question : node.answer;
  try {
    await invoke('copy_text', { text });
    showCopied(button);
  } catch (error) {
    toastError(`Could not copy: ${error}`);
  }
}

/// Show another version of a turn, down to its latest branch. The turns above
/// are the same, so the place on screen is kept; the focus goes back to the
/// switcher, for anyone stepping through with the keyboard.
function switchTo(button) {
  const direction = button.classList.contains('prev') ? 'prev' : 'next';
  const target = Number(button.dataset.go);
  selectNode(descendLatest(state.nodeIndex, target), 'keep');
  const again = transcript.querySelector(`.msg-siblings[data-node="${target}"] .msg-sibling.${direction}`);
  (again && !again.disabled ? again : transcript.querySelector(`.msg-siblings[data-node="${target}"] .msg-sibling:not(:disabled)`))?.focus();
}

/// Copy a code block's code, as written. The button says so for a moment.
async function copyCode(button) {
  const code = button.closest('.code-block')?.querySelector('pre code');
  if (!code) return;
  try {
    await invoke('copy_text', { text: code.textContent });
  } catch (error) {
    toastError(`Could not copy: ${error}`);
    return;
  }
  const label = button.querySelector('.code-copy-label');
  button.classList.add('copied');
  button.setAttribute('aria-label', 'Copied');
  button.querySelector('svg').outerHTML = icon('check');
  if (label) label.textContent = 'Copied';
  setTimeout(() => {
    button.classList.remove('copied');
    button.setAttribute('aria-label', 'Copy code');
    button.querySelector('svg').outerHTML = icon('copy');
    if (label) label.textContent = 'Copy';
  }, 1500);
}

transcript.addEventListener('click', (event) => {
  const codeCopy = event.target.closest('.code-copy');
  if (codeCopy) {
    copyCode(codeCopy);
    return;
  }
  const copyClicked = event.target.closest('.msg-copy');
  if (copyClicked) {
    copy(copyClicked);
    return;
  }
  const branch = event.target.closest('.msg-branch');
  if (branch) {
    selectNode(Number(branch.dataset.branch));
    nodePrompt.focus();
    return;
  }
  const step = event.target.closest('.msg-sibling');
  if (step && !step.disabled) switchTo(step);
});
