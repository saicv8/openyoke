// Display preferences: colour theme, text size, the font answers are set in,
// whether the sidebar is open, and whether the graph pane is open and how wide.
//
// Loaded synchronously from <head> — before the body renders — so every one of
// these is already on <html> at first paint and the window never flashes the
// wrong theme, the wrong text size or font, or a sidebar or pane that then
// snaps into place.
// They live in localStorage rather than the settings file because they're
// per-machine display choices, and because they have to be readable before the
// Tauri backend is reachable.
(function () {
  const THEME_KEY = 'openyoke.theme';
  const FONT_KEY = 'openyoke.fontScale';
  const SIDEBAR_KEY = 'openyoke.sidebar';
  const ANSWER_FONT_KEY = 'openyoke.answerFont';
  const PANE_KEY = 'openyoke.pane';
  const PANE_WIDTH_KEY = 'openyoke.paneWidth';

  const THEMES = ['system', 'light', 'dark'];
  const FONT_SCALES = ['0.9', '1', '1.15', '1.3']; // must match index.html's <select>
  const ANSWER_FONTS = ['serif', 'sans']; // likewise
  // The graph pane beside the chat: open, closed, or expanded over the whole
  // main area (the chat hidden).
  const PANES = ['open', 'closed', 'expanded'];
  const darkQuery = window.matchMedia('(prefers-color-scheme: dark)');
  const root = document.documentElement;

  // localStorage can throw in restricted webview contexts. A missing or bogus
  // preference just means "use the default", so never let it break boot.
  function read(key, allowed, fallback) {
    try {
      const saved = localStorage.getItem(key);
      return allowed.includes(saved) ? saved : fallback;
    } catch (error) {
      return fallback;
    }
  }

  function write(key, value) {
    try {
      localStorage.setItem(key, value);
    } catch (error) {
      /* the preference just won't survive a restart */
    }
  }

  let theme = read(THEME_KEY, THEMES, 'system');
  let fontScale = read(FONT_KEY, FONT_SCALES, '1');
  let sidebar = read(SIDEBAR_KEY, ['expanded', 'collapsed'], 'expanded');
  let answerFont = read(ANSWER_FONT_KEY, ANSWER_FONTS, 'serif');
  let pane = read(PANE_KEY, PANES, 'open');
  let paneWidth = readWidth(PANE_WIDTH_KEY);

  /// A width in whole pixels that was saved by dragging, or null. The layout
  /// clamps it to the window, so only nonsense is rejected here.
  function readWidth(key) {
    try {
      const saved = Number(localStorage.getItem(key));
      return Number.isInteger(saved) && saved > 0 && saved < 10000 ? saved : null;
    } catch (error) {
      return null;
    }
  }

  // The width of the transcript panel the graph pane replaced; it has no use now.
  try {
    localStorage.removeItem('openyoke.panelWidth');
  } catch (error) {
    /* nothing to tidy */
  }

  // --- Applying ------------------------------------------------------------

  function applyTheme() {
    const resolved = theme === 'system' ? (darkQuery.matches ? 'dark' : 'light') : theme;
    root.setAttribute('data-theme', resolved);
  }

  function applyFontScale() {
    root.style.setProperty('--font-scale', fontScale);
  }

  function applyAnswerFont() {
    root.setAttribute('data-answer-font', answerFont);
  }

  function applySidebar() {
    root.setAttribute('data-sidebar', sidebar);
    const toggle = document.getElementById('sidebar-toggle');
    if (!toggle) return;
    const open = sidebar !== 'collapsed';
    toggle.setAttribute('aria-expanded', String(open));
    toggle.title = open ? 'Hide sidebar (⌘B)' : 'Show sidebar (⌘B)';
  }

  function applyPane() {
    root.setAttribute('data-pane', pane);
    if (paneWidth) root.style.setProperty('--pane-width', `${paneWidth}px`);
  }

  applyTheme();
  applyFontScale();
  applyAnswerFont();
  applySidebar();
  applyPane();

  // --- Changing ------------------------------------------------------------

  function setTheme(next) {
    if (!THEMES.includes(next)) return;
    theme = next;
    write(THEME_KEY, next);
    applyTheme();
    syncThemeButtons();
  }

  function setFontScale(next) {
    if (!FONT_SCALES.includes(next)) return;
    fontScale = next;
    write(FONT_KEY, next);
    applyFontScale();
  }

  function setAnswerFont(next) {
    if (!ANSWER_FONTS.includes(next)) return;
    answerFont = next;
    write(ANSWER_FONT_KEY, next);
    applyAnswerFont();
  }

  function setSidebar(next) {
    sidebar = next === 'collapsed' ? 'collapsed' : 'expanded';
    write(SIDEBAR_KEY, sidebar);
    applySidebar();
  }

  function toggleSidebar() {
    setSidebar(sidebar === 'collapsed' ? 'expanded' : 'collapsed');
  }

  function setPane(next) {
    if (!PANES.includes(next)) return;
    pane = next;
    write(PANE_KEY, next);
    applyPane();
  }

  /// Remember a width the pane was dragged to. js/pane.js clamps it first.
  function setPaneWidth(px) {
    const width = Math.round(px);
    if (!(width > 0)) return;
    paneWidth = width;
    write(PANE_WIDTH_KEY, String(width));
    applyPane();
  }

  function syncThemeButtons() {
    document.querySelectorAll('[data-theme-choice]').forEach((button) => {
      button.setAttribute('aria-pressed', String(button.dataset.themeChoice === theme));
    });
  }

  // "System" keeps tracking the OS while the app is open.
  darkQuery.addEventListener('change', () => {
    if (theme === 'system') applyTheme();
  });

  // The controls live in the body, so wire them once it exists.
  document.addEventListener('DOMContentLoaded', () => {
    syncThemeButtons();
    document.querySelectorAll('[data-theme-choice]').forEach((button) => {
      button.addEventListener('click', () => setTheme(button.dataset.themeChoice));
    });

    const fontSelect = document.getElementById('font-size');
    if (fontSelect) {
      fontSelect.value = fontScale;
      fontSelect.addEventListener('change', () => setFontScale(fontSelect.value));
    }

    const answerFontSelect = document.getElementById('answer-font');
    if (answerFontSelect) {
      answerFontSelect.value = answerFont;
      answerFontSelect.addEventListener('change', () => setAnswerFont(answerFontSelect.value));
    }

    const toggle = document.getElementById('sidebar-toggle');
    if (toggle) toggle.addEventListener('click', toggleSidebar);
    applySidebar(); // now that the button exists, label it
  });

  // ⌘B / Ctrl+B, the usual shortcut for this.
  document.addEventListener('keydown', (event) => {
    if ((event.metaKey || event.ctrlKey) && !event.altKey && event.key.toLowerCase() === 'b') {
      event.preventDefault();
      toggleSidebar();
    }
  });

  window.OpenYokeAppearance = {
    get theme() {
      return theme;
    },
    get fontScale() {
      return fontScale;
    },
    get sidebar() {
      return sidebar;
    },
    get answerFont() {
      return answerFont;
    },
    get pane() {
      return pane;
    },
    setTheme,
    setFontScale,
    setAnswerFont,
    setSidebar,
    toggleSidebar,
    setPane,
    setPaneWidth,
  };
})();
