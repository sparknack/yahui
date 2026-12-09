// node --test apple/Packages/YahuiApp/Tests/chat/worksurface.test.mjs
// Work loaded on demand (03.03 §8.1, protocol/agent-timeline-views.md): the host watches the surface
// view, so each run of work arrives as one `work` item. Closed, its fold is drawn from the run's counts
// and nothing is asked. Opening it posts `loadItems {runs, head: true}` and says Loading… until the
// host answers `itemsResult`; the members come as heads. A row opened while it is a head says
// Loading…, posts `loadItems {ids}`, and draws its details once the whole item comes. While the fold is
// open and its run's revision moves, it posts the run again `since` the newest member revision held.
// Once an opened fold's members came, the whole items of those still heads are read ahead of a click: one
// `ids` read, after the heads and after any row clicked meanwhile; a closed fold reads none.
// A read that fails says so, and opening again asks again. Folds drawn, scrolled through and redrawn ask
// for nothing until one is opened (users mostly never open them). CONSTRUCTED protocol data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
const at = (id, kind, p, extra) => Object.assign({id, kind, position: String(p), revision: '1', turn_id: 'T1', created_at: '2026-12-07T10:00:00Z'}, extra);
const work = (rev, extra) => at('w:i2', 'work', 200, Object.assign({revision: rev, last_position: '400', tool_calls: 2, reasoning: 1, files_changed: 1, added_lines: 3, removed_lines: 1}, extra));
const shellHead = (id, p, rev, command) => at(id, 'tool_call', p, {revision: rev, head: true, name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'c' + id,
  summary: command, display: {type: 'shell', command}, duration_ms: 1200});
const whole = (h, output) => Object.assign({}, h, {head: undefined, input: {command: h.display.command}, output: {text: output}, display: Object.assign({}, h.display, {exit_code: 0})});
const heads = () => [shellHead('i2', 200, '2', 'go build ./...'), at('i3', 'reasoning', 300, {revision: '3', head: true, visibility: 'full', subject: 'Which test fails'}),
  shellHead('i4', 400, '4', 'go test ./cache/...')];

function conversation() {
  return {
    items: [at('p1', 'user_message', 100, {blocks: text('Fix the cache test')}), work('4'),
      at('a5', 'assistant_message', 500, {phase: 'answer', final: true, blocks: text('Fixed.')})],
    turns: [{id: 'T1', position: '100', revision: '5', state: 'ended', outcome: 'completed', duration_ms: 62000}],
  };
}
const loads = t => t.posted.filter(m => m.type === 'loadItems').map(({req, ...m}) => m);
const lastReq = t => t.posted.filter(m => m.type === 'loadItems').at(-1).req;
/** A long ended conversation in the surface view: n turns of prompt, one run (a live call's head carried
 *  beside the last one), answer. */
