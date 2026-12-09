// node --test apple/Packages/YahuiApp/Tests/chat/unrenderable.test.mjs
// Settings › Appearance › Chat › "Show items Yahui can't display" (off by
// default): the projection leaves out the placeholders for what Yahui cannot
// draw (unsupported records, gaps, encrypted thinking, unknown item kinds)
// and leaves nothing of them behind; the page (headless Chromium, when
// Playwright and Chrome are installed) follows the setting at once, keeping
// the reading position and counting nothing as new.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {existsSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

let pos = 0;
const it = (kind, extra) => Object.assign({id: kind[0] + (++pos), kind, position: String(pos * 256), revision: '1', turn_id: 't1'}, extra);
const tool = (state, extra) => it('tool_call', Object.assign({name: 'Bash', tool_kind: 'execute', state, call_id: 'c' + pos, locations: []}, extra));
const turn = (extra) => Object.assign({id: 't1', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 62000}, extra);
const types = rows => rows.map(r => r.type);
const keys = rows => rows.map(r => r.key);
const unsupported = extra => it('unsupported', Object.assign({label: 'custom:deploy-status', size: 120, preview: '{"a": 1}'}, extra));
const gap = extra => it('gap', Object.assign({reason: 'unreadable', bytes: 40, records: 1, retryable: false, turn_id: null}, extra));

test('which items are placeholders: unsupported (encrypted too), gap, encrypted thinking, an unknown kind', () => {
  pos = 0;
  for (const x of [unsupported(), unsupported({encrypted: true, preview: null}), gap(), gap({reason: 'missing'}), gap({reason: 'syncing'}),
    it('reasoning', {visibility: 'encrypted'}), it('hologram', {})]) assert.ok(P.isUnrenderable(x), x.kind);
  // Never covered: what needs the user or signals a real problem, and everything Yahui draws.
  for (const x of [it('notice', {text: 'API Error', level: 'error'}), it('notice', {text: 'x', level: 'warning'}), it('request_record', {request_kind: 'permission', decision: {outcome: 'denied'}}),
    it('boundary', {reason: 'session_changed'}), it('hook', {outcome: 'failed'}), it('compaction', {state: 'failed'}), tool('failed'), tool('unknown'),
    it('reasoning', {visibility: 'redacted'}), it('reasoning', {visibility: 'count_only'}), it('reasoning', {visibility: 'full'}),
    it('user_message', {blocks: []}), it('assistant_message', {blocks: []}), it('task_notice', {state: 'failed'})]) assert.ok(!P.isUnrenderable(x), x.kind);
});

test('off (the default): no row for them; on: drawn where they are', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []}), unsupported(), tool('succeeded'), it('reasoning', {visibility: 'encrypted'}), it('hologram', {}),
    it('assistant_message', {blocks: [], phase: 'answer'})];
  const off = P.project({items, turns: {t1: turn()}});
  assert.deepEqual(types(off.rows), ['top', 'user', 'fold', 'answer']);
  assert.equal(off.hidden, 3);
  assert.ok(!off.rows.some(r => (r.items || [r.item]).some(x => x && P.isUnrenderable(x))), 'not even inside a fold');
  const on = P.project({items, turns: {t1: turn()}, showUnrenderable: true});
  assert.deepEqual(types(on.rows), ['top', 'user', 'unsupported', 'fold', 'hologram', 'answer']);
  assert.equal(on.hidden, 0);
  assert.ok(on.rows[3].items.some(x => x.visibility === 'encrypted'), 'encrypted thinking is in the fold when shown');
});

test('no empty shells: a hidden gap no longer splits its turn; a group of hidden items leaves no row; one ending per turn', () => {
  pos = 0;
  // The gap (no turn) sits between two parts of turn t1, as a malformed line does in a transcript.
  const items = [it('user_message', {blocks: []}), tool('succeeded'), gap(), it('assistant_message', {blocks: [], phase: 'answer'}),
    gap({turn_id: null}), unsupported({turn_id: null}),
    it('user_message', {blocks: [], turn_id: 't2'}), tool('failed', {turn_id: 't2'})];
  const turns = {t1: turn({outcome: 'failed', error: {category: 'provider'}}), t2: turn({id: 't2', outcome: 'interrupted'})};
  const off = P.project({items, turns});
  assert.deepEqual(types(off.rows), ['top', 'user', 'fold', 'answer', 'outcome', 'user', 'fold', 'outcome']);
  assert.ok(off.rows[3].final, 'the answer is the turn\'s final answer again');
  assert.equal(new Set(keys(off.rows)).size, off.rows.length, 'every row once');
  assert.equal(off.hidden, 3);
  // Shown, the gap splits t1 as before (and the turn's ending is drawn after each part).
  const on = P.project({items, turns, showUnrenderable: true});
  assert.ok(types(on.rows).includes('gap') && types(on.rows).includes('unsupported'));
});

