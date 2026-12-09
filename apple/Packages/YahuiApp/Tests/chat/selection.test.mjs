// node --test apple/Packages/YahuiApp/Tests/chat/selection.test.mjs
// A selection across wrapped lines is painted over the text column only
// (on the Mac the highlight reached both window edges).
// WebKit fills a selection's gaps (line end to edge, between blocks) out to
// the nearest selection root; for the rows that was the scroller, the window
// wide. The text column (#rows, the sub-agent panel's .sa-rows) is now the
// root. Chromium does not paint gaps that way, so:
//  - in Chromium: the selected text's rects (Range.getClientRects) lie in
//    the content box of each block, and the column is a selection root;
//  - in WebKit (when Playwright's WebKit is installed, e.g. with
//    PLAYWRIGHT_BROWSERS_PATH): the painted highlight (screenshot with and
//    without the selection) stays within the block, and within the column
//    for a selection across paragraphs and rows. This is the check that
//    fails without the fix.
// Made-up conversation: user and agent messages, a list, a code block, a
// table, a quote, a message in an open work fold, the sub-agent panel.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {existsSync} from 'node:fs';
import {pathToFileURL} from 'node:url';
import {openPage, pagePath, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);

const long = 'Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore. '.repeat(3);
const text = s => [{type: 'text', body: {text: s}}];
const md = long + '\n\n- ' + long + '\n- second item\n\n```\nfirst code line\nsecond code line\n```\n\n| head | b |\n|---|---|\n| ' + long + ' | x |\n\n> ' + long;

function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  const items = [
    at({id: 'u1', kind: 'user_message', blocks: text(long)}),
    at({id: 'c1', kind: 'tool_call', name: 'spawn_agent', tool_kind: 'agent', state: 'succeeded', call_id: 'k', locations: [], summary: 'helper',
      display: {type: 'task', task_id: 'k', description: 'helper'}}),
    at({id: 'm1', kind: 'assistant_message', phase: 'commentary', blocks: text(long)}),
    at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text(md)}),
  ];
  const turns = [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}];
  const live = {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [],
    tasks: [{id: 'k', kind: 'subagent', state: 'completed', title: 'helper', launched_by: 'c1', child_conversation: 'child-1'}]};
  return {items, turns, live};
}