function manyFolds(n) {
  const items = [], turns = [];
  for (let k = 0; k < n; k++) {
    const b = (k + 1) * 1000, tid = 'T' + k;
    turns.push({id: tid, position: String(b), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 4000});
    items.push(at('p' + k, 'user_message', b, {turn_id: tid, blocks: text('Prompt ' + k)}),
      at('w:c' + k, 'work', b + 10, {turn_id: tid, last_position: String(b + 30), tool_calls: 2, reasoning: 1}),
      at('a' + k, 'assistant_message', b + 40, {turn_id: tid, phase: 'answer', final: true, blocks: text('Answer ' + k + '\n\n' + 'Some text. '.repeat(30))}));
  }
  return {items, turns};
}

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: folds drawn, scrolled through and redrawn ask for nothing until one is opened`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, manyFolds(40));
      await t.frame();
      assert.ok(await t.page.locator('#rows .wk').count() > 1, 'folds are drawn');
      // Through the whole list and back, and a patch that redraws the end.
      for (const y of [0, 2000, 6000, 1e6, 0]) { await t.page.evaluate(y => { document.getElementById('scroller').scrollTop = y; }, y); await t.frame(); }
      await t.page.evaluate(i => yahuiChat.apply({upserts: [JSON.stringify(i)]}), at('w:c39', 'work', 40010, {turn_id: 'T39', revision: '2', last_position: '40030', tool_calls: 3}));
      await t.frame();
      assert.deepEqual(loads(t), [], 'nothing read while every fold is closed (no members, no whole items ahead)');
      await t.page.locator('#rows .wk-h').first().click();
      await t.frame();
      assert.equal(loads(t).length, 1, 'opening one fold reads that fold only');
      assert.equal(loads(t)[0].runs.length, 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a closed fold is drawn from its run and asks nothing; opened, it reads the run's members as heads`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conversation());
      await t.frame();
      const fold = t.page.locator('#rows .wk');
      assert.match(await fold.locator('.wk-h').innerText(), /Worked for 1m 02s · 2 tools · edited 1 file/);
      assert.match(await fold.locator('.wk-h .meta').innerText(), /\+3\s*−1/);
      assert.deepEqual(loads(t), [], 'closed: nothing read');
      await t.page.click('#rows .wk-h');
      await t.frame();
      assert.deepEqual(loads(t), [{type: 'loadItems', runs: ['w:i2'], head: true}]);
      assert.match(await fold.innerText(), /Loading…/);
      // The host merges the heads, pushes them, then answers.
      const req = lastReq(t);
      await t.page.evaluate(items => yahuiChat.apply({upserts: items.map(i => JSON.stringify(i))}), heads());
      await t.page.evaluate(req => yahuiChat.itemsResult({req}), req);
      await t.frame();
      const shown = await fold.innerText();
      assert.match(shown, /go build/);
      assert.match(shown, /go test \.\/cache/);
      assert.doesNotMatch(shown, /Loading…/);
      assert.match(await fold.locator('.wk-h').innerText(), /2 tools/, 'the members a run counts are not counted again');
      // After the heads, one read of the members' whole items, ahead of a click, nothing shown loading for it.
      assert.deepEqual(loads(t).slice(1), [{type: 'loadItems', ids: ['i2', 'i3', 'i4']}]);
      assert.doesNotMatch(await fold.innerText(), /Loading…/);
      // Closed and opened again: nothing read again.
      await t.page.click('#rows .wk-h'); await t.frame();
      await t.page.click('#rows .wk-h'); await t.frame();
      assert.equal(loads(t).length, 2);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a row opened while it is a head says Loading… and reads its whole item, then draws its details`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      const c = conversation();
      c.items.push(...heads());
      await load(t.page, c);
      await t.frame();
      await t.page.click('#rows .wk-h');
      await t.frame();
      const runsReq = lastReq(t);
      t.posted.length = 0;
      // Clicked while the fold's members are still on their way: asked at once, not behind them.
      await t.page.click('#rows .wk-r[data-target="i4"]');
      await t.frame();
      assert.deepEqual(loads(t), [{type: 'loadItems', ids: ['i4']}]);
      await t.page.evaluate(req => yahuiChat.itemsResult({req}), runsReq);
      await t.frame();
      assert.equal(loads(t).length, 1, 'reading ahead waits while the clicked row is read');
      const row = t.page.locator('#rows .wk-b');
      assert.match(await row.innerText(), /Loading…/);
      assert.equal(await t.page.locator('#rows .yx-tterm').count(), 0, 'no details from a head');
      const req = lastReq(t);
      await t.page.evaluate(i => yahuiChat.apply({upserts: [JSON.stringify(i)]}), whole(heads()[2], 'ok  example.com/cache  0.41s'));
      await t.page.evaluate(req => yahuiChat.itemsResult({req}), req);
      await t.frame();
      assert.equal(await t.page.locator('#rows .yx-tterm').count(), 1);
      assert.match(await t.page.locator('#rows .yx-tterm').innerText(), /ok {2}example\.com\/cache/);
      assert.doesNotMatch(await row.innerText(), /Loading…/);
      // Then the rest ahead of a click, once: the members still heads.
      assert.deepEqual(loads(t).slice(1), [{type: 'loadItems', ids: ['i2', 'i3']}]);
      // A thinking head opens while that read is on its way: nothing asked twice; its body when it comes.
      t.posted.length = 0;
      await t.page.click('#rows [data-act="think"][data-target="i3"]');
      await t.frame();
      assert.deepEqual(loads(t), []);
      assert.match(await t.page.locator('#rows .wk-b').innerText(), /Loading…/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: while a fold is open and its run moves, it reads the run again since the newest member it holds`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      const c = conversation();
      c.items.push(...heads());
      await load(t.page, c);
      await t.frame();
      await t.page.click('#rows .wk-h');
      await t.frame();
      await t.page.evaluate(req => yahuiChat.itemsResult({req}), lastReq(t));
      await t.frame();
      assert.deepEqual(loads(t).at(-1), {type: 'loadItems', ids: ['i2', 'i3', 'i4']}, 'read ahead, left on its way');
      t.posted.length = 0;
      // A patch: the run moved (asked at once, the read ahead still on its way) to revision 6 (a member changed).
      await t.page.evaluate(i => yahuiChat.apply({upserts: [JSON.stringify(i)]}), work('6', {last_position: '600', tool_calls: 3}));
      await t.frame();
      assert.deepEqual(loads(t), [{type: 'loadItems', runs: ['w:i2'], head: true, since: '4'}]);
      // The same revision again asks nothing more.
      await t.page.evaluate(i => yahuiChat.apply({upserts: [JSON.stringify(i)]}), work('6', {last_position: '600', tool_calls: 3}));
      await t.frame();
      assert.equal(loads(t).length, 1);
      // Closed, a move asks nothing.
      await t.page.click('#rows .wk-h');
      await t.frame();
      await t.page.evaluate(i => yahuiChat.apply({upserts: [JSON.stringify(i)]}), work('7', {last_position: '700', tool_calls: 4}));
      await t.frame();
      assert.equal(loads(t).length, 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a read that fails says so, and opening the fold again asks again`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conversation());
      await t.frame();
      await t.page.click('#rows .wk-h');
      await t.frame();
      await t.page.evaluate(req => yahuiChat.itemsResult({req, error: 'resync_required'}), lastReq(t));
      await t.frame();
      assert.match(await t.page.locator('#rows .wk').innerText(), /Couldn't load the steps/);
      await t.page.click('#rows .wk-h'); await t.frame();
      await t.page.click('#rows .wk-h'); await t.frame();
      assert.deepEqual(loads(t), [{type: 'loadItems', runs: ['w:i2'], head: true}, {type: 'loadItems', runs: ['w:i2'], head: true}]);
      assert.match(await t.page.locator('#rows .wk').innerText(), /Loading…/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
