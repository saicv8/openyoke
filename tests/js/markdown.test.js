// Unit tests for static/js/markdown.js. Model output is untrusted (web search
// feeds it arbitrary pages) and the webview can call the backend, so the
// renderer must never emit markup that came from the model. Most of these
// tests pin that down.
import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { renderMarkdown } from '../../static/js/markdown.js';

describe('renderMarkdown: untrusted input', () => {
  it('escapes raw HTML instead of rendering it', () => {
    const out = renderMarkdown('<script>alert(1)</script> and <img src=x onerror=alert(1)>');
    assert.ok(!out.includes('<script'), out);
    assert.ok(!out.includes('<img'), out);
    assert.ok(out.includes('&lt;script&gt;alert(1)&lt;/script&gt;'), out);
  });

  it('escapes quotes, so text cannot open an attribute', () => {
    assert.equal(renderMarkdown(`say "hi" it's`), '<p>say &quot;hi&quot; it&#39;s</p>');
  });

  it('leaves javascript: links as literal text', () => {
    const out = renderMarkdown('[click](javascript:alert(1))');
    assert.ok(!out.includes('<a'), out);
    assert.equal(out, '<p>[click](javascript:alert(1))</p>');
  });

  it('leaves data:, relative and anchor links as literal text', () => {
    for (const url of ['data:text/html,hi', '/etc/passwd', '../settings', '#top']) {
      const out = renderMarkdown(`[x](${url})`);
      assert.ok(!out.includes('<a'), `${url} -> ${out}`);
    }
  });

  it('renders http, https and mailto links, opening in a new window', () => {
    for (const url of ['http://example.com', 'https://example.com/a?b=c', 'mailto:me@example.com']) {
      const out = renderMarkdown(`[x](${url})`);
      assert.ok(
        out.includes(`<a href="${url}" target="_blank" rel="noopener noreferrer">x</a>`),
        `${url} -> ${out}`,
      );
    }
  });

  it('keeps a quote inside a link URL from breaking out of href', () => {
    const out = renderMarkdown('[x](https://example.com/"onmouseover="alert(1))');
    assert.ok(!out.includes('onmouseover="'), out);
    assert.ok(out.includes('href="https://example.com/&quot;onmouseover=&quot;alert(1"'), out);
  });

  it('escapes the contents of code blocks and code spans', () => {
    assert.equal(
      renderMarkdown('```html\n<b>**not bold**</b>\n```'),
      '<pre><code>&lt;b&gt;**not bold**&lt;/b&gt;</code></pre>',
    );
    assert.equal(renderMarkdown('use `<br>` here'), '<p>use <code>&lt;br&gt;</code> here</p>');
  });
});

describe('renderMarkdown: formatting', () => {
  it('returns an empty string for empty input', () => {
    assert.equal(renderMarkdown(''), '');
    assert.equal(renderMarkdown(null), '');
  });

  it('renders bold and italic', () => {
    assert.equal(renderMarkdown('**a** and *b*'), '<p><strong>a</strong> and <em>b</em></p>');
  });

  it('joins consecutive lines into one paragraph and splits on blank lines', () => {
    assert.equal(renderMarkdown('one\ntwo\n\nthree'), '<p>one two</p>\n<p>three</p>');
  });

  it('renders unordered and ordered lists, closing one before the other', () => {
    assert.equal(
      renderMarkdown('- a\n* b\n1. c\n2. d'),
      '<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n<ol>\n<li>c</li>\n<li>d</li>\n</ol>',
    );
  });

  it('caps headings at h3', () => {
    assert.equal(renderMarkdown('# One'), '<h1>One</h1>');
    assert.equal(renderMarkdown('##### Five'), '<h3>Five</h3>');
  });

  it('renders a GFM table, padding short rows', () => {
    const out = renderMarkdown('| a | b |\n|---|:-:|\n| 1 | 2 |\n| 3 |');
    assert.equal(
      out,
      '<div class="table-wrap"><table><thead><tr><th>a</th><th>b</th></tr></thead>' +
        '<tbody><tr><td>1</td><td>2</td></tr><tr><td>3</td><td></td></tr></tbody></table></div>',
    );
  });

  it('renders a horizontal rule', () => {
    assert.equal(renderMarkdown('a\n\n---\n\nb'), '<p>a</p>\n<hr>\n<p>b</p>');
  });
});
