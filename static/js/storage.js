// The storage gate (a folder is required before anything else loads) and boot.
import { invoke } from './api.js';
import { loadConversations } from './conversations.js';
import { statusDiv } from './dom.js';
import { fetchModels } from './models.js';
import { loadSettings } from './settings.js';
import { state } from './state.js';

// --- Settings → Storage -----------------------------------------------------
const storagePathInput = document.getElementById('storage-path');
const changeStorageButton = document.getElementById('change-storage');
const changeStorageError = document.getElementById('change-storage-error');

// --- Storage modal elements -------------------------------------------------
const storageModal = document.getElementById('storage-modal');
const storageInput = document.getElementById('storage-input');
const storageError = document.getElementById('storage-error');
const storageSaveButton = document.getElementById('storage-save');
const storageBrowseButton = document.getElementById('storage-browse');

// ============================================================================
// Storage gate (required before anything else loads)
// ============================================================================

function showStorageModal(status) {
  storageInput.value = status.path || '';
  storageError.textContent = status.message || '';
  storageModal.classList.remove('hidden');
  storageInput.focus();
}

function hideStorageModal() {
  storageModal.classList.add('hidden');
}

async function saveStorageDir() {
  const path = storageInput.value.trim();
  storageError.textContent = '';
  try {
    await invoke('set_storage_dir', { path });
    hideStorageModal();
    // Check the folder the way startup does, so one from an older version is
    // upgraded before it's read (or the modal comes back saying why it can't be).
    await boot();
  } catch (error) {
    storageError.textContent = String(error);
  }
}

export async function boot() {
  let status;
  try {
    status = await invoke('get_storage_status');
  } catch (error) {
    statusDiv.textContent = `Storage check failed: ${error}`;
    return;
  }
  if (!status.configured || !status.valid) {
    showStorageModal(status);
    return;
  }
  storagePathInput.value = status.path;
  state.storageNotice = status.notice || '';
  await loadEverything();
}

async function loadEverything() {
  await loadSettings();
  await fetchModels();
  await loadConversations();
  // The steps above each overwrite the status line, so anything the user must
  // see once (a finished upgrade, the saved model going missing) is said last:
  // it matters more than "Conversation N created."
  const notes = [state.storageNotice, state.modelWarning].filter(Boolean);
  if (notes.length) statusDiv.textContent = notes.join(' ');
  state.storageNotice = '';
}

storageSaveButton.addEventListener('click', saveStorageDir);
storageInput.addEventListener('keydown', (event) => {
  if (event.key === 'Enter') saveStorageDir();
});
// The system's folder picker. Null if the user cancelled; throws if it
// couldn't open.
async function pickFolder() {
  try {
    return await invoke('pick_folder');
  } catch (error) {
    throw new Error(`Couldn't open the folder picker: ${error}`);
  }
}

storageBrowseButton.addEventListener('click', async () => {
  try {
    const path = await pickFolder();
    if (!path) return;
    storageInput.value = path;
    storageError.textContent = '';
  } catch (error) {
    storageError.textContent = error.message;
  }
});

// Switch to another folder from Settings, then load it the way startup does.
changeStorageButton.addEventListener('click', async () => {
  changeStorageError.textContent = '';
  try {
    const path = await pickFolder();
    if (!path || path === storagePathInput.value) return;
    await invoke('set_storage_dir', { path });
  } catch (error) {
    changeStorageError.textContent = error.message || String(error);
    return;
  }
  await boot();
});
