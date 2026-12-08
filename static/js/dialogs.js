// The in-app confirmation dialog.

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
  confirmModal.classList.remove('hidden');
  confirmOk.focus();
  return new Promise((resolve) => {
    confirmResolve = resolve;
  });
}

export function closeConfirm(result) {
  confirmModal.classList.add('hidden');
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
