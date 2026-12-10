// The Settings dialog and the settings it edits. Every field autosaves.
import { invoke } from './api.js';
import { closeConfirm, confirmOpen } from './dialogs.js';
import { modelSelect, statusDiv } from './dom.js';
import { fetchModels, renderCatalog } from './models.js';
import { state } from './state.js';

const baseUrlInput = document.getElementById('base-url');
const catalogUrlInput = document.getElementById('catalog-url');
const anthropicKeyInput = document.getElementById('anthropic-key');
const openaiKeyInput = document.getElementById('openai-key');
const openaiBaseInput = document.getElementById('openai-base');
const googleKeyInput = document.getElementById('google-key');
const systemPromptInput = document.getElementById('system-prompt');

// --- Settings dialog --------------------------------------------------------
// Every field in here autosaves as it's edited, so opening and closing the
// dialog is free — there's nothing to commit and nothing to discard.
const settingsModal = document.getElementById('settings-modal');
const settingsDialog = settingsModal.querySelector('.modal-settings');
const openSettingsButton = document.getElementById('open-settings');
const closeSettingsButton = document.getElementById('settings-close');
const settingsDoneButton = document.getElementById('settings-done');

function openSettings() {
  settingsModal.classList.remove('hidden');
  settingsDialog.focus(); // land inside the dialog without pre-selecting a field
}

function closeSettings() {
  flushAutosave(); // don't sit on a pending debounce once it's out of sight
  settingsModal.classList.add('hidden');
  openSettingsButton.focus();
}

function settingsOpen() {
  return !settingsModal.classList.contains('hidden');
}

openSettingsButton.addEventListener('click', openSettings);
closeSettingsButton.addEventListener('click', closeSettings);
settingsDoneButton.addEventListener('click', closeSettings);
settingsModal.addEventListener('click', (event) => {
  if (event.target === settingsModal) closeSettings(); // click backdrop = close
});

// Escape closes the topmost dialog. The storage gate is deliberately absent:
// it's required, so there's nothing to escape to.
document.addEventListener('keydown', (event) => {
  if (event.key !== 'Escape') return;
  if (confirmOpen()) closeConfirm(false);
  else if (settingsOpen()) closeSettings();
});

export function baseUrl() {
  return baseUrlInput.value.trim();
}

// ============================================================================
// Settings
// ============================================================================

export async function loadSettings() {
  try {
    const settings = await invoke('load_settings');
    baseUrlInput.value = settings.base_url || 'http://127.0.0.1:11434';
    catalogUrlInput.value = settings.catalog_url || '';
    anthropicKeyInput.value = settings.anthropic_key || '';
    openaiKeyInput.value = settings.openai_key || '';
    openaiBaseInput.value = settings.openai_base_url || '';
    googleKeyInput.value = settings.google_key || '';
    systemPromptInput.value = settings.system_prompt || '';
    state.savedDefaultModel = settings.default_model || '';
    modelSelect.value = state.savedDefaultModel; // re-applied by fetchModels once options exist
  } catch (error) {
    statusDiv.textContent = `Could not load settings: ${error}`;
  }
}

// --- Settings autosave ------------------------------------------------------
//
// Settings persist as they're edited; there is no Save button. Typing is
// debounced so a write happens once the user pauses rather than on every
// keystroke, and blur/Enter flushes immediately.

const AUTOSAVE_DELAY = 600;
let autosaveTimer = null;
let autosaveFollowUp = {};

async function persistSettings({ reloadModels = false, reloadCatalog = false } = {}) {
  try {
    await invoke('save_settings', {
      baseUrl: baseUrl(),
      // An empty picker (Ollama down, or no keys yet) must not wipe the stored
      // model — autosave fires far more often than the old Save button, so this
      // would otherwise erase the choice on an unrelated keystroke.
      defaultModel: modelSelect.value || state.savedDefaultModel || '',
      catalogUrl: catalogUrlInput.value.trim(),
      openaiKey: openaiKeyInput.value.trim(),
      openaiBaseUrl: openaiBaseInput.value.trim(),
      anthropicKey: anthropicKeyInput.value.trim(),
      googleKey: googleKeyInput.value.trim(),
      systemPrompt: systemPromptInput.value.trim(),
    });
    state.savedDefaultModel = modelSelect.value || state.savedDefaultModel || '';
    statusDiv.textContent = 'Settings saved.';
    // Only re-query providers when a field that changes their result moved.
    if (reloadModels) await fetchModels();
    if (reloadCatalog) await renderCatalog();
  } catch (error) {
    statusDiv.textContent = `Could not save settings: ${error}`;
  }
}

/// Queue a save. Repeated edits collapse into one write, and the reload flags
/// of everything typed during the window are merged so none are dropped.
function scheduleAutosave(options) {
  autosaveFollowUp = { ...autosaveFollowUp, ...options };
  clearTimeout(autosaveTimer);
  autosaveTimer = setTimeout(flushAutosave, AUTOSAVE_DELAY);
}

function flushAutosave() {
  clearTimeout(autosaveTimer);
  autosaveTimer = null;
  const options = autosaveFollowUp;
  autosaveFollowUp = {};
  return persistSettings(options);
}

// Persist the model as soon as it's picked. Relying on "Save settings" meant a
// switched model was lost on quit, since nothing else writes default_model.
// This uses the single-field command rather than a full save, so picking a
// model can't commit a half-typed API key sitting in another input.
modelSelect.addEventListener('change', async () => {
  state.savedDefaultModel = modelSelect.value;
  try {
    await invoke('set_default_model', { model: modelSelect.value });
    statusDiv.textContent = 'Settings saved.';
  } catch (error) {
    statusDiv.textContent = `Could not save model choice: ${error}`;
  }
});

// Every text setting autosaves. The flags say which caches a field invalidates:
// provider credentials and the Ollama URL change the model list, the catalog
// URL changes the library.
[
  [baseUrlInput, { reloadModels: true }],
  [anthropicKeyInput, { reloadModels: true }],
  [openaiKeyInput, { reloadModels: true }],
  [openaiBaseInput, { reloadModels: true }],
  [googleKeyInput, { reloadModels: true }],
  [catalogUrlInput, { reloadCatalog: true }],
  [systemPromptInput, {}],
].forEach(([input, options]) => {
  input.addEventListener('input', () => scheduleAutosave(options));
  // Leaving the field (or pressing Enter) shouldn't wait out the debounce.
  input.addEventListener('change', () => {
    scheduleAutosave(options);
    flushAutosave();
  });
});
