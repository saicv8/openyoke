// Layout numbers the stylesheet and the pane's resizer share. DOM-free, so
// node --test can check them.

/// These mirror --pane-min, --chat-min and --resizer-w in styles.css, which
/// clamps the rendered layout the same way.
export const PANE_MIN = 300;
export const CHAT_MIN = 420;
export const RESIZER_W = 6;

/// Narrower than this, the pane stops sitting beside the chat and slides over
/// it as a drawer instead. Mirrors the media query in styles.css.
export const DRAWER_BELOW = 1180;

/// How wide the pane may be in a row `rowWidth` wide: at least PANE_MIN, and
/// never so wide that the chat gets less than CHAT_MIN. In a row too narrow
/// for both, the pane keeps its minimum.
export function clampPaneWidth(px, rowWidth) {
  const max = Math.max(PANE_MIN, rowWidth - RESIZER_W - CHAT_MIN);
  return Math.min(max, Math.max(PANE_MIN, Math.round(px)));
}
