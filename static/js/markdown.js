// Markdown → HTML for assistant answers: CommonMark plus tables, task lists,
// strikethrough, highlighted code and maths. DOM-free, so it can be unit-tested
// under Node; js/answer.js sanitises the result and puts it on screen.
//
// Model output is untrusted (web search feeds it arbitrary pages) and this
// webview can call the backend, so nothing in an answer becomes markup of its
// own: markdown-it runs with `html: false`, which escapes raw HTML as text, and
// a link only becomes a link if its URL is web or mail. Images are never
// loaded: they become links. DOMPurify then runs over the result anyway.

import hljs from '../vendor/highlight.js/highlight.min.js';
import MarkdownIt from '../vendor/markdown-it/markdown-it.esm.min.mjs';
import temml from '../vendor/temml/temml.mjs';
import { icon } from './icons.js';

/// Schemes a rendered link may use. Anything else (`javascript:`, `data:`, or
/// a relative path that would navigate the app's own window) stays as the
/// literal markdown text rather than becoming a link.
export const SAFE_LINK_SCHEME = /^(?:https?|mailto):/i;

const md = new MarkdownIt({ html: false, linkify: true, typographer: false });
// Only addresses written out with their scheme become links: "main.py" or
// "example.com" in a sentence stay text.
md.linkify.set({ fuzzyLink: false, fuzzyEmail: false, fuzzyIP: false });
md.validateLink = (url) => SAFE_LINK_SCHEME.test(url.trim());

const { escapeHtml, unescapeAll } = md.utils;

// --- Code blocks ---------------------------------------------------------------

/// A code block with a header: the language as written, and a Copy button
/// (transcript.js handles the click). Highlighted only when highlight.js
/// knows the language; its output is class names, which the CSP allows.
function codeBlock(source, info) {
  const code = source.replace(/\n$/, '');
  const lang = unescapeAll(info || '').trim().split(/\s+/)[0].toLowerCase();
  const known = lang && hljs.getLanguage(lang) ? lang : '';
  const body = known ? hljs.highlight(code, { language: known, ignoreIllegals: true }).value : escapeHtml(code);
  const codeClass = known ? ` class="hljs language-${escapeHtml(known)}"` : '';
  return (
    '<div class="code-block"><div class="code-head">' +
    `<span class="code-lang">${escapeHtml(lang)}</span>` +
    `<button type="button" class="code-copy" title="Copy code" aria-label="Copy code">${icon('copy')}<span class="code-copy-label">Copy</span></button>` +
    `</div><pre><code${codeClass}>${body}</code></pre></div>\n`
  );
}

md.renderer.rules.fence = (tokens, idx) => codeBlock(tokens[idx].content, tokens[idx].info);
md.renderer.rules.code_block = (tokens, idx) => codeBlock(tokens[idx].content, '');

// --- Links, images and tables ----------------------------------------------------

/// Every link shows where it goes on hover, since its words can say anything.
md.renderer.rules.link_open = (tokens, idx, options, env, self) => {
  const token = tokens[idx];
  if (!token.attrGet('title')) token.attrSet('title', token.attrGet('href'));
  return self.renderToken(tokens, idx, options);
};

/// An image is shown as a link to it, never loaded: fetching it would tell
/// the image's host that you read this answer.
md.renderer.rules.image = (tokens, idx, options, env, self) => {
  const token = tokens[idx];
  const src = escapeHtml(token.attrGet('src'));
  const words = self.renderInlineAsText(token.children, options, env) || token.attrGet('src');
  return `<a class="image-link" href="${src}" title="${src}">${icon('image')}<span>${escapeHtml(words)}</span></a>`;
};

md.renderer.rules.table_open = () => '<div class="table-wrap"><table>\n';
md.renderer.rules.table_close = () => '</table></div>\n';

/// markdown-it aligns table columns with a style attribute, which the CSP
/// blocks; use a class instead.
md.core.ruler.push('align_classes', (state) => {
  for (const token of state.tokens) {
    if (token.type !== 'th_open' && token.type !== 'td_open') continue;
    const align = /text-align:(left|center|right)/.exec(token.attrGet('style') || '');
    if (!align) continue;
    token.attrs = token.attrs.filter(([name]) => name !== 'style');
    token.attrJoin('class', `align-${align[1]}`);
  }
});

