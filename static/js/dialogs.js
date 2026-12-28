// Dialogs over the whole window, and the in-app confirmation.

// --- Opening and closing ------------------------------------------------------

const cameFrom = new Map(); // modal -> what had the focus when it opened

/// Show `modal`, with the focus on `first`. Tab stays inside it until it's
/// closed.
export function openModal(modal, first) {
  if (modal.classList.contains('hidden')) cameFrom.set(modal, document.activeElement);
  modal.classList.remove('hidden');
  first.focus();
}

/// Hide `modal` and put the focus back where it was.
export function closeModal(modal) {
  modal.classList.add('hidden');
  const before = cameFrom.get(modal);
  cameFrom.delete(modal);
  if (before?.isConnected) before.focus({ preventScroll: true });
}

document.querySelectorAll('.modal-overlay').forEach((modal) => {
  modal.addEventListener('keydown', (event) => {
    if (event.key !== 'Tab') return;
    const stops = [...modal.querySelectorAll('input, button, [tabindex="0"]')].filter((el) => !el.disabled);
    const at = stops.indexOf(document.activeElement);
    const next = at < 0 ? 0 : (at + (event.shiftKey ? -1 : 1) + stops.length) % stops.length;
    event.preventDefault();
    stops[next]?.focus();
  });
});

// --- Confirmation dialog ----------------------------------------------------
const confirmModal = document.getElementById('confirm-modal');
const confirmTitle = document.getElementById('confirm-title');
const confirmMessage = document.getElementById('confirm-message');
const confirmOk = document.getElementById('confirm-ok');
const confirmCancel = document.getElementById('confirm-cancel');
let confirmResolve = null;

/// In-app replacement for window.confirm() (which is unreliable in the webview).
/// Returns a Promise<boolean>.
export function confirmDialog(message, { title = 'Are you sure?', confirmLabel = 'Delete' } = {}) {
  confirmTitle.textContent = title;
  confirmMessage.textContent = message;
  confirmOk.textContent = confirmLabel;
  openModal(confirmModal, confirmOk);
  return new Promise((resolve) => {
    confirmResolve = resolve;
  });
}

export function closeConfirm(result) {
  closeModal(confirmModal);
  const resolve = confirmResolve;
  confirmResolve = null;
  if (resolve) resolve(result);
}

confirmOk.addEventListener('click', () => closeConfirm(true));
confirmCancel.addEventListener('click', () => closeConfirm(false));
confirmModal.addEventListener('click', (event) => {
  if (event.target === confirmModal) closeConfirm(false); // click backdrop = cancel
});

/// Whether the confirmation dialog is showing.
export function confirmOpen() {
  return !confirmModal.classList.contains('hidden');
}
