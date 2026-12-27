// WCAG AA contrast for the colour tokens in static/styles.css, in both themes.
// The tokens are read from the stylesheet itself, so changing a colour there
// re-runs these checks.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, it } from 'node:test';

const css = readFileSync(new URL('../../static/styles.css', import.meta.url), 'utf8');

/// The `--name: #rrggbb;` tokens declared in the block whose selector is
/// exactly `selector`.
function tokens(selector) {
  const start = css.indexOf(`\n${selector} {`);
  assert.notEqual(start, -1, `${selector} not found in styles.css`);
  const body = css.slice(start, css.indexOf('\n}', start));
  const found = [...body.matchAll(/--([a-z0-9-]+):\s*(#[0-9a-f]{6})\s*;/gi)];
  return Object.fromEntries(found.map(([, name, hex]) => [name, hex.toLowerCase()]));
}

/// The `--name: rgba(r, g, b, a);` tokens of that block: washes laid over a
/// background.
function washes(selector) {
  const start = css.indexOf(`\n${selector} {`);
  const body = css.slice(start, css.indexOf('\n}', start));
  const found = [...body.matchAll(/--([a-z0-9-]+):\s*rgba\((\d+), (\d+), (\d+), ([\d.]+)\)\s*;/gi)];
  return Object.fromEntries(found.map(([, name, ...channels]) => [name, channels.map(Number)]));
}

/// The colour seen where a wash lies over an opaque background.
function over([r, g, b, alpha], background) {
  const under = [1, 3, 5].map((i) => parseInt(background.slice(i, i + 2), 16));
  const mixed = [r, g, b].map((c, i) => Math.round(c * alpha + under[i] * (1 - alpha)));
  return `#${mixed.map((c) => c.toString(16).padStart(2, '0')).join('')}`;
}

/// Relative luminance, as WCAG 2 defines it.
function luminance(hex) {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a, b) {
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (light + 0.05) / (dark + 0.05);
}

const light = tokens(':root');
const themes = [
  ['light', light, washes(':root')],
  // The dark block overrides colours only; anything it leaves out is shared.
  [
    'dark',
    { ...light, ...tokens(":root[data-theme='dark']") },
    { ...washes(':root'), ...washes(":root[data-theme='dark']") },
  ],
];

/// Fail with every pair below `minimum`, not just the first.
function assertAll(palette, pairs, minimum) {
  const failures = pairs
    .map(([fg, bg]) => {
      assert.ok(palette[fg] && palette[bg], `--${fg} or --${bg} is missing or not a hex colour`);
      return [fg, bg, contrast(palette[fg], palette[bg])];
    })
    .filter(([, , ratio]) => ratio < minimum)
    .map(([fg, bg, ratio]) => `--${fg} on --${bg} is ${ratio.toFixed(2)}:1`);
  assert.deepEqual(failures, [], `below ${minimum}:1`);
}

// Text colours, and the backgrounds any of them can sit on.
const TEXT = ['text', 'text-muted', 'text-faint', 'accent', 'danger'];
const BACKGROUNDS = ['bg', 'bg-canvas', 'bg-sidebar', 'surface'];
const every = (fgs, bgs) => fgs.flatMap((fg) => bgs.map((bg) => [fg, bg]));

for (const [name, palette, wash] of themes) {
  describe(`the ${name} theme`, () => {
    it('keeps text, muted and faint text, links and danger text at 4.5:1 on every background', () => {
      assertAll(palette, every(TEXT, BACKGROUNDS), 4.5);
    });

    it('keeps text readable on questions, highlights, code and filled buttons', () => {
      assertAll(
        palette,
        [
          ['text', 'bubble'],
          ['text', 'accent-soft'],
          ['text', 'danger-soft'],
          ['text', 'code-bg'],
          ['code-text', 'code-bg'],
          ['on-accent', 'accent'],
          ['on-danger', 'danger'],
          // The model picker's "Local" badge.
          ['ok', 'ok-soft'],
        ],
        4.5,
      );
    });

    it('keeps text readable on rows and buttons that are hovered or selected', () => {
      const seen = { ...palette };
      const pairs = [];
      for (const strength of ['hover', 'hover-strong']) {
        for (const background of BACKGROUNDS) {
          const mixed = `${strength}-over-${background}`;
          seen[mixed] = over(wash[strength], palette[background]);
          // Everything drawn on them turns to --text or --text-muted, but for
          // the search palette's marked words and the menu's Delete.
          for (const fg of ['text', 'text-muted']) pairs.push([fg, mixed]);
        }
      }
      pairs.push(['accent', 'hover-strong-over-surface'], ['danger', 'danger-soft']);
      pairs.push(['text-faint', 'hover-over-bg-sidebar']); // "⌘K" on Search
      assertAll(seen, pairs, 4.5);
    });

    it('draws the graph lines, the only sign of what follows what, at 3:1', () => {
      assertAll(palette, [['edge', 'bg-canvas']], 3);
    });

    it('shows whether Ollama is connected at 3:1', () => {
      assertAll(palette, [['ok', 'bg-sidebar'], ['danger', 'bg-sidebar']], 3);
    });

    it('keeps tags readable', () => {
      assertAll(palette, [['accent', 'accent-soft']], 4.5);
    });

    it('keeps every syntax colour in code blocks at 4.5:1 on the code background', () => {
      const syntax = Object.keys(palette).filter((name) => name.startsWith('hl-'));
      assert.equal(syntax.length, 9);
      assertAll(palette, every(syntax, ['code-bg']), 4.5);
    });

    it('draws form-control borders at 3:1 against what is behind them', () => {
      assertAll(palette, every(['control-border'], BACKGROUNDS), 3);
    });

    it('draws the focus ring and the accent at 3:1 as a non-text colour', () => {
      assertAll(palette, every(['accent'], [...BACKGROUNDS, 'bubble']), 3);
    });
  });
}

describe('the contrast check itself', () => {
  it('measures black on white as 21:1 and a colour on itself as 1:1', () => {
    assert.equal(contrast('#000000', '#ffffff').toFixed(2), '21.00');
    assert.equal(contrast('#777777', '#777777'), 1);
  });
});
