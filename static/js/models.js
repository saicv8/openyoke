// The Models page: installed models, pulling new ones, and the library
// catalog. Also fills the composer's model picker, and says in the sidebar
// whether Ollama answered.
import { Channel, invoke } from './api.js';
import { capabilityLabels } from './capabilities.js';
import { confirmDialog } from './dialogs.js';
import { modelSelect, statusDiv } from './dom.js';
import { onPage } from './pages.js';
import { baseUrl } from './settings.js';
import { state } from './state.js';

const ollamaStatus = document.getElementById('ollama-status');
const ollamaState = document.getElementById('ollama-state');

// --- Models page elements ---------------------------------------------------
const refreshButton = document.getElementById('refresh-models');
const installedModelsDiv = document.getElementById('installed-models');
const pullForm = document.getElementById('pull-form');
const pullNameInput = document.getElementById('pull-name');
const pullProgress = document.getElementById('pull-progress');
const pullLabel = document.getElementById('pull-label');
const pullBar = document.getElementById('pull-bar');
const catalogDiv = document.getElementById('catalog');
const catalogSource = document.getElementById('catalog-source');
const catalogSearch = document.getElementById('catalog-search');

// Installed Ollama models by name, as `list_all_models` describes them.
let installed = new Map();

// ============================================================================
// Models page
// ============================================================================

/// Show in the sidebar whether Ollama answered the last listing.
function showOllama(reachable) {
  const url = baseUrl();
  ollamaStatus.dataset.state = reachable ? 'connected' : 'unreachable';
  ollamaStatus.title = reachable
    ? `Ollama is running at ${url}`
    : `Can't reach Ollama at ${url}. Start Ollama, or check its URL in Settings → Providers.`;
  ollamaState.textContent = reachable ? ': connected' : ': not reachable';
}

export async function fetchModels() {
  statusDiv.textContent = 'Loading models...';
  state.modelWarning = '';
  try {
    const data = await invoke('list_all_models', { baseUrl: baseUrl() });
    const groups = data.groups || [];

    // Ollama models feed the Models tab and the catalog's "installed" checks.
    const ollama = groups.find((g) => g.provider === 'ollama');
    showOllama(Boolean(ollama && ollama.reachable));
    installed = new Map(((ollama && ollama.models) || []).map((model) => [model.id, model]));

    const desired = modelSelect.value || state.savedDefaultModel;
    modelSelect.innerHTML = '';
    let total = 0;
    groups.forEach((group) => {
      if (!group.models || !group.models.length) return;
      const optgroup = document.createElement('optgroup');
      optgroup.label = group.label;
      group.models.forEach((model) => {
        const option = document.createElement('option');
        option.value = `${group.provider}:${model.id}`; // e.g. anthropic:claude-…
        option.textContent = model.id;
        optgroup.appendChild(option);
        total += 1;
      });
      modelSelect.appendChild(optgroup);
    });
    // Restore the saved choice. Assigning a value with no matching <option>
    // silently blanks the select, so check before trusting it.
    if (desired) modelSelect.value = desired;
    const restored = modelSelect.value === desired;
    if (!restored && total) modelSelect.selectedIndex = 0;

    const providers = groups.filter((g) => g.models && g.models.length).length;
    if (!total) {
      statusDiv.textContent = 'No models. Start Ollama or add an API key, then Refresh.';
    } else if (desired && !restored) {
      // Don't fail silently: the previous model is gone (uninstalled, or its
      // provider lost its API key) and we've moved them onto another one.
      state.modelWarning = `"${desired}" is no longer available — switched to ${modelSelect.value}.`;
      statusDiv.textContent = state.modelWarning;
      state.savedDefaultModel = modelSelect.value;
      invoke('patch_settings', { patch: { default_model: modelSelect.value } }).catch(() => {});
    } else {
      statusDiv.textContent = `Loaded ${total} models across ${providers} provider(s).`;
    }
  } catch (error) {
    statusDiv.textContent = `Could not load models: ${error}`;
    showOllama(false);
  }
}

function formatBytes(bytes) {
  if (!bytes) return '';
  const gb = bytes / 1e9;
  return gb >= 1 ? `${gb.toFixed(1)} GB` : `${(bytes / 1e6).toFixed(0)} MB`;
}

export async function renderInstalledModels() {
  await fetchModels();
  installedModelsDiv.innerHTML = '';
  if (!installed.size) {
    installedModelsDiv.innerHTML = '<p class="meta">No models installed yet. Download one below.</p>';
    return;
  }
  const data = await invoke('list_models', { baseUrl: baseUrl() });
  (data.models || []).forEach((model) => {
    const item = document.createElement('div');
    item.className = 'installed-item';

    const info = document.createElement('div');
    const name = document.createElement('div');
    name.textContent = model.name;
    const meta = document.createElement('div');
    meta.className = 'meta';
    // e.g. "4.9 GB · Tools · 128K context"
    const capabilities = installed.get(model.name)?.capabilities;
    meta.textContent = [formatBytes(model.size), ...capabilityLabels(capabilities)]
      .filter(Boolean)
      .join(' · ');
    info.appendChild(name);
    info.appendChild(meta);

    const del = document.createElement('button');
    del.className = 'danger';
    del.textContent = 'Delete';
    del.addEventListener('click', () => deleteModel(model.name));

    item.appendChild(info);
    item.appendChild(del);
    installedModelsDiv.appendChild(item);
  });
}

