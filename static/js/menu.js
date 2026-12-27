// A small pop-up menu opened from a button. One at a time; it belongs to the
// page rather than to the button's row, so re-rendering the row leaves it be.

let open = null; // { menu, scroller, onClose }

/// Whether a menu is open, so Esc closes it rather than stopping an answer
/// (nodes.js).
export function menuOpen() {
  return open !== null;
}

/// Close the menu. Its button gets the focus back unless `refocus` is false.
export function closeMenu(refocus = true) {
  if (!open) return;
  const { menu, onClose } = open;
  open = null;
  menu.remove();
  onClose(refocus);
}

/// Open a menu under `anchor`. Each item is `{ label, run }`, plus `danger`
/// for one that destroys something, or `soon` (a word shown beside it) for one
/// that can't be chosen yet. `onClose(refocus)` runs once it's closed, before
/// the chosen item.
export function openMenu(anchor, label, items, onClose) {
  closeMenu(false);
  const menu = document.createElement('div');
  menu.className = 'menu';
  menu.setAttribute('role', 'menu');
  menu.setAttribute('aria-label', label);

  items.forEach((item) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'menu-item';
    button.setAttribute('role', 'menuitem');
    button.tabIndex = -1;
    button.textContent = item.label;
    if (item.danger) button.classList.add('danger');
    if (item.soon) {
      button.disabled = true;
      const soon = document.createElement('span');
      soon.className = 'nav-soon';
      soon.textContent = item.soon;
      button.appendChild(soon);
    }
    button.addEventListener('click', () => {
      closeMenu();
      item.run();
    });
    menu.appendChild(button);
  });

  menu.addEventListener('keydown', (event) => {
    const choices = [...menu.querySelectorAll('.menu-item:not(:disabled)')];
    const at = choices.indexOf(document.activeElement);
    const go = {
      ArrowDown: (at + 1) % choices.length,
      ArrowUp: (at <= 0 ? choices.length : at) - 1,
      Home: 0,
      End: choices.length - 1,
    }[event.key];
    if (go !== undefined) {
      event.preventDefault();
      choices[go].focus();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation(); // Esc also leaves a page (pages.js)
      closeMenu();
    } else if (event.key === 'Tab') {
      closeMenu(); // the focus moves on from the button
    }
  });

  document.body.appendChild(menu);
  // Below the button, or above it when there's no room.
  const from = anchor.getBoundingClientRect();
  const { width, height } = menu.getBoundingClientRect();
  const below = from.bottom + 4;
  const top = below + height > window.innerHeight - 8 ? from.top - height - 4 : below;
  menu.style.top = `${Math.max(8, top)}px`;
  menu.style.left = `${Math.max(8, Math.min(from.left, window.innerWidth - width - 8))}px`;

  open = { menu, scroller: anchor.closest('.sidebar-scroll'), onClose };
  menu.querySelector('.menu-item:not(:disabled)')?.focus();
}

// A click elsewhere, or anything that moves the button away, closes it.
document.addEventListener('mousedown', (event) => {
  if (open && !open.menu.contains(event.target)) closeMenu(false);
});
document.addEventListener('scroll', (event) => {
  if (open && event.target === open.scroller) closeMenu(false);
}, true);
window.addEventListener('resize', () => closeMenu(false));