// --- Task lists ----------------------------------------------------------------

/// `- [ ] to do` and `- [x] done` become list items with a checkbox. They're
/// a record of what the answer said, so the boxes can't be ticked.
md.core.ruler.after('inline', 'task_lists', (state) => {
  const { tokens } = state;
  for (let i = 2; i < tokens.length; i += 1) {
    const [item, para, inline] = [tokens[i - 2], tokens[i - 1], tokens[i]];
    if (inline.type !== 'inline' || para.type !== 'paragraph_open' || item.type !== 'list_item_open') continue;
    const box = /^\[([ xX])\][ \t]/.exec(inline.content);
    const first = inline.children[0];
    if (!box || first?.type !== 'text' || !first.content.startsWith(box[0])) continue;
    first.content = first.content.slice(box[0].length);
    const token = new state.Token('task_box', 'input', 0);
    token.meta = { checked: box[1] !== ' ' };
    inline.children.unshift(token);
    item.attrJoin('class', 'task-item');
    for (let j = i - 3; j >= 0; j -= 1) {
      const list = tokens[j];
      if (list.level !== item.level - 1 || !/^(bullet|ordered)_list_open$/.test(list.type)) continue;
      if (!(list.attrGet('class') || '').includes('task-list')) list.attrJoin('class', 'task-list');
      break;
    }
  }
});

md.renderer.rules.task_box = (tokens, idx) =>
  `<input class="task-box" type="checkbox" disabled${tokens[idx].meta.checked ? ' checked' : ''}>`;

// --- Maths -----------------------------------------------------------------------

/// TeX → MathML with Temml. If it isn't valid TeX (or isn't finished), the
/// source is shown as written instead, with the reason on hover.
function renderTex(tex, display, open) {
  try {
    return temml.renderToString(tex, { displayMode: display, throwOnError: true, trust: false });
  } catch (error) {
    const close = { $: '$', $$: '$$', '\\(': '\\)', '\\[': '\\]' }[open];
    const reason = String(error?.message || error).split('\n')[0].replace(/^\s*ParseError:/, '').trim();
    const why = `This maths couldn't be shown: ${reason}`;
    return `<code class="math-error" title="${escapeHtml(why)}">${escapeHtml(open + tex + close)}</code>`;
  }
}

const isSpace = (ch) => ch === undefined || /\s/.test(ch);

/// Where the `$` that closes inline maths opened at `start` is, or -1. Like
/// Pandoc: the opening `$` must have a non-space after it, the closing one a
/// non-space before it and no digit after it, so "$5 and $10" stays text.
function closingDollar(src, start, max) {
  if (isSpace(src[start + 1])) return -1;
  for (let i = src.indexOf('$', start + 1); i !== -1 && i < max; i = src.indexOf('$', i + 1)) {
    if (src[i - 1] === '\\' || isSpace(src[i - 1])) continue;
    if (/[0-9]/.test(src[i + 1] || '')) continue;
    return i;
  }
  return -1;
}

/// Inline maths: `$…$` and `\(…\)`; `$$…$$` and `\[…\]` inside a line are
/// shown as display maths. Runs before markdown's backslash escapes, so `\$`
/// is still a literal dollar.
function mathInline(state, silent) {
  const { src, pos: start, posMax: max } = state;
  let open;
  let close;
  if (src[start] === '\\' && (src[start + 1] === '(' || src[start + 1] === '[')) {
    open = src.slice(start, start + 2);
    close = open === '\\(' ? '\\)' : '\\]';
  } else if (src[start] === '$') {
    open = src[start + 1] === '$' ? '$$' : '$';
    close = open;
  } else {
    return false;
  }
  let end;
  if (open === '$') {
    end = closingDollar(src, start, max);
  } else {
    end = src.indexOf(close, start + open.length);
    while (end !== -1 && open === '$$' && src[end - 1] === '\\') end = src.indexOf(close, end + 1);
  }
  if (end === -1 || end + close.length > max) return false;
  const tex = src.slice(start + open.length, end);
  if (!tex.trim()) return false;
  if (!silent) {
    const token = state.push(open === '$' || open === '\\(' ? 'math_inline' : 'math_inline_display', 'math', 0);
    token.content = tex;
    token.markup = open;
  }
  state.pos = end + close.length;
  return true;
}

