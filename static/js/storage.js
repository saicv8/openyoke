// The storage gate (a folder is required before anything else loads) and boot.
import { invoke } from './api.js';
import { loadConversations } from './conversations.js';
import { statusDiv } from './dom.js';
import { fetchModels } from './models.js';
import { loadSettings } from './settings.js';
import { state } from './state.js';

const storagePathInput = document.getElementById('storage-path');
const changeStorageButton = document.getElementById('change-storage');

// --- Storage modal elements -------------------------------------------------
const storageModal = document.getElementById('storage-modal');
const storageInput = document.getElementById('storage-input');
const storageError = document.getElementById('storage-error');
const storageSaveButton = document.getElementById('storage-save');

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
    const saved = await invoke('set_storage_dir', { path });
    storagePathInput.value = saved;
    hideStorageModal();
    await loadEverything();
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
  await loadEverything();
}

async function loadEverything() {
  await loadSettings();
  await fetchModels();
  await loadConversations();
  // fetchModels' status line gets overwritten by the steps after it, so a
  // warning about the saved model going missing is re-asserted last — it
  // matters more than "Conversation N created."
  if (state.modelWarning) statusDiv.textContent = state.modelWarning;
}

storageSaveButton.addEventListener('click', saveStorageDir);
storageInput.addEventListener('keydown', (event) => {
  if (event.key === 'Enter') saveStorageDir();
});
changeStorageButton.addEventListener('click', async () => {
  const status = await invoke('get_storage_status');
  showStorageModal(status);
});
