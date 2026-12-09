// node --test apple/Packages/YahuiApp/Tests/chat/tables.test.mjs
// Markdown tables in an answer (render.js boxTables, shared.css .md-tbl):
// - a short cell never breaks inside a word, however many columns there are;
// - a table first lays out inside the message's width: a cell with long inline
//   code wraps (the code breaks anywhere), the table is no wider than the
//   message, nothing is clipped and nothing scrolls;
// - a table whose narrowest layout is wider than the message grows into the
//   margins beside the column, centred on the message (the same on both
//   sides), without scrolling when that is enough;
// - a table too wide even for the margins scrolls sideways inside its box, the
//   box at most the pane's width less a gutter on each side; the page never
//   scrolls or widens sideways.
// CONSTRUCTED data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
// No space or hyphen: nothing a line may break at but the rule under test.
const LONG = '/Users/example/projects/demo/' + 'averylongdirectoryname/'.repeat(8) + 'guard/hooks/pre-commit.sh';

function table(cols, cell) {
  const head = '| ' + Array.from({length: cols}, (_, i) => 'Column ' + i).join(' | ') + ' |';
  const rule = '|' + ' --- |'.repeat(cols);
  const row = r => '| ' + Array.from({length: cols}, (_, i) => cell(r, i)).join(' | ') + ' |';
  return [head, rule, row(0), row(1)].join('\n');
}

