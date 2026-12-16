// Unit tests for static/js/markdown.js. Model output is untrusted (web search
// feeds it arbitrary pages) and the webview can call the backend, so the
// renderer must never emit markup that came from the model. The first group
// pins that down; DOMPurify runs over the output in the app as well.
import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { renderBlocks, renderMarkdown } from '../../static/js/markdown.js';

describe('renderMarkdown: untrusted input', () => {
  it('escapes raw HTML instead of rendering it', () => {
    const out = renderMarkdown('<script>alert(1)</script> and <img src=x onerror=alert(1)>');
    assert.ok(!out.includes('<script'), out);
    assert.ok(!out.includes('<img'), out);
    assert.ok(out.includes('&lt;script&gt;alert(1)&lt;/script&gt;'), out);
  });

  it('escapes block-level HTML too', () => {
    const out = renderMarkdown('<div onclick="x()">\n<iframe src="https://example.com"></iframe>\n</div>');
    assert.ok(!/<(div|iframe)\b/.test(out), out);
  });

  it('leaves javascript: links as literal text', () => {
    assert.equal(renderMarkdown('[click](javascript:alert(1))'), '<p>[click](javascript:alert(1))</p>\n');
    assert.ok(!renderMarkdown('<javascript:alert(1)>').includes('<a'));
    assert.ok(!renderMarkdown('see javascript:alert(1) here').includes('<a'));
  });

  it('leaves data:, file:, relative and anchor links as literal text', () => {
    for (const url of ['data:text/html,hi', 'file:///etc/passwd', '/etc/passwd', '../settings', '#top', 'JAVASCRIPT:x']) {
      const out = renderMarkdown(`[x](${url})`);
      assert.ok(!out.includes('<a'), `${url} -> ${out}`);
    }
  });

  it('renders http, https and mailto links, showing where they go', () => {
    for (const url of ['http://example.com', 'https://example.com/a?b=c', 'mailto:me@example.com']) {
      const out = renderMarkdown(`[x](${url})`);
      assert.ok(out.includes(`<a href="${url}" title="${url}">x</a>`), `${url} -> ${out}`);
      assert.ok(!out.includes('target='), out);
    }
  });

  it('keeps a written title, escaped', () => {
    const out = renderMarkdown('[x](https://example.com "a \\" onmouseover=\\"b")');
    assert.ok(out.includes('title="a &quot; onmouseover=&quot;b"'), out);
  });

  it('keeps a quote inside a link URL from breaking out of href', () => {
    const out = renderMarkdown('[x](https://example.com/"onmouseover="alert(1))');
    assert.ok(!out.includes('onmouseover="'), out);
    assert.ok(out.includes('href="https://example.com/%22onmouseover=%22alert(1)"'), out);
  });

  it('links bare addresses only when they have a scheme', () => {
    const out = renderMarkdown('See https://example.com/docs, main.py and example.com.');
    assert.ok(out.includes('<a href="https://example.com/docs"'), out);
    assert.equal((out.match(/<a /g) || []).length, 1, out);
  });

  it('shows an image as a link to it, and never loads it', () => {
    const out = renderMarkdown('![a *cat*](https://example.com/cat.png)');
    assert.ok(!out.includes('<img'), out);
    assert.ok(out.includes('<a class="image-link" href="https://example.com/cat.png" title="https://example.com/cat.png">'), out);
    assert.ok(out.includes('<span>a cat</span></a>'), out);
    for (const src of ['data:image/png;base64,AAAA', 'javascript:alert(1)', '/local.png']) {
      const literal = renderMarkdown(`![x](${src})`);
      assert.ok(!literal.includes('<img') && !literal.includes('<a'), `${src} -> ${literal}`);
    }
  });

  it('escapes the contents of code blocks, code spans and the language label', () => {
    const block = renderMarkdown('```html\n<b>**not bold**</b>\n```');
    assert.ok(block.includes('&lt;'), block);
    assert.ok(!block.includes('<b>') && !block.includes('<strong>'), block);
    assert.equal(renderMarkdown('use `<br>` here'), '<p>use <code>&lt;br&gt;</code> here</p>\n');
    const label = renderMarkdown('```<img src=x onerror=alert(1)>\ncode\n```');
    assert.ok(!label.includes('<img'), label);
  });

  it('cannot smuggle markup or links through maths', () => {
    for (const src of ['$\\text{<img src=x onerror=alert(1)>}$', '$\\href{javascript:alert(1)}{x}$', '$\\nope<script>$']) {
      const out = renderMarkdown(src);
      assert.ok(!out.includes('<img') && !out.includes('<script') && !out.includes('href="javascript'), `${src} -> ${out}`);
    }
  });

  it('writes no style attributes of its own', () => {
    assert.ok(!renderMarkdown('| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 | 3 |').includes('style='));
  });
});