test('the counts stay honest: the fold counts tools only, with or without hidden thinking', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []}), it('reasoning', {visibility: 'encrypted'}), tool('succeeded'), it('reasoning', {visibility: 'encrypted'}), tool('succeeded'),
    it('assistant_message', {blocks: [], phase: 'answer'})];
  const off = P.project({items, turns: {t1: turn()}}), on = P.project({items, turns: {t1: turn()}, showUnrenderable: true});
  assert.equal(off.rows[2].summary.text, 'Worked for 1m 02s · 2 tools');
  assert.equal(on.rows[2].summary.text, off.rows[2].summary.text);
  assert.equal(off.rows[2].items.length, 2);
  assert.equal(on.rows[2].items.length, 4);
  assert.equal(on.rows[2].key, off.rows[2].key, 'the same fold row (its open state and the reading position on it survive a toggle)');
});

test('only hidden items: the empty row (no start line); with earlier pages: the top row only, to load them', () => {
  pos = 0;
  const items = [unsupported({turn_id: null}), gap()];
  assert.deepEqual(types(P.project({items, turns: {}}).rows), ['empty']);
  assert.deepEqual(types(P.project({items, turns: {}, hasMore: true}).rows), ['top']);
  assert.deepEqual(types(P.project({items, turns: {}, showUnrenderable: true}).rows), ['top', 'unsupported', 'gap']);
});

test('the start line dates from the first item drawn', () => {
  pos = 0;
  const items = [unsupported({turn_id: null, created_at: '2026-01-01T00:00:00Z'}), it('user_message', {blocks: [], turn_id: null, created_at: '2026-01-02T00:00:00Z'})];
  const off = P.project({items, turns: {}}), on = P.project({items, turns: {}, showUnrenderable: true});
  assert.equal(off.rows[0].start, '2026-01-02T00:00:00Z');
  assert.equal(on.rows[0].start, '2026-01-01T00:00:00Z');
  assert.notEqual(off.rows[0].ver, on.rows[0].ver, 'the start line is redrawn when it changes');
});

test('a running turn whose only work so far is hidden thinking says Thinking…, not Waiting', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []}), it('reasoning', {visibility: 'encrypted'})];
  const live = {activity: {state: 'working'}, requests: [], queue: [], tasks: []};
  const {rows} = P.project({items, agentName: 'Codex', turns: {t1: turn({state: 'running', outcome: null})}, live});
  assert.deepEqual(types(rows), ['top', 'user', 'working']);
  assert.equal(rows.at(-1).label, 'Thinking…');
});

// ---------------------------------------------------------------------------
// The page itself (headless Chromium): the live toggle.

const here = dirname(fileURLToPath(import.meta.url));
const pagePath = resolve(here, '../../Sources/ChatHost/Resources/Chat/index.html');
let playwright = null;
for (const m of ['playwright', '/opt/node22/lib/node_modules/playwright']) { try { playwright = require(m); break; } catch { /* not installed */ } }
const chrome = process.env.CHROME || '/usr/bin/google-chrome';
const canRun = !!playwright && existsSync(chrome);

function conversation() {
  // 40 turns; an unsupported record in every 4th turn, gaps between some, encrypted thinking in folds.
  const items = [], turns = [];
  let p = 0;
  const add = (x) => { p++; items.push(Object.assign({position: String(p * 256), revision: '1', created_at: '2026-01-01T10:00:00Z'}, x)); };
  const text = s => [{type: 'text', body: {text: s}}];
  for (let t = 0; t < 40; t++) {
    const tid = 'T' + t;
    turns.push({id: tid, position: String((p + 1) * 256), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 3000});
    add({id: 'p' + t, kind: 'user_message', turn_id: tid, blocks: text('Prompt number ' + t + '\n' + 'line\n'.repeat(3))});
    if (t % 3 === 0) add({id: 'r' + t, kind: 'reasoning', turn_id: tid, visibility: 'encrypted'});
    add({id: 'c' + t, kind: 'tool_call', turn_id: tid, name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'k' + t, locations: [],
      display: {type: 'shell', command: 'ls ' + t, exit_code: 0}});
    if (t % 4 === 1) add({id: 'u' + t, kind: 'unsupported', turn_id: tid, label: 'custom:status', size: 300, preview: '{"token": "hidden"}'});
    if (t % 5 === 2) add({id: 'gap' + t, kind: 'gap', reason: 'unreadable', bytes: 50, records: 2, retryable: false});
    add({id: 'a' + t, kind: 'assistant_message', turn_id: tid, phase: 'answer', blocks: text('Answer ' + t + '\n\n' + 'Some text. '.repeat(30))});
  }
  return {items, turns};
}