function conversation(md) {
  const at = (id, p, x) => Object.assign({id, turn_id: 'T1', position: String(p * 256), revision: '1', created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    items: [
      at('u1', 1, {kind: 'user_message', blocks: text('Where are the hooks?')}),
      at('a1', 2, {kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Here they are:\n\n' + md + '\n\nThat is all.')}),
    ],
    turns: [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
  };
}

/** The answer's, the table box's and the table's boxes, the box's scrolling, and the page's sideways overflow. */
function measure(page) {
  return page.evaluate(() => {
    const r = el => { const b = el.getBoundingClientRect(); return {left: b.left, right: b.right, width: b.width}; };
    const sc = document.querySelector('.scroller'), box = document.querySelector('.ans .md-tbl-box');
    if (!box) return {missing: true};
    const tbl = box.querySelector('table');
    return {
      ans: r(document.querySelector('.ans')), box: r(box), table: r(tbl),
      scrollW: box.scrollWidth, clientW: box.clientWidth, overflowX: getComputedStyle(box).overflowX,
      pane: sc.clientWidth,
      pageOverflow: Math.max(sc.scrollWidth - sc.clientWidth, document.documentElement.scrollWidth - window.innerWidth,
        document.body.scrollWidth - window.innerWidth),
    };
  });
}

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: a table with long inline code wraps inside the message's width`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 1400, height: 900});
    try {
      await load(t.page, conversation(table(3, (r, i) => i === 1 ? '`' + LONG + '`' : 'hook ' + r)));
      await t.frame();
      const m = await measure(t.page);
      assert.ok(!m.missing, 'the table is in its box');
      assert.ok(m.table.width <= m.ans.width + 0.5, `table ${m.table.width} within the message ${m.ans.width}`);
      assert.ok(m.box.left >= m.ans.left - 0.5 && m.box.right <= m.ans.right + 0.5, JSON.stringify(m));
      assert.ok(m.scrollW <= m.clientW + 1, `nothing hidden in the box: ${m.scrollW} > ${m.clientW}`);
      assert.equal(m.pageOverflow, 0, 'the page does not overflow sideways');
      // The long code wraps onto several lines inside its cell, which ends inside the table.
      const wrap = await t.page.evaluate(() => {
        const code = document.querySelector('.md-tbl td code'), cell = code.closest('td');
        const lines = new Set([...code.getClientRects()].map(x => Math.round(x.top))).size;
        return {lines, codeRight: code.getBoundingClientRect().right, cellRight: cell.getBoundingClientRect().right};
      });
      assert.ok(wrap.lines > 1, `the code wraps: ${wrap.lines} lines`);
      assert.ok(wrap.codeRight <= wrap.cellRight + 0.5, JSON.stringify(wrap));
      // Short cells keep their own width (no minimum on them).
      const short = await t.page.evaluate(() => [...document.querySelectorAll('.md-tbl td')].filter(c => !c.classList.contains('w')).length);
      assert.equal(short, 4, 'only the cells with long text have a minimum width');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: short cells never break inside a word, however many long columns share the message`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 1100, height: 900});
    try {
      // A benchmark table: seven columns of long cells (`.w`, 8em each, together about the message's
      // width) and two of short ones. Under the long columns' minimums the table takes its narrowest
      // layout, where a short column gets only its narrowest width: that must be its longest word.
      const names = ['dataset (phase)', 'eq_sel', 'in_100', 'in_1000', 'notin_100', 'unary_1%', 'binary_10%', 'unary_50%', 'not_gt'];
      const short = [5, 6];
      const head = '| ' + names.join(' | ') + ' |', rule = '|' + ' --- |'.repeat(names.length);
      const cell = (r, i) => i === 0 ? '`int32 d=' + (10 * (r + 1)) + '` (bitmap)'
        : short.includes(i) ? (r === 2 ? '' : '**1.' + (22 + i + r) + 'x**') : '**1.' + (20 + i) + 'x** (9' + i + '3/11' + r + '5)';
      const row = r => '| ' + names.map((_, i) => cell(r, i)).join(' | ') + ' |';
      const md = [head, rule, row(0), row(1), row(2), row(3)].join('\n');
      const broken = [];
      for (const messageWidth of ['standard', 'wide']) {
        for (const width of [700, 1100, 1500]) {
          await t.page.setViewportSize({width, height: 900});
          await load(t.page, Object.assign(conversation(md), {meta: {messageWidth}}));
          await t.frame();
          const found = await t.page.evaluate(() => {
            const out = [];
            for (const c of document.querySelectorAll('.md-tbl :is(th, td):not(.w)')) {
              // Each word on one line: a word's rects all share one top.
              const walker = document.createTreeWalker(c, NodeFilter.SHOW_TEXT);
              for (let n = walker.nextNode(); n; n = walker.nextNode()) {
                for (const m of n.data.matchAll(/\S+/g)) {
                  const r = document.createRange();
                  r.setStart(n, m.index); r.setEnd(n, m.index + m[0].length);
                  if (new Set([...r.getClientRects()].map(x => Math.round(x.top))).size > 1) out.push(m[0]);
                }
              }
            }
            return out;
          });
          if (found.length) broken.push(`${messageWidth} ${width}px: ${found.join(' ')}`);
          assert.equal((await measure(t.page)).pageOverflow, 0, `the page does not overflow sideways (${messageWidth} ${width}px)`);
        }
      }
      assert.deepEqual(broken, [], 'no word of a short cell is split across lines');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a table that cannot fit the message grows into both margins, centred`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 1700, height: 900});
    try {
      // 12 columns of long code: each wraps no narrower than 8em, more than the 900 px message.
      await load(t.page, conversation(table(12, (r, i) => '`component_identifier_' + r + '_' + i + '_abcdef`')));
      await t.frame();
      const m = await measure(t.page);
      assert.ok(!m.missing, 'the table is in its box');
      assert.ok(m.box.width > m.ans.width + 50, `the box is wider than the message: ${m.box.width} vs ${m.ans.width}`);
      const leftOver = m.ans.left - m.box.left, rightOver = m.box.right - m.ans.right;
      assert.ok(Math.abs(leftOver - rightOver) <= 1.5, `centred on the message: ${leftOver} left, ${rightOver} right`);
      assert.ok(m.box.left >= 0 && m.box.right <= m.pane, `inside the pane: ${m.box.left}–${m.box.right} of ${m.pane}`);
      assert.ok(m.scrollW <= m.clientW + 1, `the margins are enough: no scrolling (${m.scrollW} > ${m.clientW})`);
      assert.ok(m.table.width <= m.box.width + 0.5, 'the table inside its box');
      assert.equal(m.pageOverflow, 0, 'the page does not overflow sideways');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a table too wide even for the margins scrolls inside its box`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 1200, height: 900});
    try {
      await load(t.page, conversation(table(30, (r, i) => '`component_identifier_' + r + '_' + i + '_abcdef`')));
      await t.frame();
      const m = await measure(t.page);
      assert.ok(!m.missing, 'the table is in its box');
      assert.equal(m.overflowX, 'auto');
      assert.ok(m.scrollW > m.clientW + 100, `the box scrolls: ${m.scrollW} in ${m.clientW}`);
      assert.ok(m.box.width > m.ans.width + 50, 'the box takes the margins first');
      assert.ok(m.box.width <= 1200 - 2 * 24 + 1, `at most the pane less a gutter each side: ${m.box.width}`);
      assert.ok(m.box.left >= 0 && m.box.right <= m.pane, `inside the pane: ${m.box.left}–${m.box.right} of ${m.pane}`);
      assert.equal(m.pageOverflow, 0, 'the page does not overflow sideways');
      // Scrolled to its end, the last column shows whole inside the box: nothing is cut off.
      const end = await t.page.evaluate(() => {
        const box = document.querySelector('.ans .md-tbl-box');
        box.scrollLeft = 1e6;
        const cells = box.querySelectorAll('tr:first-child > :last-child');
        return {scrolled: box.scrollLeft, max: box.scrollWidth - box.clientWidth,
          lastRight: cells[cells.length - 1].getBoundingClientRect().right, boxRight: box.getBoundingClientRect().right};
      });
      assert.ok(end.scrolled > 0 && Math.abs(end.scrolled - end.max) <= 1, JSON.stringify(end));
      assert.ok(end.lastRight <= end.boxRight + 0.5, JSON.stringify(end));
      assert.equal((await measure(t.page)).pageOverflow, 0, 'scrolling the table does not move the page');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: with the message width at Full there are no margins: a table too wide scrolls within the message`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 1000, height: 900});
    try {
      await load(t.page, conversation(table(12, (r, i) => '`component_identifier_' + r + '_' + i + '_abcdef`')));
      await t.page.evaluate(() => yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', messageWidth: 'full'}));
      await t.frame();
      const m = await measure(t.page);
      assert.ok(m.box.left >= m.ans.left - 0.5 - 8 && m.box.right <= m.ans.right + 0.5 + 8, `no margin to take: ${JSON.stringify(m)}`);
      assert.ok(m.scrollW > m.clientW, 'the table scrolls in its box');
      assert.equal(m.pageOverflow, 0, 'the page does not overflow sideways');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
