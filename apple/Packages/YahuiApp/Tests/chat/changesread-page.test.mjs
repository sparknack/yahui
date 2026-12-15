// node --test apple/Packages/YahuiApp/Tests/chat/changesread-page.test.mjs
// "Edited N files" in the surface view (03.03 §8.1 "Opening"): the turn's edits are members of its runs, which
// the view does not carry. The card's title and counts come from `turn.summary`, drawn without reading anything;
// it can be opened. Opened, it posts `loadItems {runs, head: true}` for the runs that hold edits and says Loading…
// inside the card until the host answers; the heads carry each file's path and counts, so the list draws. A file
// opened posts `loadItems {ids}` for its edits and draws their diffs once the whole items come. While a read is
// on its way the card keeps its frame, title and place on the screen. A read that fails says so in the card with
// Retry; so does a file's read that ended and left its edit a head (Loading… only while a read is on its way). A
// card never opened reads nothing. The Worked fold opened after the card read its runs reads none of them again
// and reads their heads' whole items ahead of a click, as when it reads its runs itself. In the sub-agent panel
// the card does the same with the panel's reads (`child: true`, the answers through `yahuiChat.child.apply`); the
// pane's list reads nothing for it. CONSTRUCTED protocol data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
const at = (id, kind, p, extra) => Object.assign({id, kind, position: String(p), revision: '1', turn_id: 'T1', created_at: '2026-12-07T10:00:00Z'}, extra);
const DIFF1 = '@@ -1,3 +1,4 @@\n line one\n-old two\n+new two\n+added three\n line four';
const DIFF2 = '@@ -10,2 +10,3 @@\n ctx\n+more\n ctx2';
const DIFF3 = '@@ -1,1 +1,2 @@\n+fresh\n+file';
const SUMMARY = {tool_calls: 4, files_changed: 3, added_lines: 5, removed_lines: 1};
const ended = (id, p, extra) => Object.assign({id, position: String(p), revision: '9', state: 'ended', outcome: 'completed', duration_ms: 62000}, extra);
/** The turn that edited: two runs with edits, one without, then the answer (surface view: no members). */
const editTurn = (p0, tid) => {
  const a = (id, kind, p, extra) => at(id, kind, p0 + p, Object.assign({turn_id: tid}, extra));
  return [a('p1', 'user_message', 0, {blocks: text('Cache the pages')}),
    a('w:i2', 'work', 100, {revision: '3', last_position: String(p0 + 200), tool_calls: 2, files_changed: 2, added_lines: 3, removed_lines: 1}),
    a('a4', 'assistant_message', 300, {phase: 'commentary', blocks: text('Now the cache.')}),
    a('w:i5', 'work', 400, {revision: '6', last_position: String(p0 + 500), tool_calls: 1, reasoning: 1}),
    a('w:i7', 'work', 600, {revision: '7', last_position: String(p0 + 600), tool_calls: 1, files_changed: 1, added_lines: 2, removed_lines: 0}),
    a('a8', 'assistant_message', 700, {phase: 'answer', final: true, blocks: text('Pages are cached.')})];
};
const editHead = (id, p, rev, files) => at(id, 'tool_call', p, {revision: rev, head: true, name: 'Edit', tool_kind: 'edit', state: 'succeeded', call_id: 'c' + id,
  display: {type: 'diff', files}});
/** The members with edits as heads (each file's path, op and counts; no diff text), and whole. */
const heads = (p0 = 0) => [
  editHead('i2', p0 + 100, '2', [{path: '/w/src/pages.go', op: 'modify', added: 2, removed: 1}]),
  editHead('i3', p0 + 200, '3', [{path: '/w/src/pages.go', op: 'modify', added: 1, removed: 0}]),
  editHead('i7', p0 + 600, '7', [{path: '/w/src/cache.go', op: 'add', added: 2, removed: 0}]),
];
const DIFFS = {i2: DIFF1, i3: DIFF2, i7: DIFF3};
const whole = h => Object.assign({}, h, {head: undefined, input: {file_path: h.display.files[0].path},
  display: {type: 'diff', files: h.display.files.map(f => Object.assign({}, f, {diff: {text: DIFFS[h.id]}}))}});
const conversation = () => ({info: {cwd: '/w'}, items: editTurn(0, 'T1'), turns: [ended('T1', 0, {summary: SUMMARY})]});

