// Small line icons, drawn on a 16×16 grid in the text colour. Strings, so the
// DOM-free markdown renderer can use them too.

const ICONS = {
  copy: '<rect x="5.5" y="5.5" width="8" height="8" rx="1.5" /><path d="M10.5 5.5V4A1.5 1.5 0 0 0 9 2.5H4A1.5 1.5 0 0 0 2.5 4v5A1.5 1.5 0 0 0 4 10.5h1.5" />',
  check: '<path d="M3.5 8.5 6.5 11.5 12.5 4.5" />',
  retry: '<path d="M13 8a5 5 0 1 1-1.5-3.6" /><path d="M13 2.5v3h-3" />',
  chevron: '<path d="M4.5 6.5 8 10l3.5-3.5" />',
  branch: '<circle cx="4.5" cy="3.5" r="1.5" /><circle cx="4.5" cy="12.5" r="1.5" /><circle cx="11.5" cy="5" r="1.5" /><path d="M4.5 5v6M11.5 6.5c0 2.6-2.2 3.4-6 4.4" />',
  edit: '<path d="M10.8 2.7 13.3 5.2 6 12.5H3.5V10z" />',
  prev: '<path d="M10 3.5 5.5 8l4.5 4.5" />',
  next: '<path d="M6 3.5 10.5 8 6 12.5" />',
  more: '<path d="M3.5 8h.01M8 8h.01M12.5 8h.01" stroke-width="2.2" />',
  close: '<path d="M4 4l8 8M12 4l-8 8" />',
  image: '<rect x="2.5" y="3" width="11" height="10" rx="1.5" /><circle cx="6" cy="6.5" r="1" /><path d="m2.5 11 3.5-3.5 3 3 1.5-1.5 3 3" />',
};

/// The icon as inline SVG markup, hidden from screen readers: whatever it's
/// on carries the words.
export function icon(name) {
  return `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name]}</svg>`;
}
