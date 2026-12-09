/* Copying a selection of the chat page as Markdown (Settings › Chat › Copy selections as Markdown).
 *
 * One message at a time (chat.js gathers the messages a selection touches and joins them with a blank
 * line). What a part of a message copies as:
 *  - a block the selection holds whole: its source as written (the block box's `data-md`, render.js);
 *  - a formula or a Markdown image the selection touches: its source as written (`data-md-atom`),
 *    the whole formula even when only part of it is selected;
 *  - a table the selection touches in more than one cell: a pipe table of its real header row, its
 *    alignment row and every touched row, each touched cell whole as written (`data-md` on the cell);
 *    one row: only the columns touched; several rows: every column;
 *  - a code block: its text in a fence (longer than any backtick run in it) with its language;
 *  - a diagram: its source in a `mermaid` fence;
 *  - the first and last blocks, partly selected: rebuilt from what is drawn, with every mark around
 *    the selected text closed (`**lph**` from inside `**alpha**`), text escaped only where Markdown
 *    would read it as markup, and a partly selected list item with its marker;
 *  - a selection inside one paragraph, heading, list item or cell: its inline Markdown alone, without
 *    the block around it; inside one code block or code span, or a user's text (drawn as written): the
 *    text as it is.
 * A selection with no formatting at all (`rich` false in every part) is copied as the text itself
 * (chat.js asks again with `md` false): no backslashes added to a path or a sentence.
 * Copy buttons, hidden parts, a diagram's bar and Show all are never copied.
 */