describe('renderMarkdown: formatting', () => {
  it('returns an empty string for empty input', () => {
    assert.equal(renderMarkdown(''), '');
    assert.equal(renderMarkdown(null), '');
  });

  it('renders bold, italic and strikethrough', () => {
    assert.equal(renderMarkdown('**a**, *b* and ~~c~~'), '<p><strong>a</strong>, <em>b</em> and <s>c</s></p>\n');
  });

  it('keeps consecutive lines in one paragraph and splits on blank lines', () => {
    assert.equal(renderMarkdown('one\ntwo\n\nthree'), '<p>one\ntwo</p>\n<p>three</p>\n');
  });

  it('renders nested lists, keeping each kind', () => {
    const out = renderMarkdown('1. one\n   - a\n   - b\n2. two');
    assert.equal(out, '<ol>\n<li>one\n<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n</li>\n<li>two</li>\n</ol>\n');
  });

  it('renders blockquotes, nested', () => {
    assert.equal(
      renderMarkdown('> quoted\n>> deeper'),
      '<blockquote>\n<p>quoted</p>\n<blockquote>\n<p>deeper</p>\n</blockquote>\n</blockquote>\n',
    );
  });

  it('renders task lists with boxes that cannot be ticked', () => {
    const out = renderMarkdown('- [ ] to do\n- [x] done\n- plain');
    assert.equal(
      out,
      '<ul class="task-list">\n' +
        '<li class="task-item"><input class="task-box" type="checkbox" disabled>to do</li>\n' +
        '<li class="task-item"><input class="task-box" type="checkbox" disabled checked>done</li>\n' +
        '<li>plain</li>\n</ul>\n',
    );
  });

  it('keeps every heading level', () => {
    assert.equal(renderMarkdown('# One'), '<h1>One</h1>\n');
    assert.equal(renderMarkdown('##### Five'), '<h5>Five</h5>\n');
  });

  it('renders a table in a scrolling wrapper, aligning columns with classes', () => {
    const out = renderMarkdown('| a | b |\n|---|:-:|\n| 1 | 2 |\n| 3 |');
    assert.ok(out.startsWith('<div class="table-wrap"><table>\n'), out);
    assert.ok(out.endsWith('</table></div>\n'), out);
    assert.ok(out.includes('<th class="align-center">b</th>'), out);
    assert.ok(out.includes('<td>3</td>\n<td class="align-center"></td>'), out);
  });

  it('renders a horizontal rule', () => {
    assert.equal(renderMarkdown('a\n\n---\n\nb'), '<p>a</p>\n<hr>\n<p>b</p>\n');
  });
});

describe('renderMarkdown: code blocks', () => {
  it('gives a code block a header with its language and a Copy button', () => {
    const out = renderMarkdown('```python\nprint("hi")\n```');
    assert.ok(out.startsWith('<div class="code-block"><div class="code-head"><span class="code-lang">python</span>'), out);
    assert.ok(/<button type="button" class="code-copy" title="Copy code" aria-label="Copy code">.*Copy<\/span><\/button>/.test(out), out);
  });

  it('highlights a language highlight.js knows, with classes only', () => {
    const out = renderMarkdown('```js\nconst x = "a"; // hi\n```');
    assert.ok(out.includes('<code class="hljs language-js">'), out);
    assert.ok(out.includes('<span class="hljs-keyword">const</span>'), out);
    assert.ok(out.includes('<span class="hljs-comment">// hi</span>'), out);
    assert.ok(!out.includes('style='), out);
  });

  it('shows other languages and indented code as plain, escaped text', () => {
    const fenced = renderMarkdown('```klingon\nqaStaH <nuq>\n```');
    assert.ok(fenced.includes('<span class="code-lang">klingon</span>'), fenced);
    assert.ok(fenced.includes('<pre><code>qaStaH &lt;nuq&gt;</code></pre>'), fenced);
    const indented = renderMarkdown('    four spaces');
    assert.ok(indented.includes('<span class="code-lang"></span>'), indented);
    assert.ok(indented.includes('<pre><code>four spaces</code></pre>'), indented);
  });

  it('drops the newline before the closing fence, so Copy copies only the code', () => {
    assert.ok(renderMarkdown('```\na\nb\n```').includes('<pre><code>a\nb</code></pre>'));
  });
});

