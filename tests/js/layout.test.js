// The pane's width rules, and that the stylesheet clamps the layout with the
// same numbers the resizer uses.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

import {
  CHAT_MIN,
  clampPaneWidth,
  DRAWER_BELOW,
  PANE_MIN,
  RESIZER_W,
} from '../../static/js/layout.js';

const css = readFileSync(new URL('../../static/styles.css', import.meta.url), 'utf8');

function token(name) {
  const match = css.match(new RegExp(`--${name}:\\s*(\\d+)px;`));
  assert.ok(match, `--${name} is defined in px`);
  return Number(match[1]);
}

test('the stylesheet clamps the split with the numbers the resizer uses', () => {
  assert.equal(token('pane-min'), PANE_MIN);
  assert.equal(token('chat-min'), CHAT_MIN);
  assert.equal(token('resizer-w'), RESIZER_W);
});

test('the pane turns into a drawer at the width the script expects', () => {
  const queries = [...css.matchAll(/@media \(max-width: (\d+)px\)/g)].map((m) => Number(m[1]));
  assert.ok(queries.includes(DRAWER_BELOW - 1), `a max-width: ${DRAWER_BELOW - 1}px query`);
});

test('a width the row has room for is kept, rounded to whole pixels', () => {
  assert.equal(clampPaneWidth(480.4, 1200), 480);
});

test('the pane never gets narrower than its minimum', () => {
  assert.equal(clampPaneWidth(120, 1200), PANE_MIN);
  assert.equal(clampPaneWidth(-50, 1200), PANE_MIN);
});

test('the pane never takes so much that the chat drops below its minimum', () => {
  const row = 1200;
  assert.equal(clampPaneWidth(5000, row), row - RESIZER_W - CHAT_MIN);
});

test('in a row too narrow for both, the pane keeps its minimum', () => {
  assert.equal(clampPaneWidth(500, PANE_MIN + CHAT_MIN - 100), PANE_MIN);
});
