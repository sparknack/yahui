// node --test apple/Packages/YahuiApp/Tests/chat/copymd.test.mjs
// Copying a selection as Markdown (copymd.js, chat.js "Copying a selection"): a copy of a selection in
// the conversation writes its Markdown as text/plain and that Markdown drawn as HTML as text/html.
// Whole blocks, whole table cells, code blocks, formulas and diagrams copy their source as written;
// only the partly selected first and last blocks are rebuilt, every mark closed; a selection with no
// formatting copies as its text. A table touched in more than one cell: its real header row, the
// alignment row and the touched rows, each touched cell whole. Across messages: prompts, answers and
// working messages, a blank line apart; tool cards, fold summaries, footers and buttons left out. A
// selection longer than the rows the list keeps drawn copies whole. meta.copyMarkdown false: the
// engine's own copy. yahuiChat.selectionText('plain') is the text as drawn. Constructed conversations
// only; in Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);

const text = s => [{type: 'text', body: {text: s}}];

const PROSE = 'Say **alpha** and *nested **deep** text* end, with `co*de` and [docs](https://example.com/d_x).\n\n' +
  'Second para with my_file.txt and a\\*b, then \\_x\\_ and a [ref][r].\n\n[r]: https://example.com/r';
const LISTS = '3. three\n4. four **b**\n   - nested one\n   - nested two\n5. five\n\n- [x] done item\n- [ ] todo item\n\n' +
  '> quoted **q** line\n>\n> - in a list\n> - again\n\nAfter the quote.';
const TABLE = 'Before the table.\n\n| Name | `a\\|b` | Size |\n|:-----|:-----:|-----:|\n| **alpha** | x\\|y | 1 |\n| beta | *b* | 22 |\n| gamma | g | 333 |\n| delta | d | 4444 |\n\nAfter the table.';
const CODE = 'Run this:\n\n```sh\necho one\necho "```"\necho three\n```\n\nThen `inline code` here.';
const MATH = 'Inline $a_1 + b_1$ and \\(c^2\\) here.\n\n$$\n\\sum_k k\n$$\n\nBad \\(\\frac{1\\) end.';
const MEDIA = 'A diagram:\n\n```mermaid\ngraph TD\nA-->B\n```\n\nSee ![shot](https://example.com/s.png) and ![local](/w/proj/pic.png) now.';
const LONG_USER = Array.from({length: 24}, (_, i) => i === 0 ? '# Plan' : i === 2 ? '- **step** ' + i : 'line ' + i).join('\n');