(function (root) {
  'use strict';

  const SKIP = '.cpy, button, [hidden], .mmd-bar, .more-l, .dtag, .msg-f, .wait1, .endm, .ans-by, .katex-mathml, script, style, template';
  /** Copied whole as their source whenever a selection touches them. */
  const ATOM = '.math-d, .katex, .katex-error, .math-src, .mdimg-r, .mdimg-l';
  const BLOCK = /^(P|H[1-6]|UL|OL|LI|BLOCKQUOTE|PRE|TABLE|HR|DIV|SECTION|DETAILS|FIGURE|DL)$/;
  /** Elements that are formatting: a part holding one is Markdown, not plain text. */
  const MARKUP = 'strong, em, del, s, code, a, ul, ol, h1, h2, h3, h4, h5, h6, table, blockquote, pre, hr, input, .cb, .mmd, [data-md-atom], ' + ATOM;
  const LEAF = 'p, h1, h2, h3, h4, h5, h6, td, th, li';
  const BR = '\u0001';

  const docOf = n => n.ownerDocument || root.document;

  /** The range's part inside `node`'s contents, or null when they do not meet. */
  function clip(range, node) {
    if (!range.intersectsNode(node)) return null;
    const r = docOf(node).createRange();
    r.selectNodeContents(node);
    if (range.compareBoundaryPoints(Range.START_TO_START, r) > 0) r.setStart(range.startContainer, range.startOffset);
    if (range.compareBoundaryPoints(Range.END_TO_END, r) < 0) r.setEnd(range.endContainer, range.endOffset);
    return r;
  }
  /** A range's text as drawn: without the parts that are not text of a message (SKIP). */
  function visible(r) {
    if (!r) return '';
    const f = r.cloneContents();
    for (const el of f.querySelectorAll(SKIP)) el.remove();
    return f.textContent;
  }
  /** A text node's part inside the range (the node meets it). */
  function textIn(range, t) {
    const s = range.startContainer === t ? range.startOffset : 0;
    const e = range.endContainer === t ? range.endOffset : t.data.length;
    return t.data.slice(s, Math.max(s, e));
  }
  /** Whether the range selects something of `node`: a character other than space, an image or a checkbox
   *  (a range that only ends at the node's start, as a triple click's does, selects nothing of it). */
  function touches(range, node) {
    if (node.nodeType === 3) return range.intersectsNode(node) && textIn(range, node).trim() !== '';
    const r = clip(range, node);
    if (!r || r.collapsed) return false;
    if (visible(r).trim()) return true;
    return !!r.cloneContents().querySelector('img, input, svg');
  }
  /** Whether the range holds `node` whole: it selects something of it and no drawn text of it is left out. */
  function whole(range, node) {
    if (!touches(range, node)) return false;
    const all = docOf(node).createRange();
    all.selectNodeContents(node);
    if (range.compareBoundaryPoints(Range.START_TO_START, all) > 0) {
      const before = all.cloneRange();
      before.setEnd(range.startContainer, range.startOffset);
      if (visible(before).trim()) return false;
    }
    if (range.compareBoundaryPoints(Range.END_TO_END, all) < 0) {
      const after = all.cloneRange();
      after.setStart(range.endContainer, range.endOffset);
      if (visible(after).trim()) return false;
    }
    return true;
  }
  /** Whether a range contains an element that has no text (a rule) from before it to after it. */
  function holds(range, el) {
    const r = docOf(el).createRange();
    r.selectNode(el);
    return range.compareBoundaryPoints(Range.START_TO_START, r) <= 0 && range.compareBoundaryPoints(Range.END_TO_END, r) >= 0;
  }
  const hasMarkup = el => el.nodeType === 1 && (el.matches(MARKUP) || !!el.querySelector(MARKUP));

  // ------------------------------------------------------------------
  // Text.

  const PUNCT = /[!-/:-@[-`{-~]/;
  const WORD = /[\p{L}\p{N}]/u;
  /**
   * Drawn text as Markdown that draws the same text: only what Markdown would read as markup is escaped.
   * `*`, a backtick, `~` and `|` always; `]` before `(`, `[` or `:` (a link; never `\[`, which opens
   * math); `_` unless inside a word (`my_file` stays); `\` before punctuation or at a line's end (before
   * `[` or `(` as `&#92;`); `<` before a tag-like letter; `&` before an entity; `$` when there are two
   * (math); what would become a link by itself (`http://`, `www.`, `a@b`); at a line's start
   * (`lineStart`: the text's start is one) what would begin a block (`#`, `>`, `-`, `+`, `=`, `1.`).
   * Spaces at a line's ends are dropped (they could make code or a line break).
   */
  function escapeText(s, lineStart) {
    s = s.replace(/[ \t]*\n[ \t]*/g, '\n');
    const dollars = (s.match(/\$/g) || []).length > 1;
    let out = '';
    for (let i = 0; i < s.length; i++) {
      const ch = s[i], prev = s[i - 1], next = s[i + 1];
      switch (ch) {
        // Before `[` or `(` as an entity: the math tokenizer looks for `\[` and `\(` and would split `\\[`.
        case '\\': out += next === '[' || next === '(' ? '&#92;' : next === undefined || next === '\n' || PUNCT.test(next) ? '\\\\' : '\\'; break;
        case '*': case '`': case '~': case '|': out += '\\' + ch; break;
        // Not `\[`: that opens display math here. A `]` only before what would make a link of it.
        case ']': out += next === '(' || next === '[' || next === ':' ? '\\]' : ']'; break;
        case '_': out += prev && next && WORD.test(prev) && WORD.test(next) ? '_' : '\\_'; break;
        case '<': out += next && /[A-Za-z/!?]/.test(next) ? '\\<' : '<'; break;
        case '&': out += /^&#?\w+;/.test(s.slice(i)) ? '&amp;' : '&'; break;
        case '$': out += dollars ? '\\$' : '$'; break;
        default: out += ch;
      }
    }
    // A web address or e-mail in drawn text was not a link (a link is an element): kept from becoming one.
    out = out.replace(/(https?|ftp):\/\//gi, '$1\\://').replace(/(www)\./gi, '$1\\.').replace(/(\w)@(?=\w)/g, '$1\\@');
    if (lineStart) out = out.replace(/^[ \t]+/, '');
    return out.replace(/(^|\n)(?:(\d+)([.)])|([#>+=-]))/g, (m, nl, num, dot, ch, off) => {
      if (!nl && (off !== 0 || !lineStart)) return m;
      return nl + (num ? num + '\\' + dot : '\\' + ch);
    });
  }
  /** Inline code: a backtick fence one longer than the longest run inside, with a space when needed. */
  function codeSpan(s) {
    s = s.replace(/\n/g, ' ');
    let n = 0;
    for (const m of s.match(/`+/g) || []) n = Math.max(n, m.length);
    const f = '`'.repeat(n + 1);
    const pad = /^`|`$/.test(s) || (s.length > 1 && s[0] === ' ' && s[s.length - 1] === ' ' && s.trim()) ? ' ' : '';
    return f + pad + s + pad + f;
  }
  /** A code block's fence: at least three backticks, longer than any run inside. */
  function fence(text, lang) {
    let n = 2;
    for (const m of text.match(/`+/g) || []) n = Math.max(n, m.length);
    const f = '`'.repeat(n + 1);
    return f + (lang || '') + '\n' + text.replace(/\n$/, '') + '\n' + f;
  }
  const destination = u => /[\s()<>]/.test(u) ? '<' + u.replace(/[<>]/g, encodeURIComponent) + '>' : u;
  /** A mark around inner text, the spaces at its ends kept outside (`** a**` would not be bold). */
  function wrap(d, inner, c) {
    const m = /^(\s*)([\s\S]*?)(\s*)$/.exec(inner);
    if (!m[2]) return inner;
    c.rich = true;
    c.bol = false;
    return m[1] + d + m[2] + d + m[3];
  }

  // ------------------------------------------------------------------
  // The walk. `c`: {range, md (Markdown, else the plain text), rich (a mark was written), bol (at a
  // line's start)}.

  function atom(el, c) {
    // A thumbnail still loading has no text: touched when the selection runs over all of it.
    if (!touches(c.range, el) && !holds(c.range, el)) return '';
    const holder = el.hasAttribute('data-md-atom') ? el : el.querySelector('[data-md-atom]');
    const src = holder ? holder.getAttribute('data-md-atom') : '';
    const image = el.matches('.mdimg-r, .mdimg-l');
    c.bol = false;
    if (!c.md || !src) {
      if (!image) return src || visible(clip(c.range, el));
      const named = el.querySelector('[data-name]');
      return el.textContent.trim() || (named ? named.getAttribute('data-name') : '');
    }
    c.rich = true;
    return src;
  }

  function inline(node, c) {
    if (node.nodeType === 3) {
      if (!c.range.intersectsNode(node)) return '';
      const s = textIn(c.range, node);
      if (!s) return '';
      const out = c.md ? escapeText(s, c.bol) : s;
      if (s.trim()) c.bol = /\n\s*$/.test(s);
      return out;
    }
    if (node.nodeType !== 1 || !c.range.intersectsNode(node)) return '';
    const el = node;
    if (el.matches(ATOM)) return atom(el, c);
    if (el.matches(SKIP)) return '';
    switch (el.tagName) {
      case 'BR': c.bol = true; return BR;
      case 'INPUT': case 'IMG': return '';
      case 'CODE': {
        const s = visible(clip(c.range, el));
        if (!s) return '';
        c.bol = false;
        if (!c.md) return s;
        c.rich = true;
        return codeSpan(s);
      }
    }
    let inner = '';
    for (const k of el.childNodes) inner += inline(k, c);
    if (!c.md) return inner;
    switch (el.tagName) {
      case 'STRONG': case 'B': return wrap('**', inner, c);
      case 'EM': case 'I': return wrap('*', inner, c);
      case 'DEL': case 'S': return wrap('~~', inner, c);
      case 'A': {
        const url = el.getAttribute('data-link') || el.getAttribute('href');
        if (!url || !inner.trim()) return inner;
        c.rich = true;
        c.bol = false;
        if (/^(https?:|mailto:)/i.test(url) && el.textContent === url && whole(c.range, el)) return '<' + url + '>';
        const m = /^(\s*)([\s\S]*?)(\s*)$/.exec(inner);
        return m[1] + '[' + m[2] + '](' + destination(url) + ')' + m[3];
      }
    }
    return inner;
  }

  /** Inline nodes as one paragraph's text. */
  function para(nodes, c) {
    c.bol = true;
    let s = '';
    for (const n of nodes) s += inline(n, c);
    s = s.replace(/^[\s\u0001]+|[\s\u0001]+$/g, '');
    return s.replace(/\u0001\n?/g, c.md ? '\\\n' : '\n');
  }

  /** A container's children as blocks: runs of inline nodes are paragraphs. */
  function flow(el, c) {
    const out = [];
    let run = [];
    const flush = () => { if (run.length) { const s = para(run, c); if (s) out.push(s); run = []; } };
    for (const n of el.childNodes) {
      if (n.nodeType === 1 && BLOCK.test(n.tagName) && !n.matches(ATOM)) {
        flush();
        const s = block(n, c);
        if (s) out.push(s);
      } else run.push(n);
    }
    flush();
    return out;
  }

  function block(el, c) {
    if (!c.range.intersectsNode(el) || el.matches(SKIP)) return '';
    const src = el.getAttribute('data-md');
    if (src != null && c.md && !/^T[DH]$/.test(el.tagName) && whole(c.range, el)) {
      if (hasMarkup(el)) c.rich = true;
      return src.replace(/\s+$/, '');
    }
    const tag = el.tagName;
    if (/^H[1-6]$/.test(tag)) {
      const s = para(el.childNodes, c);
      if (!s || !c.md) return s;
      c.rich = true;
      return '#'.repeat(+tag[1]) + ' ' + s.replace(/\n/g, ' ');
    }
    switch (tag) {
      case 'P': return para(el.childNodes, c);
      case 'UL': case 'OL': return list(el, c);
      case 'LI': return flow(el, c).join('\n');
      case 'PRE': return code(el, c);
      case 'TABLE': return table(el, c);
      case 'HR': if (!c.md || !holds(c.range, el)) return ''; c.rich = true; return '---';
      case 'BLOCKQUOTE': {
        const s = flow(el, c).join('\n\n');
        if (!s || !c.md) return s;
        c.rich = true;
        return s.split('\n').map(l => l ? '> ' + l : '>').join('\n');
      }
    }
    if (el.classList.contains('cb')) { const pre = el.querySelector('pre'); return pre ? code(pre, c) : ''; }
    if (el.classList.contains('md-tbl')) { const t = el.querySelector('table'); return t ? table(t, c) : ''; }
    if (el.classList.contains('mmd')) {
      if (!touches(c.range, el) && !holds(c.range, el)) return '';
      const s = el.getAttribute('data-src') || '';
      if (!c.md) return s;
      c.rich = true;
      return fence(s, 'mermaid');
    }
    // A user's text, drawn as written: the selected characters as they are.
    if (el.classList.contains('plain-text')) return visible(clip(c.range, el));
    return flow(el, c).join('\n\n');
  }

  function code(pre, c) {
    const box = pre.querySelector('code') || pre;
    const s = visible(clip(c.range, box));
    if (!s) return '';
    if (!c.md) return s.replace(/\n$/, '');
    c.rich = true;
    return fence(s, box.getAttribute('data-lang'));
  }

  /** A list: each touched item with its marker (an ordered list's number counts from its start) and its
   *  checkbox; an item touched only in a list inside it gives that list alone, not indented under it. */
  function list(el, c) {
    const ordered = el.tagName === 'OL';
    let n = ordered ? parseInt(el.getAttribute('start') || '1', 10) : 0;
    if (isNaN(n)) n = 1;
    const items = [...el.children].filter(li => li.tagName === 'LI');
    const loose = items.some(li => [...li.children].some(k => k.tagName === 'P'));
    const out = [];
    for (const li of items) {
      const num = n++;
      if (!touches(c.range, li)) continue;
      const parts = flow(li, c);
      if (!parts.length) continue;
      if (!c.md) { out.push(parts.join('\n')); continue; }
      c.rich = true;
      const own = [...li.childNodes].filter(k => !(k.nodeType === 1 && (k.tagName === 'UL' || k.tagName === 'OL')));
      if (!own.some(k => touches(c.range, k))) { out.push(parts.join('\n')); continue; }
      const box = li.querySelector(':scope > input[type="checkbox"], :scope > p:first-child > input[type="checkbox"]');
      const marker = ordered ? num + '. ' : '- ';
      const pad = ' '.repeat(marker.length);
      const body = parts.join(loose ? '\n\n' : '\n').split('\n').map((l, i) => i && l ? pad + l : l).join('\n');
      out.push(marker + (box ? (box.hasAttribute('checked') ? '[x] ' : '[ ] ') : '') + body);
    }
    return out.join(loose && c.md ? '\n\n' : '\n');
  }

  /** A cell as Markdown when it has no source: all of it, `|` escaped. */
  function cellMarkdown(x) {
    const r = docOf(x).createRange();
    r.selectNodeContents(x);
    return para(x.childNodes, { range: r, md: true, rich: false, bol: false });
  }

  function table(t, c) {
    const rows = [...t.rows];
    if (!rows.length) return '';
    const hit = rows.map(r => [...r.cells].map(x => touches(c.range, x)));
    const touched = rows.filter((r, i) => hit[i].some(Boolean));
    if (!touched.length) return '';
    if (!c.md) {
      return rows.map((r, i) => hit[i].some(Boolean) ? [...r.cells].filter((x, j) => hit[i][j]).map(x => visible(clip(c.range, x)).trim()).join('\t') : null)
        .filter(x => x != null).join('\n');
    }
    c.rich = true;
    const head = rows[0];
    let cols;
    if (touched.length === 1) {
      const i = rows.indexOf(touched[0]);
      cols = hit[i].map((h, j) => h ? j : -1).filter(j => j >= 0);
    } else {
      cols = [...Array(Math.max(...rows.map(r => r.cells.length))).keys()];
    }
    const cell = x => x ? (x.hasAttribute('data-md') ? x.getAttribute('data-md') : cellMarkdown(x)).replace(/\n/g, ' ') : '';
    const line = r => '| ' + cols.map(j => cell(r.cells[j])).join(' | ') + ' |';
    const align = x => {
      const a = x && (x.getAttribute('align') || x.style.textAlign);
      return a === 'center' ? ':---:' : a === 'right' ? '---:' : a === 'left' ? ':---' : '---';
    };
    const out = [line(head), '| ' + cols.map(j => align(head.cells[j])).join(' | ') + ' |'];
    for (const r of touched) if (r !== head) out.push(line(r));
    return out.join('\n');
  }

  /**
   * The part of one message (`node`: an answer `.ans`, a prompt `.node-user`, or a detached box of
   * blocks) inside `range`: {text, rich}. `md`: Markdown; else the plain text as drawn (paragraphs
   * apart by a blank line, a table's cells by tabs, a formula as its source).
   */
  function serialize(node, range, md) {
    const c = { range, md, rich: false, bol: true };
    let at = range.commonAncestorContainer;
    if (at && at.nodeType !== 1) at = at.parentNode;
    if (at && at !== node && node.contains(at)) {
      const lit = at.closest('pre, code, .plain-text');
      if (lit && node.contains(lit)) return { text: visible(clip(range, lit)), rich: false };
      const one = at.closest(ATOM);
      if (one && node.contains(one)) return { text: atom(one, c), rich: c.rich };
      const leaf = at.closest(LEAF);
      if (leaf && node.contains(leaf) && !(leaf.tagName === 'LI' && [...leaf.querySelectorAll('ul, ol, p, pre, blockquote, table, .cb')].some(b => touches(range, b)))) {
        if (md) {
          const box = leaf.parentElement && leaf.parentElement.closest('[data-md]');
          if (/^T[DH]$/.test(leaf.tagName) && leaf.hasAttribute('data-md') && whole(range, leaf)) {
            return { text: leaf.getAttribute('data-md').replace(/\\\|/g, '|'), rich: hasMarkup(leaf) };
          }
          if (box && node.contains(box) && !/^T[DH]$/.test(box.tagName) && whole(range, box)) {
            return { text: box.getAttribute('data-md').replace(/\s+$/, ''), rich: hasMarkup(box) };
          }
        }
        return { text: para(leaf.childNodes, c), rich: c.rich };
      }
    }
    return { text: flow(node, c).join('\n\n'), rich: c.rich };
  }

  const api = { serialize, touches, whole, hasMarkup, escapeText, codeSpan, fence };
  if (typeof module === 'object' && module.exports) module.exports = api;
  root.YahuiCopyMd = api;
})(typeof globalThis !== 'undefined' ? globalThis : this);