const loads = t => t.posted.filter(m => m.type === 'loadItems').map(({req, ...m}) => m);
const lastReq = t => t.posted.filter(m => m.type === 'loadItems').at(-1).req;
const push = (t, items) => t.page.evaluate(items => yahuiChat.apply({upserts: items.map(i => JSON.stringify(i))}), items);
const answer = (t, req, error) => t.page.evaluate(([req, error]) => yahuiChat.itemsResult(error ? {req, error} : {req}), [req, error || null]);
/** The card as drawn (in the list, or `root`: the sub-agent panel): its head's words, whether it is a button and
 *  open, the files, the wait lines, diff rows. */
const card = (t, root = '#rows') => t.page.evaluate(root => {
  const c = document.querySelector(root + ' .chg');
  if (!c) return null;
  const words = el => [...el.children].map(x => x.textContent.replace(/\s+/g, ' ').trim()).filter(Boolean).join(' ');
  const hd = c.querySelector('.hd');
  return {head: words(hd), button: hd.getAttribute('role'), expanded: hd.getAttribute('aria-expanded'),
    files: [...c.querySelectorAll('.f')].map(words), wait: [...c.querySelectorAll('.cw')].map(x => x.textContent.replace(/\s+/g, ' ').trim()),
    diffRows: c.querySelectorAll('.yx-diff tr.add, .yx-diff tr.del').length};
}, root);

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the card opens, reads the runs with edits as heads, and lists the files with their counts`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 760});
    try {
      await load(t.page, conversation());
      await t.frame();
      assert.deepEqual(await card(t), {head: 'Edited 3 files +5 −1', button: 'button', expanded: 'false', files: [], wait: [], diffRows: 0},
        'the summary\'s counts, openable');
      assert.deepEqual(loads(t), [], 'nothing read before it opens');
      await t.page.click('#rows .chg .hd');
      await t.frame();
      assert.deepEqual(loads(t), [{type: 'loadItems', runs: ['w:i2', 'w:i7'], head: true}], 'the runs that hold edits, as heads');
      assert.deepEqual(await card(t), {head: 'Edited 3 files +5 −1', button: 'button', expanded: 'true', files: [], wait: ['Loading…'], diffRows: 0});
      // The host merges the heads, pushes them, then answers.
      const req = lastReq(t);
      await push(t, heads());
      await answer(t, req);
      await t.frame();
      assert.deepEqual(await card(t), {head: 'Edited 3 files +5 −1', button: 'button', expanded: 'true', files: ['M src/pages.go +3 −1', 'A src/cache.go +2 −0'], wait: [], diffRows: 0});
      assert.equal(loads(t).length, 1, 'no whole item read ahead for the card');
      assert.match(await t.page.locator('#rows .wk-h').innerText(), /4 tools/, 'the fold\'s counts unchanged by the heads');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a file opened reads its edits whole and draws their diffs inline`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 760});
    try {
      await load(t.page, conversation());
      await t.frame();
      await t.page.click('#rows .chg .hd');
      await t.frame();
      const runsReq = lastReq(t);
      await push(t, heads());
      await answer(t, runsReq);
      await t.frame();
      t.posted.length = 0;
      await t.page.click('#rows .chg .f >> nth=0');
      await t.frame();
      assert.deepEqual(loads(t), [{type: 'loadItems', ids: ['i2', 'i3']}], 'pages.go\'s two edits');
      let c = await card(t);
      assert.deepEqual([c.wait, c.diffRows], [['Loading…'], 0], 'no diff from a head');
      const req = lastReq(t);
      await push(t, heads().slice(0, 2).map(whole));
      await answer(t, req);
      await t.frame();
      c = await card(t);
      assert.deepEqual([c.wait, c.diffRows], [[], 4], 'both edits of pages.go, inline (3 + 1 changed lines)');
      assert.deepEqual(c.files, ['M src/pages.go +3 −1', 'A src/cache.go +2 −0']);
      // Closed and opened again: nothing read again.
      await t.page.click('#rows .chg .f >> nth=0'); await t.frame();
      await t.page.click('#rows .chg .f >> nth=0'); await t.frame();
      assert.equal(loads(t).length, 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // Between other turns, scrolled to the middle (not following the end): opened, read and filled, the card's
  // frame and head stay the same elements at the same place on the screen; only the list under the head changes.
  test(`${engine}: while its read is on its way the card keeps its frame, title and place; the list comes in place`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 760, height: 600});
    try {
      const long = (id, tid, p) => [at('q' + id, 'user_message', p, {turn_id: tid, blocks: text('Question ' + id)}),
        at('r' + id, 'assistant_message', p + 10, {turn_id: tid, phase: 'answer', final: true, blocks: text('Answer ' + id + '\n\n' + 'Some text to read. '.repeat(60))})];
      const items = [...long(0, 'T0', 100), ...long(1, 'T0b', 200), ...editTurn(1000, 'T1'), ...long(2, 'T2', 3000), ...long(3, 'T3', 3100)];
      await load(t.page, {info: {cwd: '/w'}, items, turns: [ended('T0', 100), ended('T0b', 200), ended('T1', 1000, {summary: SUMMARY}), ended('T2', 3000), ended('T3', 3100)]});
      await t.frame(); await t.frame();
      // The card in the view's upper half (scrolled again until the list has settled there).
      for (let i = 0; i < 6; i++) {
        const off = await t.page.evaluate(() => { const sc = document.getElementById('scroller'), c = document.querySelector('#rows .chg');
          return c ? c.getBoundingClientRect().top - sc.getBoundingClientRect().top : null; });
        if (off != null && Math.abs(off - 150) < 2) break;
        await t.page.evaluate(() => { const sc = document.getElementById('scroller'), c = document.querySelector('#rows .chg');
          sc.scrollTop += c ? c.getBoundingClientRect().top - sc.getBoundingClientRect().top - 150 : -400; });
        await t.frame(); await t.frame();
      }
      await t.page.evaluate(() => { const c = document.querySelector('#rows .chg'); window.__card = c; window.__head = c.querySelector('.hd'); });
      const place = () => t.page.evaluate(() => {
        const c = document.querySelector('#rows .chg');
        return {card: c === window.__card, head: !!c && c.querySelector('.hd') === window.__head, top: c ? Math.round(c.querySelector('.hd').getBoundingClientRect().top) : null,
          title: c ? c.querySelector('.hd b').textContent : null};
      });
      const before = await place();
      assert.ok(before.top > 0 && before.top < 600, 'the card on the screen');
      await t.page.click('#rows .chg .hd');
      await t.frame();
      const flying = await place();
      assert.deepEqual(flying, before, 'in flight: the same frame and head, the same title, the same place');
      assert.deepEqual((await card(t)).wait, ['Loading…']);
      const req = lastReq(t);
      await push(t, heads(1000));
      await t.frame();
      assert.deepEqual(await place(), before, 'the heads pushed, the answer still on its way');
      await answer(t, req);
      await t.frame(); await t.frame();
      assert.deepEqual(await place(), before, 'filled in place');
      const c = await card(t);
      assert.deepEqual([c.files.length, c.wait], [2, []]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a read that fails says so in the card with Retry, which asks again`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 760});
    try {
      await load(t.page, conversation());
      await t.frame();
      await t.page.click('#rows .chg .hd');
      await t.frame();
      await answer(t, lastReq(t), 'resync_required');
      await t.frame();
      let c = await card(t);
      assert.deepEqual([c.expanded, c.files, c.wait], ['true', [], ["Couldn't load the files · Retry"]]);
      await t.page.click('#rows .chg .cw [data-act="chg-retry"]');
      await t.frame();
      assert.deepEqual(loads(t), [{type: 'loadItems', runs: ['w:i2', 'w:i7'], head: true}, {type: 'loadItems', runs: ['w:i2', 'w:i7'], head: true}]);
      assert.deepEqual((await card(t)).wait, ['Loading…']);
      let req = lastReq(t);
      await push(t, heads());
      await answer(t, req);
      await t.frame();
      // A file's edits that could not be read whole: said under the file, Retry asks again.
      await t.page.click('#rows .chg .f >> nth=1');
      await t.frame();
      assert.deepEqual(loads(t).at(-1), {type: 'loadItems', ids: ['i7']});
      await answer(t, lastReq(t), 'resync_required');
      await t.frame();
      c = await card(t);
      assert.deepEqual([c.files.length, c.wait, c.diffRows], [2, ["Couldn't load the diff · Retry"], 0]);
      await t.page.click('#rows .chg .cw [data-act="chg-retry"]');
      await t.frame();
      assert.deepEqual(loads(t).at(-1), {type: 'loadItems', ids: ['i7']});
      req = lastReq(t);
      await push(t, [whole(heads()[2])]);
      await answer(t, req);
      await t.frame();
      c = await card(t);
      assert.deepEqual([c.wait, c.diffRows], [[], 2]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: cards drawn, scrolled through and redrawn read nothing; the one opened reads its own runs only`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      const items = [], turns = [];
      for (let k = 0; k < 40; k++) {
        const b = (k + 1) * 1000, tid = 'T' + k;
        turns.push(ended(tid, b, {revision: '1', duration_ms: 4000, summary: {tool_calls: 1, files_changed: 1, added_lines: 1, removed_lines: 0}}));
        items.push(at('p' + k, 'user_message', b, {turn_id: tid, blocks: text('Prompt ' + k)}),
          at('w:c' + k, 'work', b + 10, {turn_id: tid, last_position: String(b + 10), tool_calls: 1, files_changed: 1, added_lines: 1, removed_lines: 0}),
          at('a' + k, 'assistant_message', b + 40, {turn_id: tid, phase: 'answer', final: true, blocks: text('Answer ' + k + '\n\n' + 'Some text. '.repeat(30))}));
      }
      await load(t.page, {info: {cwd: '/w'}, items, turns});
      await t.frame();
      assert.ok(await t.page.locator('#rows .chg').count() > 1, 'cards are drawn');
      for (const y of [0, 2000, 6000, 1e6, 0]) { await t.page.evaluate(y => { document.getElementById('scroller').scrollTop = y; }, y); await t.frame(); }
      await push(t, [at('w:c39', 'work', 40010, {turn_id: 'T39', revision: '2', last_position: '40010', tool_calls: 1, files_changed: 1, added_lines: 1, removed_lines: 0})]);
      await t.frame();
      assert.deepEqual(loads(t), [], 'nothing read while every card is closed');
      const key = await t.page.locator('#rows .chg').first().evaluate(c => c.closest('.row').dataset.key);
      await t.page.locator('#rows .chg .hd').first().click();
      await t.frame();
      assert.deepEqual(loads(t), [{type: 'loadItems', runs: ['w:c' + key.slice('changes:T'.length)], head: true}], 'that card\'s run only');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // A file's read answered without an error that left its edit a head (it never came whole): nothing is on its way.
  test(`${engine}: a file's read that ends without its diff (the edit still a head) offers Retry, not Loading… for ever; Retry asks again`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 760});
    try {
      await load(t.page, conversation());
      await t.frame();
      await t.page.click('#rows .chg .hd');
      await t.frame();
      const runsReq = lastReq(t);
      await push(t, heads());
      await answer(t, runsReq);
      await t.frame();
      await t.page.click('#rows .chg .f >> nth=1');
      await t.frame();
      assert.deepEqual(loads(t).at(-1), {type: 'loadItems', ids: ['i7']});
      assert.deepEqual((await card(t)).wait, ['Loading…'], 'on its way');
      // The host answers without an error but the edit is still a head (it never came whole).
      await answer(t, lastReq(t));
      await t.frame();
      let c = await card(t);
      assert.deepEqual([c.wait, c.diffRows], [["Couldn't load the diff · Retry"], 0], 'not on its way: not Loading…');
      await t.page.click('#rows .chg .cw [data-act="chg-retry"]');
      await t.frame();
      assert.deepEqual(loads(t).at(-1), {type: 'loadItems', ids: ['i7']}, 'asked again');
      assert.equal(loads(t).length, 3);
      assert.deepEqual((await card(t)).wait, ['Loading…']);
      const req = lastReq(t);
      await push(t, [whole(heads()[2])]);
      await answer(t, req);
      await t.frame();
      c = await card(t);
      assert.deepEqual([c.wait, c.diffRows], [[], 2]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // Every run of the turn holds edits, so the card reads them all; the Worked fold opened afterwards has nothing of
  // its own to read, and still reads the members' whole items ahead of a click (03.03 §8.1 "Opening").
  test(`${engine}: the Worked fold opened after the card read its runs reads none again, and reads their heads' whole items ahead`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 760});
    try {
      await load(t.page, {info: {cwd: '/w'}, items: editTurn(0, 'T1').filter(i => i.id !== 'w:i5'), turns: [ended('T1', 0, {summary: SUMMARY})]});
      await t.frame();
      await t.page.click('#rows .chg .hd');
      await t.frame();
      assert.deepEqual(loads(t), [{type: 'loadItems', runs: ['w:i2', 'w:i7'], head: true}]);
      const req = lastReq(t);
      await push(t, heads());
      await answer(t, req);
      await t.frame(); await t.frame();
      assert.equal(loads(t).length, 1, 'the fold closed: nothing read ahead');
      await t.page.click('#rows .wk-h');
      await t.frame(); await t.frame();
      assert.deepEqual(loads(t).slice(1), [{type: 'loadItems', ids: ['i2', 'i3', 'i7']}], 'no run read again; the heads read ahead of a click');
      assert.doesNotMatch(await t.page.locator('#rows .wk').innerText(), /Loading…/, 'nothing shown loading for it');
      // Closed and opened again: nothing read again.
      await t.page.click('#rows .wk-h'); await t.frame();
      await t.page.click('#rows .wk-h'); await t.frame(); await t.frame();
      assert.equal(loads(t).length, 2);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // A sub-agent that edited files: the card in its panel (Mac side view) reads through the panel's own reads.
  test(`${engine}: in the sub-agent panel the card reads the sub-agent's runs and edits, and Retry asks again; the pane's list reads nothing`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 1000});
    try {
      const prompt = at('u0', 'user_message', 0, {turn_id: 'P1', blocks: text('Clean up the cache')});
      const task = {id: 's1', kind: 'subagent', state: 'running', title: 'cache', launched_by: 'L1', child_conversation: 'child-1'};
      await load(t.page, {info: {cwd: '/w'}, items: [prompt], turns: [ended('P1', 0)],
        live: {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks: [task]}});
      await t.frame();
      await t.page.click('#dock-activity .tb.work');
      await t.frame();
      await t.page.click('#dock-activity .sarow[data-act="open-child"]');
      await t.frame();
      assert.deepEqual(t.posted.filter(m => m.type === 'openChild').map(m => m.conversationId), ['child-1']);
      const child = conversation();
      await t.page.evaluate(c => yahuiChat.child.apply({header: {turns: c.turns, info: c.info, live: null, capabilities: {}, has_more: false},
        upserts: c.items.map(i => JSON.stringify(i))}), child);
      await t.frame();
      const pushChild = items => t.page.evaluate(items => yahuiChat.child.apply({upserts: items.map(i => JSON.stringify(i))}), items);
      assert.deepEqual(await card(t, '#child'), {head: 'Edited 3 files +5 −1', button: 'button', expanded: 'false', files: [], wait: [], diffRows: 0},
        'the sub-agent turn\'s counts, openable');
      assert.deepEqual(loads(t), [], 'nothing read before it opens');

      // Opened: the runs that hold edits, as heads, read for the panel.
      await t.page.click('#child .chg .hd');
      await t.frame();
      assert.deepEqual(loads(t), [{type: 'loadItems', runs: ['w:i2', 'w:i7'], head: true, child: true}]);
      assert.deepEqual((await card(t, '#child')).wait, ['Loading…']);
      let req = lastReq(t);
      await pushChild(heads());
      await answer(t, req);
      await t.frame();
      let c = await card(t, '#child');
      assert.deepEqual([c.expanded, c.files, c.wait], ['true', ['M src/pages.go +3 −1', 'A src/cache.go +2 −0'], []]);

      // A file opened: its edits whole, their diffs inline.
      await t.page.click('#child .chg .f >> nth=0');
      await t.frame();
      assert.deepEqual(loads(t).at(-1), {type: 'loadItems', ids: ['i2', 'i3'], child: true}, 'pages.go\'s two edits');
      req = lastReq(t);
      await pushChild(heads().slice(0, 2).map(whole));
      await answer(t, req);
      await t.frame();
      c = await card(t, '#child');
      assert.deepEqual([c.wait, c.diffRows], [[], 4], 'both edits of pages.go, inline (3 + 1 changed lines)');

      // Another file's read fails: said under it, Retry asks again.
      await t.page.click('#child .chg .f >> nth=1');
      await t.frame();
      assert.deepEqual(loads(t).at(-1), {type: 'loadItems', ids: ['i7'], child: true});
      await answer(t, lastReq(t), 'resync_required');
      await t.frame();
      c = await card(t, '#child');
      assert.ok(c.wait.includes("Couldn't load the diff · Retry"), JSON.stringify(c.wait));
      await t.page.click('#child .chg .cw [data-act="chg-retry"]');
      await t.frame();
      assert.deepEqual(loads(t).at(-1), {type: 'loadItems', ids: ['i7'], child: true}, 'asked again');
      req = lastReq(t);
      await pushChild([whole(heads()[2])]);
      await answer(t, req);
      await t.frame();
      c = await card(t, '#child');
      assert.deepEqual([c.wait, c.diffRows], [[], 6], 'all three edits drawn');
      assert.equal(loads(t).length, 4, 'four reads in all, each for the panel');
      assert.equal(await t.page.locator('#rows .chg').count(), 0, 'no card in the pane\'s list');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
