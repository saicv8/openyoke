// Entry point. Importing a module wires up its part of the page; this file adds
// the view tabs, which span several modules, and then boots.
import './conversations.js';
import './dialogs.js';
import { fitViewport } from './graph.js';
import { renderCatalog, renderInstalledModels } from './models.js';
import './nodes.js';
import './settings.js';
import { boot } from './storage.js';
import './transcript.js';

// ============================================================================
// View tabs
// ============================================================================

document.querySelectorAll('.tab').forEach((tab) => {
  tab.addEventListener('click', () => {
    document.querySelectorAll('.tab').forEach((t) => t.classList.remove('active'));
    tab.classList.add('active');
    const view = tab.dataset.view;
    document.getElementById('view-graph').classList.toggle('hidden', view !== 'graph');
    document.getElementById('view-models').classList.toggle('hidden', view !== 'models');
    if (view === 'graph') {
      fitViewport();
    } else if (view === 'models') {
      renderInstalledModels();
      renderCatalog();
    }
  });
});

boot();