/// Display maths on lines of its own: `$$` or `\[` at the start of a line, up
/// to the line that ends with `$$` or `\]`. It can't run past a blank line, so
/// a stray `$$` doesn't swallow the rest of the answer.
function mathBlock(state, startLine, endLine, silent) {
  if (state.sCount[startLine] - state.blkIndent >= 4) return false; // indented code
  const lineText = (n) => state.src.slice(state.bMarks[n] + state.tShift[n], state.eMarks[n]);
  const first = lineText(startLine);
  const open = ['$$', '\\['].find((delim) => first.startsWith(delim));
  if (!open) return false;
  const close = open === '$$' ? '$$' : '\\]';
  const rest = first.slice(open.length).trimEnd();

  let lines;
  let last = startLine;
  if (rest.endsWith(close)) {
    lines = [rest.slice(0, -close.length)];
  } else {
    // "$$a$$ and $$b$$" opens a line but isn't a block: inline maths has it.
    if (rest.includes(close)) return false;
    lines = [rest];
    for (last = startLine + 1; last < endLine; last += 1) {
      const text = lineText(last).trimEnd();
      if (!text || state.sCount[last] < state.blkIndent) return false;
      if (text.endsWith(close)) {
        lines.push(text.slice(0, -close.length));
        break;
      }
      lines.push(text);
    }
    if (last >= endLine) return false;
  }
  const tex = lines.join('\n');
  if (!tex.trim()) return false;
  if (silent) return true;

  state.line = last + 1;
  const token = state.push('math_block', 'math', 0);
  token.block = true;
  token.content = tex;
  token.markup = open;
  token.map = [startLine, state.line];
  return true;
}

md.inline.ruler.before('escape', 'math_inline', mathInline);
md.block.ruler.before('fence', 'math_block', mathBlock, { alt: ['paragraph', 'reference', 'blockquote', 'list'] });
md.renderer.rules.math_inline = (tokens, idx) => renderTex(tokens[idx].content, false, tokens[idx].markup);
md.renderer.rules.math_inline_display = (tokens, idx) => renderTex(tokens[idx].content, true, tokens[idx].markup);
md.renderer.rules.math_block = (tokens, idx) =>
  `<div class="math-block">${renderTex(tokens[idx].content, true, tokens[idx].markup)}</div>\n`;

// --- Rendering -------------------------------------------------------------------

/// The whole answer as HTML.
export function renderMarkdown(src) {
  return src ? md.render(src) : '';
}

/// The parsed tokens split into top-level blocks (a paragraph, a list, a
/// table, a code block…), each with every token inside it.
function topLevelBlocks(tokens) {
  const blocks = [];
  let current = [];
  let depth = 0;
  for (const token of tokens) {
    current.push(token);
    depth += token.nesting;
    if (depth === 0) {
      blocks.push(current);
      current = [];
    }
  }
  if (current.length) blocks.push(current);
  return blocks;
}

/// The answer as a list of top-level blocks, `{ key, html }`, whose HTML joined
/// is exactly `renderMarkdown(src)`. For streaming: pass the blocks from the
/// previous frame as `previous`, and every block before the last whose source
/// hasn't changed comes back as the same object, unrendered. Only the last
/// block, the one still being written, is rendered again.
export function renderBlocks(src, previous = []) {
  if (!src) return [];
  const env = {};
  const tokens = md.parse(src, env);
  const lines = src.split('\n');
  const blocks = topLevelBlocks(tokens);
  return blocks.map((block, i) => {
    const map = block[0].map;
    const key = map ? lines.slice(map[0], map[1]).join('\n') : null;
    const old = previous[i];
    if (i < blocks.length - 1 && key !== null && old?.key === key) return old;
    return { key, html: md.renderer.render(block, md.options, env) };
  });
}