async function setUp(page) {
  const c = conversation();
  await page.evaluate(c => {
    yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''});
    yahuiChat.reset({});
    yahuiChat.apply({header: {turns: c.turns, info: {}, live: c.live, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
  }, c);
  await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
  await page.click('.wk-h');
  await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
}

async function openPanel(page) {
  await page.click('.sa-open');
  const child = {id: 'cm', kind: 'assistant_message', phase: 'answer', turn_id: 'C1', position: '256', revision: '1', blocks: text(long + '\n\n' + long)};
  await page.evaluate(x => yahuiChat.child.apply({header: {turns: [{id: 'C1', position: '0', revision: '1', state: 'ended', outcome: 'completed'}], info: {}, live: null, capabilities: {}, has_more: false},
    upserts: [JSON.stringify(x)]}), child);
  await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
}

// Blocks to select in: a selector and how many text characters to leave at each end.
const BLOCKS = [
  ['agent paragraph', '.row[data-key="a1"] p'],
  ['user message', '.node-user'],
  ['list item', '.row[data-key="a1"] li'],
  ['code block', '.row[data-key="a1"] pre'],
  ['table cell', '.row[data-key="a1"] td'],
  ['quote', '.row[data-key="a1"] blockquote'],
  ['work fold message', '.wk-b .wmsg'],
];

/** Selects inside `sel` across at least two lines; returns the block's content box. */
function selectIn(sel) {
  const el = document.querySelector(sel);
  if (!el) return null;
  el.scrollIntoView({block: 'center'});
  const w = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  const n = [];
  while (w.nextNode()) if (w.currentNode.data.trim()) n.push(w.currentNode);
  const r = document.createRange();
  const first = n[0], last = n[n.length - 1];
  if (n.length === 1 || first === last) { r.setStart(first, Math.min(20, first.length >> 3)); r.setEnd(first, first.length - Math.min(20, first.length >> 3)); }
  else { r.setStart(first, Math.min(5, first.length - 1)); r.setEnd(last, Math.max(1, last.length - 5)); }
  getSelection().removeAllRanges();
  getSelection().addRange(r);
  const cs = getComputedStyle(el), b = el.getBoundingClientRect();
  const box = {left: b.left + parseFloat(cs.borderLeftWidth) + parseFloat(cs.paddingLeft), right: b.right - parseFloat(cs.borderRightWidth) - parseFloat(cs.paddingRight)};
  const rects = [...r.getClientRects()].filter(x => x.width > 0).map(x => ({left: x.left, right: x.right, top: x.top}));
  return {box, rects, lines: new Set(rects.map(x => Math.round(x.top))).size, col: document.querySelector('#rows').getBoundingClientRect().toJSON()};
}

test('Chromium: the selected text stays in each block\'s content box; the column is the selection root', {skip}, async () => {
  const {browser, page, errors} = await openPage({width: 1400, height: 900});
  try {
    await setUp(page);
    for (const [what, sel] of BLOCKS) {
      const s = await page.evaluate(selectIn, sel);
      assert.ok(s, `${what}: drawn`);
      assert.ok(s.lines >= 2, `${what}: across two lines (${s.lines})`);
      for (const r of s.rects) {
        assert.ok(r.left >= s.box.left - 1 && r.right <= s.box.right + 1, `${what}: ${Math.round(r.left)}-${Math.round(r.right)} outside ${Math.round(s.box.left)}-${Math.round(s.box.right)}`);
      }
    }
    // The text column (narrower than the window) is the selection root:
    // an identity transform, no layout change.
    const col = await page.evaluate(() => {
      const r = document.querySelector('#rows'), cs = getComputedStyle(r), b = r.getBoundingClientRect();
      return {transform: cs.transform, left: b.left, width: b.width, window: innerWidth};
    });
    assert.notEqual(col.transform, 'none');
    assert.ok(col.width < col.window - 100 && col.left > 50, JSON.stringify(col));
    await openPanel(page);
    assert.notEqual(await page.evaluate(() => getComputedStyle(document.querySelector('#child .sa-rows')).transform), 'none');
    const s = await page.evaluate(selectIn, '#child .sa-rows p');
    assert.ok(s && s.lines >= 2);
    for (const r of s.rects) assert.ok(r.left >= s.box.left - 1 && r.right <= s.box.right + 1, 'panel paragraph');
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});

// ---------------------------------------------------------------------------
// WebKit: what is painted.

let webkit = null;
for (const m of ['playwright', '/opt/node-tools/node_modules/playwright', '/opt/node22/lib/node_modules/playwright']) {
  try { webkit = require(m).webkit; break; } catch { /* not installed */ }
}
const hasWebKit = (() => { try { return !!webkit && existsSync(webkit.executablePath()); } catch { return false; } })();

/** The horizontal extent of what the selection painted: the pixels that differ from the same screen without it. */
async function painted(page, select) {
  const PNG = pngLib();
  await page.evaluate(() => getSelection().removeAllRanges());
  await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
  const info = await select();
  const before = PNG.sync.read(await page.evaluate(() => getSelection().removeAllRanges()).then(() => page.screenshot()));
  await select();
  await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
  const after = PNG.sync.read(await page.screenshot());
  let min = Infinity, max = -Infinity;
  for (let y = 0; y < before.height; y++) for (let x = 0; x < before.width; x++) {
    const i = (y * before.width + x) * 4;
    if (Math.abs(before.data[i] - after.data[i]) + Math.abs(before.data[i + 1] - after.data[i + 1]) + Math.abs(before.data[i + 2] - after.data[i + 2]) > 6) {
      if (x < min) min = x;
      if (x > max) max = x;
    }
  }
  return {info, min, max};
}
/** Playwright's own PNG decoder (by file path: the package does not export it). */
function pngLib() {
  for (const m of ['playwright', '/opt/node-tools/node_modules/playwright', '/opt/node22/lib/node_modules/playwright']) {
    try { return require(require.resolve(m + '/package.json').replace(/playwright\/package\.json$/, 'playwright-core/lib/utilsBundle.js')).PNG; } catch { /* next */ }
  }
  throw new Error('no PNG decoder');
}

test('WebKit: the painted highlight stays over the text, across lines, paragraphs and rows',
  {skip: hasWebKit ? false : 'Playwright WebKit not installed'}, async () => {
    const browser = await webkit.launch();
    try {
      const page = await browser.newPage({viewport: {width: 1400, height: 900}});
      const errors = [];
      page.on('pageerror', e => errors.push(String(e)));
      await page.addInitScript(() => { window.webkit = {messageHandlers: {yahui: {postMessage: () => {}}}}; });
      await page.goto(pathToFileURL(pagePath).href);
      await setUp(page);
      for (const [what, sel] of BLOCKS) {
        const {info, min, max} = await painted(page, () => page.evaluate(selectIn, sel));
        assert.ok(Number.isFinite(min), `${what}: something painted`);
        assert.ok(min >= info.box.left - 1 && max <= info.box.right + 1,
          `${what}: painted ${min}-${max}, text ${Math.round(info.box.left)}-${Math.round(info.box.right)}`);
      }
      // Across paragraphs of one answer, and from the user's message into the answer (across rows): within the column.
      for (const [from, to] of [['.row[data-key="a1"] p', '.row[data-key="a1"] blockquote'], ['.node-user', '.row[data-key="a1"] p']]) {
        const {info, min, max} = await painted(page, () => page.evaluate(([f, t]) => {
          const first = s => { const w = document.createTreeWalker(document.querySelector(s), NodeFilter.SHOW_TEXT); while (w.nextNode()) if (w.currentNode.length > 40) return w.currentNode; return null; };
          document.querySelector(f).scrollIntoView({block: 'start'});
          const r = document.createRange(); r.setStart(first(f), 20); r.setEnd(first(t), 60);
          getSelection().removeAllRanges(); getSelection().addRange(r);
          return {box: document.querySelector('#rows').getBoundingClientRect().toJSON()};
        }, [from, to]));
        assert.ok(min >= info.box.left - 1 && max <= info.box.right + 1, `${from} → ${to}: painted ${min}-${max}, column ${Math.round(info.box.left)}-${Math.round(info.box.right)}`);
      }
      // The sub-agent panel.
      await openPanel(page);
      const {info, min, max} = await painted(page, () => page.evaluate(selectIn, '#child .sa-rows p'));
      assert.ok(min >= info.box.left - 1 && max <= info.box.right + 1, `panel: painted ${min}-${max}, text ${Math.round(info.box.left)}-${Math.round(info.box.right)}`);
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  });

// The user's bubble (Mac Chromium): a space at the end of a wrapped line hung past the
// bubble's text (pre-wrap lets preserved spaces hang), so its selection did too. At window widths
// one pixel apart some line ends on a space: every selected character stays in the text box.
for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the user's message, selected whole at many widths: no character (a line's last space included) past its text box`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const {browser, page, errors} = await openPage({engine, width: 1000, height: 900});
    try {
      await setUp(page);
      const bad = [];
      for (let w = 900; w <= 1100; w += 3) {
        await page.setViewportSize({width: w, height: 900});
        await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
        const out = await page.evaluate(() => {
          const el = document.querySelector('.node-user');
          const cs = getComputedStyle(el), b = el.getBoundingClientRect();
          const left = b.left + parseFloat(cs.borderLeftWidth) + parseFloat(cs.paddingLeft);
          const right = b.right - parseFloat(cs.borderRightWidth) - parseFloat(cs.paddingRight);
          const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
          const found = [];
          while (walk.nextNode()) {
            const n = walk.currentNode;
            for (let i = 0; i < n.length; i++) {
              const r = document.createRange(); r.setStart(n, i); r.setEnd(n, i + 1);
              for (const x of r.getClientRects()) if (x.width > 0 && (x.right > right + 1 || x.left < left - 1)) found.push(`${JSON.stringify(n.data[i])} ${Math.round(x.left)}-${Math.round(x.right)} outside ${Math.round(left)}-${Math.round(right)}`);
            }
          }
          return found;
        });
        if (out.length) bad.push(`width ${w}: ${out[0]}`);
      }
      assert.deepEqual(bad, []);
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  });
}
