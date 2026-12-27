// The keyboard shortcuts, in a dialog: "?" anywhere but a text box, ⌘/ (Ctrl+/)
// from anywhere, or the button at the foot of the sidebar.
import { closeModal, confirmOpen, openModal } from './dialogs.js';
import { closeMenu } from './menu.js';
import { searchOpen } from './search.js';

const modal = document.getElementById('shortcuts-modal');
const list = document.getElementById('shortcuts-list');
const storageModal = document.getElementById('storage-modal');

const isMac = /mac/i.test(navigator.platform);
const mod = isMac ? '⌘' : 'Ctrl';

const GROUPS = [
  ['Anywhere', [
    [[mod, 'K'], 'Search every conversation'],
    [[mod, 'B'], 'Show or hide the sidebar'],
    [[mod, 'J'], 'Go to the graph, or back to the question box'],
    [[mod, '/'], 'Show these shortcuts (? works too, outside a text box)'],
    [['Esc'], 'Stop the answer, or close what’s open'],
  ]],
  ['Asking', [
    [['Enter'], 'Send'],
    [['Shift', 'Enter'], 'New line'],
    [['↑'], 'In an empty box, edit the last question'],
    [[mod, 'Enter'], 'Ask an edited question'],
  ]],
  ['On the graph', [
    [['↑'], 'The question before'],
    [['↓'], 'The latest follow-up'],
    [['←'], 'The card to the left, in another branch'],
    [['→'], 'The card to the right, in another branch'],
    [['Enter'], 'Ask, carrying on from the end of this branch'],
    [['B'], 'Branch: ask from this very card'],
    [['Space'], 'Fold the follow-ups away, or show them'],
    [['Delete'], 'Delete the card and everything after it'],
  ]],
];

GROUPS.forEach(([name, shortcuts]) => {
  const heading = document.createElement('h3');
  heading.textContent = name;
  const rows = document.createElement('dl');
  shortcuts.forEach(([keys, what]) => {
    const row = document.createElement('div');
    const term = document.createElement('dt');
    keys.forEach((key) => {
      const cap = document.createElement('kbd');
      cap.textContent = key;
      term.append(cap, ' ');
    });
    const meaning = document.createElement('dd');
    meaning.textContent = what;
    row.append(term, meaning);
    rows.appendChild(row);
  });
  list.append(heading, rows);
});

/// Whether the list is showing, so Esc closes it rather than stopping an
/// answer (nodes.js).
export function shortcutsOpen() {
  return !modal.classList.contains('hidden');
}

function openShortcuts() {
  if (shortcutsOpen() || confirmOpen() || searchOpen() || !storageModal.classList.contains('hidden')) return;
  closeMenu(false);
  openModal(modal, document.getElementById('shortcuts-close'));
}

const closeShortcuts = () => closeModal(modal);

document.getElementById('shortcuts-close').addEventListener('click', closeShortcuts);
document.getElementById('open-shortcuts').addEventListener('click', openShortcuts);
modal.addEventListener('click', (event) => {
  if (event.target === modal) closeShortcuts();
});
modal.addEventListener('keydown', (event) => {
  if (event.key !== 'Escape') return;
  event.stopPropagation(); // Esc also leaves a page (pages.js)
  closeShortcuts();
});

document.addEventListener('keydown', (event) => {
  if (event.altKey || event.isComposing) return;
  const held = isMac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  const typing = event.target.closest?.('input, textarea, select, [contenteditable]');
  const asked = held ? event.key === '/' : event.key === '?' && !event.metaKey && !event.ctrlKey && !typing;
  if (!asked) return;
  event.preventDefault();
  if (shortcutsOpen()) closeShortcuts();
  else openShortcuts();
});
