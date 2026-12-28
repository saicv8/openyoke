// Toasts: short messages over the main area, for things that went wrong and
// work that's under way. What the page already shows needs no toast: an answer
// that failed says so in the chat, and a deleted conversation is just gone.
import { icon } from './icons.js';

const stack = document.getElementById('toasts');

const INFO_MS = 4500;
const NOTICE_MS = 12000; // errors, and anything worth a second read
const MOST = 4;

const shown = new Map(); // key -> { toast, timer }
let unnamed = 0;

/// Take the toast called `key` down, if it's up.
export function dismissToast(key) {
  const entry = shown.get(key);
  if (!entry) return;
  clearTimeout(entry.timer);
  shown.delete(key);
  entry.toast.remove();
}

/// Say `message`. `kind` is 'info', 'notice' (stays longer), 'error' (stays
/// longer, and is read out at once) or 'progress' (stays until it's dismissed
/// or replaced). A toast with the same `key` is replaced, so a thing that
/// changes says only where it is now.
export function toast(message, { kind = 'info', key = `toast-${++unnamed}` } = {}) {
  dismissToast(key);
  const box = document.createElement('div');
  box.className = `toast ${kind}`;
  // The stack is a polite live region; an error interrupts.
  if (kind === 'error') box.setAttribute('role', 'alert');

  if (kind === 'progress') {
    const spinner = document.createElement('span');
    spinner.className = 'toast-spinner';
    spinner.setAttribute('aria-hidden', 'true');
    box.appendChild(spinner);
  }
  const words = document.createElement('span');
  words.className = 'toast-words';
  words.textContent = message;
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'toast-close';
  close.title = 'Dismiss';
  close.setAttribute('aria-label', 'Dismiss');
  close.innerHTML = icon('close');
  close.addEventListener('click', () => dismissToast(key));
  box.append(words, close);

  const entry = { toast: box, timer: null };
  const start = () => {
    clearTimeout(entry.timer);
    if (kind === 'progress' || shown.get(key) !== entry) return;
    entry.timer = setTimeout(() => dismissToast(key), kind === 'info' ? INFO_MS : NOTICE_MS);
  };
  // It doesn't leave while it's being read or its button has the focus.
  const hold = () => clearTimeout(entry.timer);
  box.addEventListener('mouseenter', hold);
  box.addEventListener('mouseleave', start);
  box.addEventListener('focusin', hold);
  box.addEventListener('focusout', start);

  shown.set(key, entry);
  stack.appendChild(box);
  start();
  if (shown.size > MOST) dismissToast(shown.keys().next().value); // the oldest
}

/// Something couldn't be done.
export function toastError(message, key) {
  toast(message, { kind: 'error', ...(key && { key }) });
}