function conversation() {
  let p = 0;
  const turns = [];
  const turn = id => turns.push({id, position: String(++p * 256), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000});
  const at = (x, t) => Object.assign({position: String(++p * 256), revision: '1', turn_id: t, created_at: '2026-01-01T10:00:00Z'}, x);
  const items = [];
  // A turn with work (a closed Worked fold holding a working message between two tool calls), then one
  // turn per answer, then a long prompt and its answer.
  turn('T1');
  items.push(
    at({id: 'u1', kind: 'user_message', blocks: text('Please check my_file *now*')}, 'T1'),
    at({id: 'c1', kind: 'tool_call', name: 'exec_command', tool_kind: 'execute', state: 'succeeded', call_id: 'k1', locations: [], display: {type: 'shell', command: 'make all', exit_code: 0}, output: {text: 'built'}}, 'T1'),
    at({id: 'm1', kind: 'assistant_message', phase: 'commentary', blocks: text('Working on **it** now.')}, 'T1'),
    at({id: 'c2', kind: 'tool_call', name: 'exec_command', tool_kind: 'execute', state: 'succeeded', call_id: 'k2', locations: [], display: {type: 'shell', command: 'make test', exit_code: 0}, output: {text: 'ok'}}, 'T1'),
    at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text(PROSE)}, 'T1'));
  [['a2', LISTS], ['a3', TABLE], ['a4', CODE], ['a5', MATH], ['a6', MEDIA]].forEach(([id, md], i) => {
    turn('T' + (i + 2));
    items.push(at({id, kind: 'assistant_message', phase: 'answer', final: true, blocks: text(md)}, 'T' + (i + 2)));
  });
  turn('T9');
  items.push(at({id: 'u2', kind: 'user_message', blocks: text(LONG_USER)}, 'T9'),
    at({id: 'a7', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Last **one**.')}, 'T9'));
  return {items, turns, info: {cwd: '/w/proj'}};
}

/** In the page: a range from the `k1`-th character of `a` (under `sa`, across highlighted spans) to
 * the `k2`-th of `b` (under `sb`); then selected. */
function selectText(page, sa, a, k1, sb, b, k2) {
  return page.evaluate(([sa, a, k1, sb, b, k2]) => {
    const find = (sel, needle, k) => {
      const root = document.querySelector(sel);
      if (!root) throw new Error('no ' + sel);
      const tw = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      const nodes = [];
      for (let n; (n = tw.nextNode());) {
        if (n.parentElement.closest('.katex-mathml')) continue;
        const i = n.data.indexOf(needle);
        if (i >= 0 && i + k <= n.length) return [n, i + k];
        nodes.push(n);
      }
      // Syntax highlighting splits a code line across several text nodes.
      const text = nodes.map(n => n.data).join('');
      const start = text.indexOf(needle);
      if (start >= 0) {
        let offset = start + k;
        for (const n of nodes) {
          if (offset <= n.length) return [n, offset];
          offset -= n.length;
        }
      }
      throw new Error('no ' + needle + ' in ' + sel);
    };
    const [s, e] = [find(sa, a, k1), find(sb, b, k2)];
    const r = document.createRange();
    r.setStart(s[0], s[1]);
    r.setEnd(e[0], e[1]);
    getSelection().removeAllRanges();
    getSelection().addRange(r);
  }, [sa, a, k1, sb, b, k2]);
}
const md = page => page.evaluate(() => yahuiChat.selectionText('markdown'));
const plain = page => page.evaluate(() => yahuiChat.selectionText('plain'));
/** A copy event as ⌘C fires it, at the selection: what the page wrote ({plain, html}), and whether it took the copy. */
const copyEvent = page => page.evaluate(() => {
  const dt = new DataTransfer();
  const at = getSelection().anchorNode;
  const ev = new ClipboardEvent('copy', {clipboardData: dt, bubbles: true, cancelable: true});
  (at.nodeType === 1 ? at : at.parentElement).dispatchEvent(ev);
  return {plain: dt.getData('text/plain'), html: dt.getData('text/html'), taken: ev.defaultPrevented};
});
const row = k => `.row[data-key="${k}"]`;

async function setUp(engine) {
  const t = await openPage({engine, width: 900, height: 3000});
  await load(t.page, conversation());
  await t.frame();
  return t;
}

for (const engine of ['chromium', 'webkit']) {
  const opt = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: whole answer, partial marks, plain text, the clipboard's two types`, opt, async () => {
    const t = await setUp(engine);
    try {
      // 1. The whole answer: its source exactly (`*` vs `_`, escapes, a reference link and its definition).
      await t.page.evaluate(sel => { const r = document.createRange(); r.selectNodeContents(document.querySelector(sel)); getSelection().removeAllRanges(); getSelection().addRange(r); }, row('a1') + ' .ans');
      assert.equal(await md(t.page), PROSE);
      // 2. Inside `**alpha**`: `**lph**`; across nested marks: every mark closed.
      await selectText(t.page, row('a1'), 'alpha', 1, row('a1'), 'alpha', 4);
      assert.equal(await md(t.page), '**lph**');
      await selectText(t.page, row('a1'), 'Say', 2, row('a1'), 'deep', 2);
      assert.equal(await md(t.page), 'y **alpha** and *nested **de***');
      // A partial start after a space: no leading space (it could make code).
      await selectText(t.page, row('a1'), ' and ', 0, row('a1'), 'nested', 6);
      assert.equal(await md(t.page), 'and *nested*');
      // 3. No formatting: the text itself, no backslashes added.
      await selectText(t.page, row('a1'), 'with my_file', 0, row('a1'), 'a*b', 3);
      assert.equal(await md(t.page), 'with my_file.txt and a*b');
      // Formatting in it: escaped only where Markdown would read markup; the link as a link.
      await selectText(t.page, row('a1'), 'docs', 0, row('a1'), '_x_', 3);
      assert.equal(await md(t.page), '[docs](https://example.com/d_x).\n\nSecond para with my_file.txt and a\\*b, then \\_x\\_');
      // ⌘C: Markdown as text/plain, that Markdown drawn as text/html (clean: no page classes or buttons).
      await selectText(t.page, row('a1'), 'Say', 0, row('a1'), 'alpha', 5);
      const c = await copyEvent(t.page);
      assert.equal(c.taken, true);
      assert.equal(c.plain, 'Say **alpha**');
      assert.match(c.html, /<p>Say <strong>alpha<\/strong><\/p>/);
      assert.doesNotMatch(c.html, /class=|data-|<button/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: code, lists, quotes`, opt, async () => {
    const t = await setUp(engine);
    try {
      // 4. Inside one code block or one code span: the text as it is.
      await selectText(t.page, row('a4'), 'echo one', 2, row('a4'), 'echo three', 4);
      assert.equal(await md(t.page), 'ho one\necho "```"\necho');
      await selectText(t.page, row('a4'), 'inline code', 1, row('a4'), 'inline code', 9);
      assert.equal(await md(t.page), 'nline co');
      // From prose into the code block: a new fence, the language kept; longer than the backticks inside.
      await selectText(t.page, row('a4'), 'Run', 0, row('a4'), 'echo "', 6);
      assert.equal(await md(t.page), 'Run this:\n\n```sh\necho one\necho "\n```');
      await selectText(t.page, row('a4'), 'Run', 0, row('a4'), 'echo "', 9);
      assert.equal(await md(t.page), 'Run this:\n\n````sh\necho one\necho "```\n````');
      // The whole code block: its fence as written.
      await selectText(t.page, row('a4'), 'Run', 0, row('a4'), 'Then', 2);
      assert.equal(await md(t.page), 'Run this:\n\n```sh\necho one\necho "```"\necho three\n```\n\nTh');
      // 5. Lists: an ordered list from 3, started in its second item: `4.`; nested items stay under it.
      await selectText(t.page, row('a2'), 'four', 2, row('a2'), 'five', 2);
      assert.equal(await md(t.page), '4. ur **b**\n   - nested one\n   - nested two\n5. fi');
      // Started in a nested list: that list alone, not indented under an item not selected.
      await selectText(t.page, row('a2'), 'nested one', 3, row('a2'), 'five', 2);
      assert.equal(await md(t.page), '- ted one\n- nested two\n5. fi');
      // A task list keeps its boxes.
      await selectText(t.page, row('a2'), 'done', 0, row('a2'), 'todo', 4);
      assert.equal(await md(t.page), '- [x] done item\n- [ ] todo');
      // 6. A quote, partly: its marks; with a list inside.
      await selectText(t.page, row('a2'), 'quoted', 2, row('a2'), 'again', 3);
      assert.equal(await md(t.page), '> oted **q** line\n>\n> - in a list\n> - aga');
      // Inside one line of the quote: the line's inline Markdown only.
      await selectText(t.page, row('a2'), 'quoted', 0, row('a2'), 'line', 4);
      assert.equal(await md(t.page), 'quoted **q** line');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: tables`, opt, async () => {
    const t = await setUp(engine);
    try {
      const T = row('a3');
      // 7. Inside one cell: that cell's text, no table.
      await selectText(t.page, T, 'gamma', 1, T, 'gamma', 4);
      assert.equal(await md(t.page), 'amm');
      // Two cells of one row: the real header of those columns, the alignment, that row, the cells whole.
      const cell = T + ' tbody tr:nth-child(2) td:nth-child(2)';
      await selectText(t.page, cell, 'b', 0, T, '22', 1);
      assert.equal(await md(t.page), '| `a\\|b` | Size |\n| :---: | ---: |\n| *b* | 22 |');
      // From row 2 column 2 to row 4 column 1: header, alignment, rows 2–4 with every column, whole cells.
      await selectText(t.page, T, 'x|y', 1, T, 'delta', 2);
      const want = '| Name | `a\\|b` | Size |\n| :--- | :---: | ---: |\n| **alpha** | x\\|y | 1 |\n| beta | *b* | 22 |\n| gamma | g | 333 |\n| delta | d | 4444 |';
      assert.equal(await md(t.page), want);
      // The copy parses back as a table with the same cells.
      globalThis.marked = require('../../Sources/ChatHost/Resources/Chat/vendor/marked.min.js');
      const tok = globalThis.marked.lexer(want).find(x => x.type === 'table');
      assert.equal(tok.header.length, 3);
      assert.equal(tok.rows.length, 4);
      assert.deepEqual(tok.align, ['left', 'center', 'right']);
      assert.equal(tok.rows[0][1].text, 'x|y');
      // From the paragraph above into the header: the paragraph's part, then the header and alignment.
      await selectText(t.page, T, 'Before', 2, T, 'Name', 2);
      assert.equal(await md(t.page), 'fore the table.\n\n| Name |\n| :--- |');
      // Plain: the selected text of each cell, tab separated.
      await selectText(t.page, cell, 'b', 0, T, '22', 1);
      assert.equal(await plain(t.page), 'b\t2');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: math, diagrams, images`, opt, async () => {
    const t = await setUp(engine);
    try {
      const M = row('a5');
      // 8. A formula partly selected: the whole formula, its delimiters as written.
      await selectText(t.page, M, 'Inline', 2, M, 'here', 2);
      const got = await md(t.page);
      assert.equal(got, 'line $a_1 + b_1$ and \\(c^2\\) he');
      // Display math and bad TeX: their source.
      await selectText(t.page, M, 'here', 0, M, 'end', 3);
      assert.equal(await md(t.page), 'here.\n\n$$\n\\sum_k k\n$$\n\nBad \\(\\frac{1\\) end');
      // ⌘C on a formula alone (KaTeX's copy-tex is not loaded: ours writes the source).
      await t.page.evaluate(sel => { const r = document.createRange(); r.selectNode(document.querySelector(sel + ' .katex')); getSelection().removeAllRanges(); getSelection().addRange(r); }, M);
      assert.equal((await copyEvent(t.page)).plain, '$a_1 + b_1$');
      assert.equal(await t.page.evaluate(() => !!document.querySelector('script[src*="copy-tex"]')), false);
      // 9. A diagram: its source fence; a remote image chip and a local thumbnail: their Markdown.
      const D = row('a6');
      await selectText(t.page, D, 'A diagram', 2, D, 'now', 3);
      assert.equal(await md(t.page), 'diagram:\n\n```mermaid\ngraph TD\nA-->B\n```\n\nSee ![shot](https://example.com/s.png) and ![local](/w/proj/pic.png) now');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: across messages, a long prompt, the setting, plain text`, opt, async () => {
    const t = await setUp(engine);
    try {
      // 10. A prompt (as written) → a working message in a closed fold (not drawn) → an answer: a blank
      // line apart; the fold's summary, tool cards, footers and copy buttons left out.
      await selectText(t.page, row('u1'), 'check', 0, row('a1'), 'alpha', 5);
      assert.equal(await md(t.page), 'check my_file *now*\n\nSay **alpha**');
      // The fold open: its working message is copied; its tool cards are not.
      await t.page.click('.wk-h');
      await t.frame();
      await selectText(t.page, row('u1'), 'check', 0, row('a1'), 'alpha', 5);
      assert.equal(await md(t.page), 'check my_file *now*\n\nWorking on **it** now.\n\nSay **alpha**');
      // 11. A long Markdown prompt's preview (its first 8 lines) whole, and expanded.
      await t.page.evaluate(sel => { const r = document.createRange(); r.selectNodeContents(document.querySelector(sel)); getSelection().removeAllRanges(); getSelection().addRange(r); }, row('u2') + ' .node-user');
      assert.equal(await md(t.page), LONG_USER.split('\n').slice(0, 8).join('\n'));
      await t.page.click(row('u2') + ' .more-l');
      await t.frame();
      await t.page.evaluate(sel => { const r = document.createRange(); r.selectNodeContents(document.querySelector(sel)); getSelection().removeAllRanges(); getSelection().addRange(r); }, row('u2') + ' .node-user');
      assert.equal(await md(t.page), LONG_USER);
      await selectText(t.page, row('u2'), 'step', 1, row('u2'), 'line 3', 4);
      // `line 3` continues the list item (a lazy line): inside one item, its inline Markdown alone.
      assert.equal(await md(t.page), '**tep** 2\nline');
      // 13. "Copy as Plain Text": the text as drawn.
      await selectText(t.page, row('a1'), 'Say', 0, row('a1'), 'deep', 4);
      assert.equal(await plain(t.page), 'Say alpha and nested deep');
      // The setting off: the page does not take the copy (the engine's own runs).
      await t.page.evaluate(() => yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', copyMarkdown: false}));
      await t.frame();
      await selectText(t.page, row('a1'), 'Say', 0, row('a1'), 'deep', 4);
      const off = await copyEvent(t.page);
      assert.equal(off.taken, false);
      assert.equal(off.plain, '');
      // Nothing selected: ''.
      await t.page.evaluate(() => getSelection().removeAllRanges());
      assert.equal(await md(t.page), '');
      assert.equal(await plain(t.page), '');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // 12. A selection reaching past the rows the list keeps drawn: started at the top, the view moved to the
  // bottom, ended there. The start's row stays drawn (it is not taken out under the selection) and the copy
  // has the first answer's selected part, every prompt between and the last answer's part.
  test(`${engine}: a selection longer than the list's window copies whole`, opt, async () => {
    const t = await openPage({engine, width: 800, height: 600});
    try {
      await load(t.page, longConversation(40));
      await t.frame();
      await t.page.evaluate(() => yahuiChat.scrollToTop());
      await t.frame();
      await t.page.evaluate(() => {
        const p = document.querySelector('.row[data-key="a0"] .ans p');
        const r = document.createRange();
        r.setStart(p.firstChild, 2);
        r.setEnd(p.firstChild, 5);
        getSelection().removeAllRanges();
        getSelection().addRange(r);
      });
      await t.frame();
      await t.page.evaluate(() => yahuiChat.jumpToLatest());
      await t.frame();
      await t.frame();
      assert.equal(await t.page.evaluate(() => !!document.querySelector('.row[data-key="a0"]')), true, 'the start row kept drawn');
      await t.page.evaluate(() => getSelection().extend(document.querySelector('.row[data-key="a39"] .ans p').firstChild, 4));
      await t.frame();
      const out = await md(t.page);
      assert.ok(out.startsWith('swer 0\n\n'), out.slice(0, 40));
      assert.ok(out.endsWith('\n\nAnsw'), out.slice(-40));
      for (let i = 1; i < 40; i++) assert.ok(out.includes('Prompt number ' + i + '\n'), 'prompt ' + i);
      assert.equal((out.match(/Prompt number/g) || []).length, 39);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // 14. Round trip: random selections over hand-written Markdown (no tables, formulas or images: those copy
  // more than the selection by design). The copy drawn by the same renderer has the selection's text.
  test(`${engine}: a copy draws the text it was copied from (random selections)`, opt, async () => {
    const t = await setUp(engine);
    try {
      const fails = await t.page.evaluate(() => {
        const norm = s => s.replace(/\s+/g, ' ').trim();
        const vis = r => { const f = r.cloneContents(); for (const x of f.querySelectorAll('.cpy, [hidden], .katex-mathml')) x.remove(); return f.textContent; };
        const drawn = m => { const d = document.createElement('div'); d.innerHTML = YahuiChatRender.mdBlocks(m).map(b => b.html).join(''); for (const x of d.querySelectorAll('.cpy')) x.remove(); return d.textContent; };
        let seed = 3;
        const rnd = n => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; };
        const out = [];
        for (const key of ['a1', 'a2', 'a4']) {
          const box = document.querySelector(`.row[data-key="${key}"] .ans`);
          const pts = [];
          const tw = document.createTreeWalker(box, NodeFilter.SHOW_TEXT);
          for (let n; (n = tw.nextNode());) if (!n.parentElement.closest('.cpy')) for (let i = 0; i <= n.data.length; i++) pts.push([n, i]);
          for (const e of box.querySelectorAll('*')) if (!e.closest('.cpy')) for (let i = 0; i <= e.childNodes.length; i++) pts.push([e, i]);
          for (let k = 0; k < 300; k++) {
            const a = pts[rnd(pts.length)], b = pts[rnd(pts.length)];
            const r = document.createRange();
            r.setStart(a[0], a[1]); r.setEnd(b[0], b[1]);
            if (r.collapsed) { r.setStart(b[0], b[1]); r.setEnd(a[0], a[1]); }
            const want = norm(vis(r));
            if (!want) continue;
            getSelection().removeAllRanges();
            getSelection().addRange(r);
            const got = yahuiChat.selectionText('markdown');
            // The whole answer copies its source, which has a link definition the drawing does not show.
            if (norm(got) === want || norm(drawn(got)) === want) continue;
            out.push({want, got});
          }
        }
        return JSON.stringify(out.slice(0, 5));
      });
      assert.equal(fails, '[]');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // A block an answer gains as it grows (drawn into the kept answer, not the whole row again) keeps its source too.
  test(`${engine}: a growing answer's new blocks copy their source`, opt, async () => {
    const t = await openPage({engine, width: 900, height: 900});
    try {
      const turns = [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}];
      const a = rev => ({id: 'g1', kind: 'assistant_message', phase: 'answer', final: true, turn_id: 'T1', position: '256', revision: String(rev), created_at: '2026-01-01T10:00:00Z',
        blocks: text(rev === 1 ? 'First *para*.' : 'First *para*.\n\nSecond __bold__ para.')});
      await load(t.page, {items: [a(1)], turns});
      await t.frame();
      await t.page.evaluate(() => { window.__first = document.querySelector('.row[data-key="g1"] [data-assistant-block]'); });
      await t.page.evaluate(x => yahuiChat.apply({upserts: [JSON.stringify(x)]}), a(2));
      await t.frame();
      assert.equal(await t.page.evaluate(() => document.querySelector('.row[data-key="g1"] [data-assistant-block]') === window.__first), true, 'the first block kept');
      await selectText(t.page, row('g1'), 'para', 1, row('g1'), 'Second', 0);
      await t.page.evaluate(() => { const r = getSelection().getRangeAt(0); const p = document.querySelectorAll('.row[data-key="g1"] p')[1]; r.setEnd(p.lastChild, p.lastChild.data.length); });
      assert.equal(await md(t.page), '*ara*.\n\nSecond __bold__ para.');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the sub-agent panel copies on its own`, opt, async () => {
    const t = await openPage({engine, width: 1100, height: 900});
    try {
      const c = conversation();
      c.items.push({id: 'sa', kind: 'tool_call', name: 'spawn_agent', tool_kind: 'agent', state: 'succeeded', call_id: 'ks', locations: [], summary: 'helper',
        display: {type: 'task', task_id: 'ks', description: 'helper'}, position: String(256 * 300), revision: '1', turn_id: 'T9', created_at: '2026-01-01T10:00:00Z'});
      c.live = {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [],
        tasks: [{id: 'ks', kind: 'subagent', state: 'completed', title: 'helper', launched_by: 'sa', child_conversation: 'child-1'}]};
      await load(t.page, c);
      await t.frame();
      await t.page.click('.row[data-key="fold:sa"] .wk-h');
      await t.frame();
      await t.page.click('.sa-open');
      const child = {id: 'cm', kind: 'assistant_message', phase: 'answer', turn_id: 'C1', position: '256', revision: '1', blocks: text('Child **found** it.\n\n- one\n- two')};
      await t.page.evaluate(x => yahuiChat.child.apply({header: {turns: [{id: 'C1', position: '0', revision: '1', state: 'ended', outcome: 'completed'}], info: {}, live: null, capabilities: {}, has_more: false},
        upserts: [JSON.stringify(x)]}), child);
      await t.frame();
      await selectText(t.page, '#child .sa-rows', 'found', 2, '#child .sa-rows', 'two', 2);
      assert.equal(await md(t.page), '**und** it.\n\n- one\n- tw');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
