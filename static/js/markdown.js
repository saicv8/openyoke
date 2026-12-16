// Markdown → HTML for assistant answers. DOM-free, so it can be unit-tested
// under Node.

// --- Minimal, self-contained markdown renderer ------------------------------
// No bundler/CDN here, so this is hand-rolled. Model output is untrusted — web
// search feeds it arbitrary pages — and this webview can call the backend (and
// so read the API keys), so it must never inject markup. Everything is ESCAPED
// first, quotes included because a link URL lands inside an attribute; then
// markdown is applied, and only links with a web or mail scheme are emitted.

function escapeHtml(s) {
  return s
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

/// Schemes a rendered link may use. Anything else — `javascript:`, `data:`, or
/// a relative path that would navigate the app's own window — stays as the
/// literal markdown text rather than becoming a link.
export const SAFE_LINK_SCHEME = /^(?:https?|mailto):/i;

function renderInline(text) {
  return text
    .replace(/`([^`]+)`/g, (_, c) => `<code>${c}</code>`)
    .replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (match, t, url) =>
      SAFE_LINK_SCHEME.test(url)
        ? `<a href="${url}" target="_blank" rel="noopener noreferrer">${t}</a>`
        : match)
    .replace(/\*\*([^*]+?)\*\*/g, '<strong>$1</strong>')
    .replace(/\*([^*\n]+?)\*/g, '<em>$1</em>');
}

export function renderMarkdown(src) {
  if (!src) return '';

  // 1. Pull out fenced code blocks so their contents aren't marked up.
  const codeBlocks = [];
  let text = src.replace(/```(\w*)\n?([\s\S]*?)```/g, (_, _lang, code) => {
    codeBlocks.push(`<pre><code>${escapeHtml(code.replace(/\n$/, ''))}</code></pre>`);
    return `@CODE${codeBlocks.length - 1}@`;
  });

  // 2. Escape everything else, then apply inline markdown.
  text = renderInline(escapeHtml(text));

  // 3. Block parse line-by-line (paragraphs, headings, lists).
  const out = [];
  let para = [];
  let listType = null;
  const flushPara = () => {
    if (para.length) {
      out.push(`<p>${para.join(' ')}</p>`);
      para = [];
    }
  };
  const closeList = () => {
    if (listType) {
      out.push(`</${listType}>`);
      listType = null;
    }
  };

  const lines = text.split('\n');
  const isTableSep = (s) => /\|/.test(s) && /-/.test(s) && /^[\s|:-]+$/.test(s.trim());
  const splitRow = (s) => {
    let row = s.trim();
    if (row.startsWith('|')) row = row.slice(1);
    if (row.endsWith('|')) row = row.slice(0, -1);
    return row.split('|').map((c) => c.trim());
  };

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i].trim();
    if (!line) {
      flushPara();
      closeList();
      continue;
    }
    if (/^@CODE\d+@$/.test(line)) {
      flushPara();
      closeList();
      out.push(line);
      continue;
    }

    // GFM table: a `| … |` row immediately followed by a `|---|---|` separator.
    if (line.includes('|') && i + 1 < lines.length && isTableSep(lines[i + 1])) {
      flushPara();
      closeList();
      const header = splitRow(line);
      const rows = [];
      let j = i + 2;
      while (j < lines.length && lines[j].trim() && lines[j].includes('|')) {
        rows.push(splitRow(lines[j]));
        j += 1;
      }
      const head = header.map((c) => `<th>${c}</th>`).join('');
      const body = rows
        .map((r) => `<tr>${header.map((_, k) => `<td>${r[k] || ''}</td>`).join('')}</tr>`)
        .join('');
      out.push(`<div class="table-wrap"><table><thead><tr>${head}</tr></thead><tbody>${body}</tbody></table></div>`);
      i = j - 1; // skip the rows we consumed
      continue;
    }

    // Horizontal rule.
    if (/^(-{3,}|\*{3,}|_{3,})$/.test(line)) {
      flushPara();
      closeList();
      out.push('<hr>');
      continue;
    }

    const heading = line.match(/^(#{1,6})\s+(.*)$/);
    if (heading) {
      flushPara();
      closeList();
      const level = Math.min(3, heading[1].length); // cap at h3 for the panel
      out.push(`<h${level}>${heading[2]}</h${level}>`);
      continue;
    }
    const ordered = line.match(/^\d+\.\s+(.*)$/);
    const unordered = line.match(/^[-*]\s+(.*)$/);
    if (ordered || unordered) {
      flushPara();
      const type = ordered ? 'ol' : 'ul';
      if (listType !== type) {
        closeList();
        out.push(`<${type}>`);
        listType = type;
      }
      out.push(`<li>${(ordered || unordered)[1]}</li>`);
      continue;
    }
    closeList();
    para.push(line);
  }
  flushPara();
  closeList();

  // 4. Restore code blocks.
  return out.join('\n').replace(/@CODE(\d+)@/g, (_, i) => codeBlocks[Number(i)]);
}
