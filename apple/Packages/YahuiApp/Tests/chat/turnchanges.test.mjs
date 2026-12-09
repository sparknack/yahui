// node --test apple/Packages/YahuiApp/Tests/chat/turnchanges.test.mjs
// What a turn changed (design P1-07): under the final answer of a turn that
// changed files, one summary row "Edited N files +A −R" (the totals from
// `turn.summary`, written by the core) that expands to the files the turn's
// edits touched (status, path, +/− each, from the edit tools' diff
// displays); a file expands to its diff inline (the page's diff renderer),
// and with the file viewer "Open in Diff" asks the host for the Changes
// view at that file (the existing `showChanges`). Nothing is invented: no
// per-file row without an edit that names the file. CONSTRUCTED items,
// Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

let pos = 0;
const it = (kind, extra) => Object.assign({id: kind[0] + (++pos), kind, position: String(pos * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T12:00:00Z'}, extra);
const text = s => [{type: 'text', body: {text: s}}];
const edit = files => it('tool_call', {name: 'Edit', tool_kind: 'edit', state: 'succeeded', call_id: 'c' + pos, locations: [], display: {type: 'diff', files}});
const DIFF1 = '@@ -1,3 +1,4 @@\n line one\n-old two\n+new two\n+added three\n line four';
const DIFF2 = '@@ -10,2 +10,3 @@\n ctx\n+more\n ctx2';
const DIFF3 = '@@ -1,1 +1,2 @@\n+fresh\n+file';

function conversation(summary) {
  pos = 0;
  const items = [
    it('user_message', {blocks: text('Why does the reader stall?')}),
    edit([{path: '/w/src/pages.go', op: 'modify', added: 2, removed: 1, diff: {text: DIFF1}}]),
    edit([{path: '/w/src/pages.go', op: 'modify', added: 1, removed: 0, diff: {text: DIFF2}}, {path: '/w/src/cache.go', op: 'add', added: 2, removed: 0, diff: {text: DIFF3}}]),
    it('assistant_message', {phase: 'answer', blocks: text('Pages are now cached by epoch.')}),
  ];
  return {items, turns: [{id: 'T1', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 250000, ...(summary ? {summary} : {})}]};
}

test('projection: one changes row right under the answer, files summed over the turn\'s edits', () => {
  const c = conversation({tool_calls: 2, files_changed: 2, added_lines: 5, removed_lines: 1});
  const {rows} = P.project({items: c.items, turns: {T1: c.turns[0]}, info: {cwd: '/w'}});
  assert.deepEqual(rows.map(r => r.type), ['top', 'user', 'fold', 'answer', 'changes']);
  const ch = rows[4];
  assert.equal(ch.files_changed, 2);
  assert.equal(ch.add, 5);
  assert.equal(ch.del, 1);
  assert.deepEqual(ch.files.map(f => [f.path, f.status, f.added, f.removed, f.parts.length]), [['/w/src/pages.go', 'M', 3, 1, 2], ['/w/src/cache.go', 'A', 2, 0, 1]]);
  // A turn without edits: none.
  pos = 0;
  const plain = P.project({items: [it('user_message', {blocks: text('hi')}), it('tool_call', {name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'x', locations: []}), it('assistant_message', {phase: 'answer', blocks: text('ok')})],
    turns: {T1: {id: 'T1', position: '0', revision: '1', state: 'ended', outcome: 'completed'}}});
  assert.ok(!plain.rows.some(r => r.type === 'changes'));
});

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the changes summary under the answer → the file list → one file's diff inline; Open in Diff asks the host`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 760});
    try {
      await load(t.page, Object.assign({info: {cwd: '/w'}}, conversation({tool_calls: 2, files_changed: 2, added_lines: 5, removed_lines: 1})));
      await t.page.evaluate(() => yahuiChat.setMeta({fileViewer: true}));
      await t.frame();
      const state = () => t.page.evaluate(() => {
        const c = document.querySelector('#rows .chg');
        if (!c) return null;
        const prev = c.closest('.row').previousElementSibling;
        const words = el => [...el.children].map(x => x.textContent.replace(/\s+/g, ' ').trim()).filter(Boolean).join(' ');
        return {head: words(c.querySelector('.hd')), afterAnswer: !!(prev && prev.querySelector('.ans')),
          expanded: c.querySelector('.hd').getAttribute('aria-expanded'),
          files: [...c.querySelectorAll('.f')].map(words),
          diffRows: c.querySelectorAll('.yx-diff tr.add, .yx-diff tr.del').length, open: c.querySelector('[data-act="chg-open"]') ? c.querySelector('[data-act="chg-open"]').textContent : null};
      });
      const a = await state();
      assert.ok(a, 'a changes row is drawn');
      assert.ok(a.afterAnswer, 'right under the answer');
      assert.equal(a.head, 'Edited 2 files +5 −1');
      assert.equal(a.expanded, 'false');
      assert.deepEqual(a.files, [], 'folded: no list');
      await t.page.click('#rows .chg .hd');
      await t.frame();
      const b = await state();
      assert.equal(b.expanded, 'true');
      assert.deepEqual(b.files, ['M src/pages.go +3 −1', 'A src/cache.go +2 −0']);
      assert.equal(b.diffRows, 0, 'no diff until a file is opened');
      await t.page.click('#rows .chg .f >> nth=0');
      await t.frame();
      const c = await state();
      assert.equal(c.diffRows, 4, 'both edits of pages.go, inline (3 + 1 changed lines)');
      assert.equal(c.open, 'Open in Diff');
      await t.page.click('#rows .chg [data-act="chg-open"]');
      const sent = t.posted.filter(m => m.type === 'showChanges');
      assert.deepEqual(sent.map(m => [m.link, m.path]), [['/w/src/pages.go', '/w/src/pages.go']]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: without the file viewer there is no Open in Diff; a turn with a summary but no edits listed shows the counts only`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 760});
    try {
      pos = 0;
      const items = [it('user_message', {blocks: text('go')}), it('tool_call', {name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'x', locations: []}), it('assistant_message', {phase: 'answer', blocks: text('done')})];
      await load(t.page, {items, turns: [{id: 'T1', position: '0', revision: '1', state: 'ended', outcome: 'completed', summary: {files_changed: 3, added_lines: 7, removed_lines: 2}}]});
      await t.frame();
      const head = await t.page.evaluate(() => { const h = document.querySelector('#rows .chg .hd'); return h && {text: [...h.children].map(x => x.textContent.trim()).filter(Boolean).join(' '), button: h.getAttribute('role')}; });
      assert.deepEqual(head, {text: 'Edited 3 files +7 −2', button: null}, 'counts only, nothing to expand');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // The card opened and closed in place: its frame and head stay the same elements (never drawn
  // again, so never empty for a moment), the list goes in and out under the head; a file opened too.
  test(`${engine}: the changes card opens and closes in place: the same frame and head, the list in and out`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 760});
    try {
      await load(t.page, Object.assign({info: {cwd: '/w'}}, conversation({tool_calls: 2, files_changed: 2, added_lines: 5, removed_lines: 1})));
      await t.frame();
      await t.page.evaluate(() => { const c = document.querySelector('#rows .chg'); window.__card = c; window.__head = c.querySelector('.hd'); });
      const same = () => t.page.evaluate(() => {
        const c = document.querySelector('#rows .chg');
        return {card: c === window.__card, head: !!c && c.querySelector('.hd') === window.__head, files: c ? c.querySelectorAll('.f').length : -1,
          expanded: c && c.querySelector('.hd').getAttribute('aria-expanded'), dis: c && c.querySelector('.hd .dis').className};
      });
      await t.page.click('#rows .chg .hd');
      await t.frame();
      assert.deepEqual(await same(), {card: true, head: true, files: 2, expanded: 'true', dis: 'dis open'}, 'opened in place');
      await t.page.click('#rows .chg .f >> nth=0');
      await t.frame();
      const f = await same();
      assert.ok(f.card && f.head, 'a file opened: the card stays');
      assert.equal(await t.page.locator('#rows .chg .yx-diff').count() > 0, true, 'its diff inline');
      await t.page.click('#rows .chg .hd');
      await t.frame();
      assert.deepEqual(await same(), {card: true, head: true, files: 0, expanded: 'false', dis: 'dis'}, 'closed in place');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