test('the page: hidden by default, drawn at once when the setting is on, gone again when off; reading position kept, nothing counted as new',
  {skip: canRun ? false : 'Playwright or Chrome not installed'}, async () => {
    const browser = await playwright.chromium.launch({executablePath: chrome, args: ['--allow-file-access-from-files']});
    try {
      const page = await browser.newPage({viewport: {width: 800, height: 700}});
      const errors = [];
      page.on('pageerror', e => errors.push(String(e)));
      await page.addInitScript(() => { window.webkit = {messageHandlers: {yahui: {postMessage: () => {}}}}; });
      await page.goto(pathToFileURL(pagePath).href);
      const c = conversation();
      await page.evaluate(c => {
        yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''});
        yahuiChat.reset({});
        yahuiChat.apply({header: {turns: c.turns, info: {}, live: null, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
      }, c);
      const frame = () => page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      const dbg = async () => { await frame(); return JSON.parse(await page.evaluate(() => yahuiChat.debug())); };
      const placeholders = async () => page.evaluate(() => ({unk: document.querySelectorAll('.unk').length, gap: document.querySelectorAll('.gap').length,
        empty: [...document.querySelectorAll('#rows > .row')].filter(r => !r.textContent.trim() && !r.querySelector('img, svg')).length}));

      // Default: off.
      let d = await dbg();
      assert.equal(d.unrenderable.shown, false);
      assert.equal(d.unrenderable.hidden, 10 + 8 + 14, 'unsupported 10, gaps 8, encrypted thinking 14');
      assert.ok(!d.types.unsupported && !d.types.gap);
      assert.equal(d.kinds.unsupported, 10, 'the page still holds them');
      const rowsOff = d.rows;
      // Read in the middle (not following).
      await page.evaluate(() => yahuiChat.reveal('p20'));
      d = await dbg();
      const top = key => page.evaluate(k => { const r = document.querySelector(`.row[data-key="${k}"]`); return r ? r.getBoundingClientRect().top : null; }, key);
      const first = d.firstVisible;
      const y0 = await top('p20');
      assert.ok(y0 != null && y0 > 0 && y0 < 40, `p20 at the top (${y0})`);

      // On: drawn at once, same page (t0), the row being read stays where it was.
      await page.evaluate(() => yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', showUnrenderable: true}));
      const on = await dbg();
      assert.equal(on.unrenderable.shown, true);
      assert.equal(on.unrenderable.hidden, 0);
      assert.equal(on.types.unsupported, 10);
      assert.equal(on.types.gap, 8);
      assert.equal(on.rows, rowsOff + 18);
      assert.equal(on.stats.t0, d.stats.t0, 'not reloaded');
      assert.equal(on.newCount, 0, 'nothing counted as new');
      assert.equal(on.following, false);
      assert.equal(on.firstVisible, first);
      const y1 = await top('p20');
      assert.ok(Math.abs(y1 - y0) < 2, `reading position moved ${y1 - y0}px`);
      const shown = await placeholders();
      assert.ok(shown.unk > 0, 'placeholders drawn near the reading position');

      // Reading an unsupported row, then off: the next row that stays takes its place.
      await page.evaluate(() => yahuiChat.reveal('u21'));
      await dbg();
      const yu = await top('u21');
      assert.ok(yu != null && yu > 0 && yu < 40, `u21 at the top (${yu})`);
      await page.evaluate(() => yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', showUnrenderable: false}));
      const off = await dbg();
      assert.equal(off.rows, rowsOff);
      assert.ok(!off.types.unsupported && !off.types.gap);
      assert.equal(off.newCount, 0);
      const ya = await top('a21');
      assert.ok(Math.abs(ya - yu) < 2, `the answer after the hidden record takes its place (${ya} vs ${yu})`);
      assert.equal(await top('u21'), null);
      const gone = await placeholders();
      assert.deepEqual(gone, {unk: 0, gap: 0, empty: 0}, 'no placeholder, no empty row left');

      // New hidden items arriving while reading count as nothing new; a visible one does.
      await page.evaluate(() => yahuiChat.apply({upserts: [JSON.stringify({id: 'u99', kind: 'unsupported', label: 'x', position: '999999', revision: '1'})]}));
      assert.equal((await dbg()).newCount, 0);
      await page.evaluate(() => yahuiChat.apply({upserts: [JSON.stringify({id: 'n99', kind: 'notice', text: 'hi', position: '1000000', revision: '1'})]}));
      assert.equal((await dbg()).newCount, 1);
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  });
