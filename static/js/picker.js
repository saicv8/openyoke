// The model picker in the composer. Closed, it names the model and where a
// prompt to it goes ("Local", or "Cloud · Anthropic"), so that's never a
// surprise. Open, it's a popover: a search box over the models grouped by
// provider, each with what it can do, and a way to the Models page.
//
// The model chosen is saved on the conversation, and as the last one chosen,
// which is what a new conversation starts with.
import { invoke } from './api.js';
import { formatTokens } from './capabilities.js';
import { nodePrompt, statusDiv } from './dom.js';
import { allModels, filterGroups, findModel, refOf, resolveModel, whereLabel } from './modellist.js';
import { showPage } from './pages.js';
import { state } from './state.js';

const picker = document.getElementById('model-picker');
const button = document.getElementById('model-button');
const whereBadge = document.getElementById('model-where');
const nameLabel = document.getElementById('model-name');
const popover = document.getElementById('model-popover');
const search = document.getElementById('model-search');
const list = document.getElementById('model-list');
const manage = document.getElementById('model-manage');

// The model the open conversation uses, or would if it were listed. Kept
// apart from state.model so that when a missing model comes back (Ollama
// started, a key added), Refresh switches back to it.
let wanted = '';
let options = []; // the option elements on show, in order
let active = -1; // which of them the arrow keys are on

// --- Which model ---------------------------------------------------------------

/// Use the model `resolveModel` settles on, and say so if it isn't the one
/// wanted. Returns that note, or '' when there's nothing to say.
function settle() {
  const { ref, missing } = resolveModel(state.modelGroups, wanted, state.savedDefaultModel);
  state.model = ref;
  renderButton();
  if (isOpen()) renderList();
  let note = '';
  if (missing && ref) {
    note =
      missing === wanted
        ? `This conversation used ${missing}, which isn't available now. Using ${ref} instead.`
        : `${missing} isn't available now. Using ${ref} instead.`;
  }
  state.modelWarning = note;
  return note;
}

/// The models just listed. Returns a note if the model in use had to change.
export function setModelGroups(groups) {
  state.modelGroups = groups;
  return settle();
}

/// Show the model a conversation was using, or the last one chosen if it
/// hasn't used one yet.
export function useConversationModel(model) {
  wanted = model || '';
  const note = settle();
  if (note) statusDiv.textContent = note;
}

/// A question from the composer was asked with `ref`, which the backend has
/// made the conversation's model. Follow it, so a stand-in that was used
/// becomes this conversation's model here too.
export function askedWith(ref) {
  wanted = ref;
  const meta = state.conversations.find((c) => c.id === state.currentConversationId);
  if (meta) meta.model = ref;
  settle();
}

/// Choose `ref` for this conversation, and as the one new conversations
/// start with.
function choose(ref) {
  wanted = ref;
  state.savedDefaultModel = ref;
  settle();
  invoke('patch_settings', { patch: { default_model: ref } }).catch((error) => {
    statusDiv.textContent = `Could not save the model choice: ${error}`;
  });
  const conversationId = state.currentConversationId;
  if (conversationId == null) return;
  const meta = state.conversations.find((c) => c.id === conversationId);
  if (meta) meta.model = ref;
  // If it can't be saved, the conversation reopens with its old model.
  invoke('update_conversation', { conversationId, patch: { model: ref } }).catch(() => {});
}

// --- The closed picker ---------------------------------------------------------

function renderButton() {
  const entry = findModel(state.modelGroups, state.model);
  if (!entry) {
    whereBadge.hidden = true;
    nameLabel.textContent = 'No models';
    button.title = 'No models: start Ollama, or add an API key in Settings → Providers';
    button.setAttribute('aria-label', 'Model: none available');
    return;
  }
  const where = whereLabel(entry.group, entry.model);
  whereBadge.hidden = false;
  whereBadge.textContent = where;
  whereBadge.dataset.where = entry.model.local ? 'local' : 'cloud';
  nameLabel.textContent = entry.model.id;
  const goes = entry.model.local
    ? 'Your question stays on this computer.'
    : `Your question is sent to ${entry.group.label}.`;
  button.title = `${entry.model.id} · ${where}. ${goes}`;
  button.setAttribute('aria-label', `Model: ${entry.model.id}, ${where}. Change model`);
}

