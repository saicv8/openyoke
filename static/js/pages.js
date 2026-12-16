// The main area shows one page at a time: the chat with its graph pane,
// Models, or Settings. Sidebar buttons with a data-page open the others (and
// close them again); Esc, New chat and opening a conversation come back to
// the chat.
import { closeConfirm, confirmOpen } from './dialogs.js';

const pages = {
  chat: document.getElementById('page-chat'),
  models: document.getElementById('page-models'),
  settings: document.getElementById('page-settings'),
};
const navButtons = document.querySelectorAll('[data-page]');
const storageModal = document.getElementById('storage-modal');
const nodePrompt = document.getElementById('node-prompt');
const listeners = [];
let current = 'chat';

/// Which page is showing: 'chat', 'models' or 'settings'.
export function currentPage() {
  return current;
}

/// Run `fn` each time `page` is shown (`when` = 'shown') or left ('left').
export function onPage(when, page, fn) {
  listeners.push({ when, page, fn });
}

export function showPage(name) {
  if (!(name in pages) || name === current) return;
  const previous = current;
  current = name;
  Object.entries(pages).forEach(([key, page]) => page.classList.toggle('hidden', key !== name));
  navButtons.forEach((button) => {
    const here = button.dataset.page === name;
    button.classList.toggle('active', here);
    if (here) button.setAttribute('aria-current', 'page');
    else button.removeAttribute('aria-current');
  });
  listeners.forEach(({ when, page, fn }) => {
    if ((when === 'left' && page === previous) || (when === 'shown' && page === name)) fn();
  });
  // Land on the page's heading, so a screen reader says where it is, without
  // pre-selecting a field. Back in the chat, land in the composer.
  if (name === 'chat') nodePrompt.focus();
  else pages[name].querySelector('.page-title')?.focus();
}

navButtons.forEach((button) => {
  button.addEventListener('click', () => {
    showPage(current === button.dataset.page ? 'chat' : button.dataset.page);
  });
});

// Escape closes the confirmation dialog if it's open, or else leaves a page
// for the chat. Not while the storage gate is up: it's required, so there's
// nothing to escape to.
document.addEventListener('keydown', (event) => {
  if (event.key !== 'Escape') return;
  if (confirmOpen()) closeConfirm(false);
  else if (current !== 'chat' && storageModal.classList.contains('hidden')) showPage('chat');
});
