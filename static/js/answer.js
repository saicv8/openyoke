// Puts a rendered answer on screen: sanitised, and while it streams in, only
// the block still being written is replaced on each frame. The blocks above it
// keep their elements, so a selection or a hovered Copy button in them stays.
import DOMPurify from '../vendor/dompurify/purify.es.mjs';
import { renderBlocks, SAFE_LINK_SCHEME } from './markdown.js';

const MATHML = 'http://www.w3.org/1998/Math/MathML';

/// markdown.js never passes markup through, so this is the second line, not
/// the first. Images, styles and forms can't appear at all, and a URL must be
/// web or mail (the hook below: DOMPurify's own URI pattern is also applied to
/// attributes that aren't URLs, so it can't be narrowed to that).
const PURIFY = {
  RETURN_DOM_FRAGMENT: true,
  FORBID_TAGS: ['style', 'img', 'image', 'picture', 'video', 'audio', 'source', 'iframe', 'form'],
  FORBID_ATTR: ['style', 'srcset', 'target', 'formaction', 'action'],
};
const URL_ATTRIBUTES = new Set(['href', 'xlink:href', 'src', 'cite', 'poster', 'background']);

DOMPurify.addHook('uponSanitizeAttribute', (node, data) => {
  if (URL_ATTRIBUTES.has(data.attrName) && !SAFE_LINK_SCHEME.test(String(data.attrValue).trim())) {
    data.keepAttr = false;
  }
});

// Temml lays out matrices, alignments and colours with inline styles, which the
// CSP blocks as markup. Its styles are set aside while sanitising and applied
// through the CSSOM instead, which the CSP allows, keeping only properties
// that move and colour things.
const MATH_STYLES = new Set([
  'color',
  'background-color',
  'padding',
  'padding-left',
  'padding-right',
  'padding-top',
  'padding-bottom',
  'border-top',
  'border-bottom',
  'border-left',
  'border-right',
  'width',
  'height',
  'left',
  'text-align',
  'math-depth',
  'math-style',
]);

DOMPurify.addHook('beforeSanitizeAttributes', (node) => {
  if (node.namespaceURI === MATHML && node.hasAttribute?.('style')) {
    node.setAttribute('data-math-style', node.getAttribute('style'));
  }
});

function applyMathStyles(fragment) {
  for (const el of fragment.querySelectorAll('[data-math-style]')) {
    for (const declaration of el.getAttribute('data-math-style').split(';')) {
      const colon = declaration.indexOf(':');
      const name = declaration.slice(0, colon).trim().toLowerCase();
      const value = declaration.slice(colon + 1).trim();
      if (colon > 0 && MATH_STYLES.has(name) && !/url\(|\\|expression/i.test(value)) {
        el.style?.setProperty(name, value);
      }
    }
    el.removeAttribute('data-math-style');
  }
}

function sanitize(html) {
  const fragment = DOMPurify.sanitize(html, PURIFY);
  applyMathStyles(fragment);
  return fragment;
}

/// What each element on screen was last rendered from: the blocks, and the
/// nodes each block became.
const shown = new WeakMap();

/// Render `markdown` into `element`. Called again on the same element as more
/// of the answer arrives, it reuses every block that hasn't changed.
export function renderAnswer(element, markdown) {
  let before = shown.get(element);
  // Something else wrote to the element since: start over.
  if (before && before.nodes.flat().length !== element.childNodes.length) before = null;
  const blocks = renderBlocks(markdown, before?.blocks);

  let kept = 0;
  if (before) {
    while (kept < blocks.length && blocks[kept] === before.blocks[kept]) kept += 1;
    for (const node of before.nodes.slice(kept).flat()) node.remove();
  } else {
    element.replaceChildren();
  }
  const nodes = before ? before.nodes.slice(0, kept) : [];
  for (const block of blocks.slice(kept)) {
    const fragment = sanitize(block.html);
    nodes.push([...fragment.childNodes]);
    element.appendChild(fragment);
  }
  shown.set(element, { blocks, nodes });
}

/// The blocks of the answer in `element`, as lists of DOM nodes, in order. All
/// but the last are finished while it's still being written.
export function finishedBlocks(element) {
  return shown.get(element)?.nodes || [];
}