// --- The popover ---------------------------------------------------------------

const ICONS = {
  vision:
    '<path d="M1.5 8s2.4-4.5 6.5-4.5S14.5 8 14.5 8 12.1 12.5 8 12.5 1.5 8 1.5 8z" /><circle cx="8" cy="8" r="2" />',
  tools:
    '<path d="M10.6 2.3a3.2 3.2 0 0 0-3.8 4.3l-4.4 4.4a1.3 1.3 0 0 0 1.8 1.8l4.4-4.4a3.2 3.2 0 0 0 4.3-3.8l-1.9 1.9-1.7-.4-.4-1.7z" />',
  thinking:
    '<path d="M6.2 12.6h3.6M6.6 14.3h2.8M8 1.8a4.2 4.2 0 0 0-2.5 7.6c.4.3.7.8.7 1.3v.4h3.6v-.4c0-.5.3-1 .7-1.3A4.2 4.2 0 0 0 8 1.8z" />',
};
const CAPABILITY_NAMES = { vision: 'Vision', tools: 'Tools', thinking: 'Thinking' };

function capabilityIcon(name) {
  const icon = document.createElement('span');
  icon.className = 'model-cap';
  icon.title = CAPABILITY_NAMES[name];
  icon.innerHTML = `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name]}</svg>`;
  return icon;
}

function optionFor(group, model) {
  const ref = refOf(model);
  const option = document.createElement('div');
  option.className = 'model-option';
  option.id = `model-option-${options.length}`;
  option.setAttribute('role', 'option');
  option.setAttribute('aria-selected', String(ref === state.model));
  option.dataset.ref = ref;

  const name = document.createElement('span');
  name.className = 'model-option-name';
  name.textContent = model.id;
  option.appendChild(name);

  const caps = document.createElement('span');
  caps.className = 'model-caps';
  const said = [];
  ['vision', 'tools', 'thinking'].forEach((cap) => {
    if (!model.capabilities?.[cap]) return;
    caps.appendChild(capabilityIcon(cap));
    said.push(CAPABILITY_NAMES[cap]);
  });
  const contextWindow = model.capabilities?.contextWindow;
  if (contextWindow) {
    const size = formatTokens(contextWindow);
    const context = document.createElement('span');
    context.className = 'model-context';
    context.textContent = size;
    context.title = `${size} tokens of context`;
    caps.appendChild(context);
    said.push(`${size} context`);
  }
  option.appendChild(caps);
  // What the icons show, for screen readers.
  if (said.length) {
    const spoken = document.createElement('span');
    spoken.className = 'sr-only';
    spoken.textContent = `, ${said.join(', ')}`;
    option.appendChild(spoken);
  }

  const check = document.createElement('span');
  check.className = 'model-check';
  check.setAttribute('aria-hidden', 'true');
  check.innerHTML =
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 8.5 6.5 11.5 12.5 4.5" /></svg>';
  option.appendChild(check);

  const index = options.length;
  // Keep the focus in the search box, so the keys go on working.
  option.addEventListener('mousedown', (event) => event.preventDefault());
  option.addEventListener('mousemove', () => setActive(index));
  option.addEventListener('click', () => pick(ref));
  options.push(option);
  return option;
}

