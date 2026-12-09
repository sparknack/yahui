// node --test apple/Packages/YahuiApp/Tests/chat/markalign.test.mjs
// Row marks sit on their text, in Chromium and WebKit:
// - every status mark (the spinner, the dashed ring, the amber ?, a
//   disclosure, a tool's kind icon, a notice's dot or icon, a task notice's
//   circle, the dock's spinners) is centred vertically on its text's line;
//   the ? circle (15 px) once overflowed the 12 px mark box of a tool row and
//   a fold's head and sat low and to the right;
// - a status circle's symbol (✓ ✕ ■ ▸) is drawn centred in its circle: a
//   font glyph from a fallback font sat off centre;
// - notices and one-line rows keep one text column: an error notice's dot
//   (7 px) is narrower than an info notice's icon (13 px) and a task notice's
//   circle (15 px), and its source name started left of the others.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';
import {statesConversation} from './states.fixture.mjs';

const now = Date.now();
const iso = ms => new Date(now - ms).toISOString();
const text = s => [{type: 'text', body: {text: s}}];

/** The states conversation with an info notice and the task notices of every state. */
function conversation() {
  const c = statesConversation();
  const at = c.items.findIndex(i => i.id === 'tn-bad') + 1;
  const extra = [
    {id: 'n-info', kind: 'notice', turn_id: 'T0', level: 'info', text: 'Model switched for this turn'},
    {id: 'tn-stop', kind: 'task_notice', turn_id: 'T0', state: 'stopped', title: 'Watch'},
    {id: 'tn-run', kind: 'task_notice', turn_id: 'T0', state: 'running', title: 'Index'},
  ];
  c.items.splice(at, 0, ...extra.map((x, i) => Object.assign({position: String(c.items[at - 1].position * 1 + i + 1), revision: '1', created_at: iso(60000)}, x)));
  c.provider = 'claude'; c.agentName = 'Claude Code';
  return c;
}

/** A running turn whose live call waits for an answer (the fold closed: its head and live row say "?"). */
function asking() {
  const turns = [{id: 'T0', position: '256', revision: '1', state: 'running', started_at: iso(50000)}];
  const items = [
    {id: 'u0', kind: 'user_message', turn_id: 'T0', position: '256', revision: '1', created_at: iso(50000), blocks: text('Tidy the flags')},
    {id: 'r0', kind: 'tool_call', turn_id: 'T0', position: '512', revision: '1', created_at: iso(40000), name: 'Read', tool_kind: 'read', state: 'succeeded', call_id: 'k0', locations: [], display: {type: 'read', path: '/w/src/cli.rs'}},
    {id: 'e0', kind: 'tool_call', turn_id: 'T0', position: '768', revision: '1', created_at: iso(3000), started_at: iso(3000), name: 'Edit', tool_kind: 'edit', state: 'running', call_id: 'k1', locations: [], display: {type: 'diff', path: '/w/src/cli.rs'}},
  ];
  const live = {activity: {state: 'working', since: iso(50000)},
    requests: [{id: 'q0', kind: 'permission', tool_call: 'e0', title: 'Edit src/cli.rs', options: [{id: 'y', label: 'Allow', kind: 'allow_once'}]}]};
  return {items, turns, live, provider: 'claude', agentName: 'Claude Code', capabilities: {available: ['prompt.submit', 'request.answer'], unavailable: {}}};
}

/** For each row matched by `row`: the vertical centre of its mark (`mark`) against the centre of
 * its text's first line (`txt`: the first text in it), and the mark's box. */
const measure = (page, row, mark, txt) => page.evaluate(([row, mark, txt]) => {
  const firstText = el => {
    const w = document.createTreeWalker(el, NodeFilter.SHOW_TEXT, {acceptNode: n => n.data.trim() ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP});
    return w.nextNode();
  };
  return [...document.querySelectorAll(row)].map(r => {
    const m = r.querySelector(mark), x = txt === ':self' ? r : r.querySelector(txt);
    if (!m || !x) return {missing: !m ? mark : txt};
    const n = firstText(x);
    if (!n) return {missing: 'text'};
    const range = document.createRange();
    range.setStart(n, 0); range.setEnd(n, 1);
    const t = range.getClientRects()[0], b = m.getBoundingClientRect();
    return {mark: (b.top + b.bottom) / 2, text: (t.top + t.bottom) / 2, w: b.width, h: b.height, label: (r.textContent || '').trim().slice(0, 30)};
  });
}, [row, mark, txt]);