describe('renderMarkdown: maths', () => {
  it('renders $…$ and \\(…\\) inline as MathML', () => {
    for (const src of ['area $\\pi r^2$ here', 'area \\(\\pi r^2\\) here']) {
      const out = renderMarkdown(src);
      assert.ok(/<p>area <math>.*<msup>.*<\/math> here<\/p>/.test(out), `${src} -> ${out}`);
    }
  });

  it('renders $$…$$ and \\[…\\] on their own lines as display maths', () => {
    for (const src of ['$$\n\\frac{a}{b}\n$$', '\\[\n\\frac{a}{b}\n\\]', '$$\\frac{a}{b}$$']) {
      const out = renderMarkdown(src);
      assert.ok(out.startsWith('<div class="math-block"><math display="block" class="tml-display"'), `${src} -> ${out}`);
      assert.ok(out.includes('<mfrac>'), out);
    }
  });

  it('lets display maths interrupt a paragraph', () => {
    const out = renderMarkdown('The formula:\n$$\nx = 1\n$$\nand after.');
    assert.ok(out.startsWith('<p>The formula:</p>\n<div class="math-block">'), out);
    assert.ok(out.endsWith('<p>and after.</p>\n'), out);
  });

  it('leaves prices alone', () => {
    for (const src of ['It costs $5 and $10.', 'From $10-$20 a month', 'USD$5 or EUR$6', 'only $5']) {
      assert.ok(!renderMarkdown(src).includes('<math'), src);
    }
    assert.equal(renderMarkdown('a \\$5 fee'), '<p>a $5 fee</p>\n');
  });

  it('leaves dollars in code alone', () => {
    assert.equal(renderMarkdown('`$x$`'), '<p><code>$x$</code></p>\n');
  });

  it('keeps an unclosed $$ from swallowing the rest of the answer', () => {
    const out = renderMarkdown('$$\nx = 1\n\nmore text');
    assert.ok(!out.includes('<math'), out);
    assert.ok(out.includes('<p>more text</p>'), out);
  });

  it('shows TeX it cannot render as the source, saying why on hover', () => {
    const out = renderMarkdown('see $\\frac{a}{$ here');
    assert.ok(out.includes(`<code class="math-error" title="This maths couldn't be shown: Unexpected end of input`), out);
    assert.ok(out.includes('>$\\frac{a}{$</code>'), out);
  });
});

// A long answer using every kind of block, for the streaming tests.
const ANSWER = [
  '# Notes',
  '',
  'Some **bold** text with `code` and a [link](https://example.com).',
  'Second line of the same paragraph, costing $5.',
  '',
  '- one',
  '- [x] two',
  '  - nested',
  '',
  '> a quote',
  '',
  '| a | b |',
  '|:--|--:|',
  '| 1 | 2 |',
  '',
  '```rust',
  'fn main() {',
  '    println!("hi");',
  '}',
  '```',
  '',
  '$$',
  'e^{i\\pi} + 1 = 0',
  '$$',
  '',
  'Inline $x^2$ and \\(y\\).',
  '',
  '---',
  '',
  'The end.',
].join('\n');

const joined = (blocks) => blocks.map((b) => b.html).join('');

describe('renderBlocks', () => {
  it('splits an answer into top-level blocks that add up to the full render', () => {
    const blocks = renderBlocks(ANSWER);
    assert.equal(blocks.length, 10);
    assert.equal(joined(blocks), renderMarkdown(ANSWER));
  });

  it('returns nothing for an empty answer', () => {
    assert.deepEqual(renderBlocks(''), []);
  });

  it('matches a full render at every point while an answer streams in', () => {
    let blocks = [];
    for (let end = 1; end <= ANSWER.length; end += 1) {
      const src = ANSWER.slice(0, end);
      blocks = renderBlocks(src, blocks);
      assert.equal(joined(blocks), renderMarkdown(src), `after ${end} characters`);
    }
  });

  it('re-renders only the last block as more arrives', () => {
    const before = renderBlocks(ANSWER);
    const after = renderBlocks(`${ANSWER} More words`, before);
    assert.equal(after.length, before.length);
    after.slice(0, -1).forEach((block, i) => assert.equal(block, before[i], `block ${i} was rendered again`));
    assert.notEqual(after.at(-1), before.at(-1));
    assert.ok(after.at(-1).html.includes('The end. More words'));
  });

  it('renders a block again if its source changed', () => {
    const before = renderBlocks('first\n\nsecond');
    const after = renderBlocks('changed\n\nsecond', before);
    assert.notEqual(after[0], before[0]);
    assert.equal(joined(after), renderMarkdown('changed\n\nsecond'));
  });
});