function renderList() {
  list.innerHTML = '';
  options = [];
  const shown = filterGroups(state.modelGroups, search.value);
  if (!shown.length) {
    const empty = document.createElement('div');
    empty.className = 'model-empty';
    empty.textContent = allModels(state.modelGroups).length
      ? 'No models match.'
      : 'No models yet. Start Ollama, or add an API key in Settings → Providers.';
    list.appendChild(empty);
  }
  shown.forEach((group) => {
    const section = document.createElement('div');
    section.className = 'model-group';
    section.setAttribute('role', 'group');
    const where = whereLabel(group, group.models[0]);
    section.setAttribute('aria-label', `${group.label}, ${where}`);
    const heading = document.createElement('div');
    heading.className = 'model-group-label';
    heading.setAttribute('aria-hidden', 'true');
    heading.textContent = group.label;
    const badge = document.createElement('span');
    badge.className = 'model-where';
    badge.dataset.where = group.models[0].local ? 'local' : 'cloud';
    badge.textContent = group.models[0].local ? 'Local' : 'Cloud';
    heading.appendChild(badge);
    section.appendChild(heading);
    group.models.forEach((model) => section.appendChild(optionFor(group, model)));
    list.appendChild(section);
  });
  // Start on the model in use if it's on show, else on the first.
  const current = options.findIndex((option) => option.dataset.ref === state.model);
  setActive(current >= 0 ? current : 0);
}

function setActive(index) {
  if (!options.length) {
    active = -1;
    search.removeAttribute('aria-activedescendant');
    return;
  }
  active = Math.min(options.length - 1, Math.max(0, index));
  options.forEach((option, i) => option.classList.toggle('active', i === active));
  search.setAttribute('aria-activedescendant', options[active].id);
  options[active].scrollIntoView({ block: 'nearest' });
}

function isOpen() {
  return !popover.classList.contains('hidden');
}

/// Whether the popover is open, so Esc closes it rather than stopping an
/// answer (nodes.js).
export function pickerOpen() {
  return isOpen();
}

function openPicker() {
  if (isOpen()) return;
  search.value = '';
  renderList();
  popover.classList.remove('hidden');
  button.setAttribute('aria-expanded', 'true');
  search.focus();
}

function closePicker(focus = button) {
  if (!isOpen()) return;
  popover.classList.add('hidden');
  button.setAttribute('aria-expanded', 'false');
  if (focus) focus.focus();
}

/// Choose a model from the popover, then go back to the question.
function pick(ref) {
  closePicker(nodePrompt);
  if (ref !== state.model || ref !== wanted) choose(ref);
}

button.addEventListener('click', () => (isOpen() ? closePicker() : openPicker()));
button.addEventListener('keydown', (event) => {
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault();
    openPicker();
  }
});

search.addEventListener('input', () => renderList());
search.addEventListener('keydown', (event) => {
  switch (event.key) {
    case 'ArrowDown':
      event.preventDefault();
      setActive(active + 1);
      break;
    case 'ArrowUp':
      event.preventDefault();
      setActive(active - 1);
      break;
    case 'Enter':
      // Also keeps Enter from submitting the composer's form.
      event.preventDefault();
      if (active >= 0) pick(options[active].dataset.ref);
      break;
    case 'Escape':
      event.preventDefault();
      closePicker();
      break;
    case 'Tab':
      closePicker(null); // let the focus move on
      break;
    default:
      break;
  }
});

manage.addEventListener('click', () => {
  closePicker(null);
  showPage('models');
});

// A click anywhere else closes it.
document.addEventListener('mousedown', (event) => {
  if (isOpen() && !picker.contains(event.target)) closePicker(null);
});

/// Fill a <select> with the models, grouped as in the picker. "Retry with…"
/// uses this.
export function fillModelOptions(select) {
  state.modelGroups.forEach((group) => {
    if (!group.models?.length) return;
    const optgroup = document.createElement('optgroup');
    optgroup.label = `${group.label} · ${group.models[0].local ? 'Local' : 'Cloud'}`;
    group.models.forEach((model) => {
      const option = document.createElement('option');
      option.value = refOf(model);
      option.textContent = model.id;
      optgroup.appendChild(option);
    });
    select.appendChild(optgroup);
  });
}

renderButton();