async function deleteModel(name) {
  const ok = await confirmDialog(`This removes the downloaded weights for ${name}.`, {
    title: 'Delete model?',
    confirmLabel: 'Delete',
  });
  if (!ok) return;
  try {
    await invoke('delete_model', { baseUrl: baseUrl(), model: name });
    statusDiv.textContent = `Deleted ${name}.`;
    await renderInstalledModels();
    await renderCatalog();
  } catch (error) {
    statusDiv.textContent = `Could not delete ${name}: ${error}`;
  }
}

function showPullProgress(label, percent) {
  pullProgress.classList.remove('hidden');
  pullLabel.textContent = label;
  if (percent == null) pullBar.removeAttribute('value');
  else pullBar.value = percent;
}

async function pullModel(model) {
  if (!model) return;
  showPullProgress(`Starting ${model}...`, null);
  const channel = new Channel();
  channel.onmessage = (msg) => {
    if (msg.error) {
      showPullProgress(`Error: ${msg.error}`, null);
      return;
    }
    let percent = null;
    if (msg.total && msg.completed != null) percent = Math.floor((msg.completed / msg.total) * 100);
    const suffix = percent != null ? ` — ${percent}%` : '';
    showPullProgress(msg.done ? `${model} ready.` : `${msg.status}${suffix}`, percent);
  };
  try {
    await invoke('pull_model', { baseUrl: baseUrl(), model, channel });
    showPullProgress(`${model} downloaded.`, 100);
    await renderInstalledModels();
    await renderCatalog();
    statusDiv.textContent = `Downloaded ${model}.`;
  } catch (error) {
    showPullProgress(`Error: ${error}`, null);
  }
}

pullForm.addEventListener('submit', (event) => {
  event.preventDefault();
  const model = pullNameInput.value.trim();
  if (model) {
    pullModel(model);
    pullNameInput.value = '';
  }
});

let catalogModels = [];

export async function renderCatalog() {
  catalogDiv.innerHTML = '<p class="meta">Loading library…</p>';
  let data;
  try {
    data = await invoke('fetch_catalog');
  } catch (error) {
    catalogDiv.innerHTML = `<p class="meta">Could not load library: ${error}</p>`;
    return;
  }
  catalogModels = data.models || [];
  catalogSource.textContent =
    data.source === 'live' ? '(live · ollama.com)' : data.source === 'remote' ? '(remote)' : '(bundled)';
  renderCatalogCards(catalogSearch.value.trim());
}

function renderCatalogCards(query) {
  const q = (query || '').toLowerCase();
  const models = q
    ? catalogModels.filter(
        (m) =>
          (m.name || '').toLowerCase().includes(q) ||
          (m.description || '').toLowerCase().includes(q) ||
          (m.tags || []).some((t) => String(t).toLowerCase().includes(q))
      )
    : catalogModels;

  catalogDiv.innerHTML = '';
  if (!models.length) {
    catalogDiv.innerHTML = `<p class="meta">${catalogModels.length ? 'No models match your search.' : 'No models found.'}</p>`;
    return;
  }

  models.forEach((model) => {
    const card = document.createElement('div');
    card.className = 'catalog-card';

    const title = document.createElement('h3');
    title.textContent = model.title || model.name;

    const publisher = document.createElement('div');
    publisher.className = 'publisher';
    publisher.textContent = model.publisher || '';

    const desc = document.createElement('div');
    desc.className = 'desc';
    desc.textContent = model.description || '';

    const chips = document.createElement('div');
    chips.className = 'tag-chips';
    (model.tags || []).forEach((tag) => {
      const chip = document.createElement('span');
      chip.className = 'tag-chip';
      chip.textContent = tag;
      chips.appendChild(chip);
    });

    const variants = document.createElement('div');
    variants.className = 'variant-row';
    (model.variants || []).forEach((variant) => {
      const btn = document.createElement('button');
      const have = installed.has(variant.tag);
      btn.className = have ? 'variant-btn installed' : 'variant-btn';
      const label = variant.size ? `${variant.label} · ${variant.size}` : variant.label;
      btn.textContent = have ? `✓ ${variant.label}` : label;
      if (!have) btn.addEventListener('click', () => pullModel(variant.tag));
      variants.appendChild(btn);
    });

    card.appendChild(title);
    if (model.publisher) card.appendChild(publisher);
    card.appendChild(desc);
    card.appendChild(chips);
    card.appendChild(variants);
    catalogDiv.appendChild(card);
  });
}

catalogSearch.addEventListener('input', () => renderCatalogCards(catalogSearch.value.trim()));

refreshButton.addEventListener('click', fetchModels);
onPage('shown', 'models', () => {
  renderInstalledModels();
  renderCatalog();
});