const ROWS = [
  // [what, row, mark, text]
  ['tool row: spinner, ring, ? or disclosure', '.wk-r', '.lead > *', '.n'],
  ['tool row: kind icon', '.wk-r', '.ki', '.n'],
  ['fold head: spinner, ? or disclosure', '.wk-h', '.lead > *', '.tt'],
  ['thinking row: spinner', '.yx-think-row', '.yx-spin', ':self'],
  ['notice: dot, icon or spinner', '.yx-notice', '.mk > *', '.src'],
  ['task notice: circle', '.nl', '.ic > *', '.tx'],
  ['dock: spinner or mark', '#dock-activity .tb', ':scope > .yx-spin, :scope > .ok', ':scope > b'],
];

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: every row mark is centred on its text's line`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900, height: 1600});
    try {
      const wrong = [], seen = new Set(), offs = [];
      const check = async () => {
        for (const [what, row, mark, txt] of ROWS) {
          for (const r of await measure(t.page, row, mark, txt)) {
            if (r.missing) continue;
            seen.add(what);
            const off = r.mark - r.text;
            offs.push(off);
            if (Math.abs(off) > 1) wrong.push(`${what} (${r.label}): ${off.toFixed(1)} px off its text's centre (mark ${r.w.toFixed(1)}×${r.h.toFixed(1)})`);
          }
        }
      };
      // Every state, the fold with a tool of each state open.
      await load(t.page, conversation());
      await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, canStop: true}));
      await t.frame();
      await check();
      await t.page.evaluate(() => { const k = JSON.parse(yahuiChat.rowKeys('fold')).find(k => k.includes('tool-preparing')); yahuiChat.act('fold', k); });
      await t.frame();
      await check();
      // A call waiting for an answer: the closed fold's head and its live row show the ?.
      await load(t.page, asking());
      await t.frame();
      assert.equal(await t.page.locator('.wk-h .lead .st-ask').count(), 1, "the fold head's ?");
      assert.equal(await t.page.locator('.wk-r .lead .st-ask').count(), 1, "the live row's ?");
      await check();
      for (const [what] of ROWS) assert.ok(seen.has(what), `${what}: drawn and measured`);
      assert.deepEqual(wrong, []);
      // And alike: every mark sits the same way on its text (one font, one rule), within a pixel.
      assert.ok(Math.max(...offs) - Math.min(...offs) <= 1, `marks sit alike on their text: ${Math.min(...offs).toFixed(1)} to ${Math.max(...offs).toFixed(1)} px`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a status circle's symbol is drawn centred in it, not a font glyph`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900, height: 1600});
    try {
      await load(t.page, conversation());
      await t.frame();
      const marks = await t.page.evaluate(() => [...document.querySelectorAll('.nl .ic > .st-ic')].map(el => {
        const b = el.getBoundingClientRect();
        // The symbol: the pseudo element, centred in the circle by the circle's grid (below).
        const s = getComputedStyle(el, '::before');
        return {cls: el.className, glyph: el.textContent, content: s.content, mask: s.webkitMaskImage || s.maskImage, w: parseFloat(s.width), h: parseFloat(s.height), box: b.width};
      }));
      assert.equal(marks.length, 4, 'finished, failed, stopped and running task notices');
      for (const m of marks) {
        assert.equal(m.glyph, '', `${m.cls}: no font glyph`);
        assert.ok(m.mask && m.mask !== 'none', `${m.cls}: its symbol is a mask`);
        assert.ok(m.w > 0 && m.w < m.box && m.h > 0, `${m.cls}: the symbol fits in its circle`);
      }
      // The symbol's box is centred in the circle (the circle is a grid centring its one item).
      const centred = await t.page.evaluate(() => [...document.querySelectorAll('.nl .ic > .st-ic')].every(el => {
        const s = getComputedStyle(el);
        return s.display.includes('grid') && (s.placeItems === 'center' || (s.alignItems === 'center' && s.justifyItems === 'center'));
      }));
      assert.ok(centred, 'the circle centres its symbol');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: notices and one-line rows keep one text column, whatever their mark`, {skip: sk}, async () => {
    for (const width of [900, 390]) {
      const t = await openPage({engine, width, height: 1600});
      try {
        await load(t.page, conversation());
        await t.frame();
        const lefts = await t.page.evaluate(() => [
          ...[...document.querySelectorAll('.yx-notice')].map(r => ['notice ' + (r.querySelector('.lv') || {}).textContent, r.querySelector('.src').getBoundingClientRect().left]),
          ...[...document.querySelectorAll('.nl')].filter(r => r.querySelector('.ic')).map(r => ['row ' + r.querySelector('.tx b').textContent, r.querySelector('.tx').getBoundingClientRect().left]),
        ]);
        assert.ok(lefts.some(([w]) => w === 'notice Error') && lefts.some(([w]) => w === 'notice Info') && lefts.some(([w]) => w.startsWith('row ')), 'error and info notices, task notices');
        const x0 = lefts[0][1];
        const off = lefts.filter(([, x]) => Math.abs(x - x0) > 0.5).map(([w, x]) => `${w}: ${(x - x0).toFixed(1)} px`);
        assert.deepEqual(off, [], `width ${width}: text starts at one column`);
      } finally { await t.browser.close(); }
    }
  });
}
