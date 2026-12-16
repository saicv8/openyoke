// The pane beside the chat: the graph now, artifacts from v0.3. It's open,
// closed, or expanded over the whole main area (the chat hidden), and it's
// resized by dragging its edge. In a window narrower than DRAWER_BELOW it
// slides over the chat as a drawer instead, shut until asked for.
//
// appearance.js puts the saved state and width on <html> before first paint;
// this wires up the controls.
import { clampPaneWidth, DRAWER_BELOW, PANE_MIN } from './layout.js';

const root = document.documentElement;
const appearance = window.OpenYokeAppearance;
const chatPage = document.getElementById('page-chat');
const chatArea = document.getElementById('chat-area');
const pane = document.getElementById('side-pane');
const resizer = document.getElementById('pane-resizer');
const openButton = document.getElementById('pane-open');
const closeButton = document.getElementById('pane-close');
const expandButton = document.getElementById('pane-expand');
const narrow = window.matchMedia(`(max-width: ${DRAWER_BELOW - 1}px)`);

/// Whether the pane is a drawer over the chat right now. Expanded fills the
/// main area at any width, so it's never a drawer.
function isDrawer() {
  return narrow.matches && appearance.pane !== 'expanded';
}

function drawerOpen() {
  return root.getAttribute('data-drawer') === 'open';
}

/// The drawer's state isn't saved: a narrow window starts with it shut, and
/// the saved open/closed state is for windows wide enough to show both.
function setDrawer(open) {
  if (open) root.setAttribute('data-drawer', 'open');
  else root.removeAttribute('data-drawer');
  sync();
}

function showPane() {
  if (isDrawer()) setDrawer(true);
  else {
    appearance.setPane('open');
    sync();
  }
}

function hidePane() {
  if (isDrawer()) setDrawer(false);
  else {
    appearance.setPane('closed');
    sync();
  }
}

/// Expand the graph over the main area, or put it back beside the chat. In
/// a narrow window, back means the chat, with the drawer shut.
function toggleExpanded() {
  appearance.setPane(appearance.pane === 'expanded' ? 'open' : 'expanded');
  setDrawer(false);
}

function sync() {
  const expanded = appearance.pane === 'expanded';
  expandButton.setAttribute('aria-pressed', String(expanded));
  const label = expanded ? 'Put the graph back beside the chat' : 'Expand the graph';
  expandButton.title = label;
  expandButton.setAttribute('aria-label', label);
  const visible = isDrawer() ? drawerOpen() : appearance.pane !== 'closed';
  openButton.setAttribute('aria-expanded', String(visible));
  resizer.setAttribute('aria-valuenow', String(Math.round(pane.getBoundingClientRect().width)));
}

openButton.addEventListener('click', showPane);
closeButton.addEventListener('click', hidePane);
expandButton.addEventListener('click', toggleExpanded);

// A click on the chat shuts the drawer, as a click outside any drawer does.
chatArea.addEventListener('click', (event) => {
  if (isDrawer() && drawerOpen() && !event.target.closest('#pane-open')) setDrawer(false);
});

// Crossing the width where the pane turns into a drawer (or back) starts the
// drawer shut, so it never suddenly covers the chat.
narrow.addEventListener('change', () => setDrawer(false));

// --- Resizing ---------------------------------------------------------------

let drag = null; // { startX, startWidth } while the edge is held

/// Show the pane at `px`, clamped so the chat keeps its minimum.
function previewWidth(px) {
  const width = clampPaneWidth(px, chatPage.getBoundingClientRect().width);
  root.style.setProperty('--pane-width', `${width}px`);
  return width;
}

resizer.addEventListener('mousedown', (event) => {
  drag = { startX: event.clientX, startWidth: pane.getBoundingClientRect().width };
  resizer.classList.add('dragging');
  document.body.style.userSelect = 'none';
  event.preventDefault();
});

window.addEventListener('mousemove', (event) => {
  if (!drag) return;
  // The pane is on the right, so dragging its edge left widens it.
  previewWidth(drag.startWidth - (event.clientX - drag.startX));
});

window.addEventListener('mouseup', () => {
  if (!drag) return;
  drag = null;
  resizer.classList.remove('dragging');
  document.body.style.userSelect = '';
  appearance.setPaneWidth(pane.getBoundingClientRect().width);
  sync();
});

// The arrow keys move the edge too (Shift for bigger steps).
resizer.addEventListener('keydown', (event) => {
  const step = event.shiftKey ? 64 : 16;
  const delta = { ArrowLeft: step, ArrowRight: -step }[event.key];
  if (!delta) return;
  event.preventDefault();
  appearance.setPaneWidth(previewWidth(pane.getBoundingClientRect().width + delta));
  sync();
});

resizer.setAttribute('aria-valuemin', String(PANE_MIN));
sync();
