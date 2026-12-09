// node --test apple/Packages/YahuiApp/Tests/chat/recap.test.mjs
// Recap (design P1-06 "Recap, completion and suggestions"): the agent's own
// "while you were away" summary (`recap` item) is a card of its own in the
// conversation, never an answer and never folded into a turn's work: small
// grey text, "Recap" in front, its source under it ("From Claude's away
// summary") and when it was written, clamped to three lines; Show more only
// when the three lines leave text out at the pane's width (measured after
// layout, again when the width changes); expanded, all of it and Show less.
// CONSTRUCTED items, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');
const R = require('../../Sources/ChatHost/Resources/Chat/render.js');

let pos = 0;
const it = (kind, extra) => Object.assign({id: kind[0] + (++pos), kind, position: String(pos * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T12:48:00Z'}, extra);
const text = s => [{type: 'text', body: {text: s}}];
const turn = (id, extra) => Object.assign({id, position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 62000}, extra);
const RECAP = 'Claude keyed the page cache by runtime epoch, added TestPageCache, and measured p95 page load: 212 ms to 41 ms. One approval is still open (make bench).\n\n' +
  'Turn 1 read the reader and wrote a plan. Turn 2 changed pages.go and cache.go. Turn 3 ran the bench twice; the second run is the one quoted above. ' + 'More detail. '.repeat(20);

function conversation() {
  pos = 0;
  const items = [
    it('user_message', {blocks: text('Anchor the model menu to its button.')}),
    it('tool_call', {name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'c1', locations: [], display: {type: 'shell', command: 'ls', exit_code: 0}}),
    it('assistant_message', {phase: 'answer', blocks: text('Done.')}),
    // Claude writes its away summary into the turn it follows.
    it('recap', {id: 'rc1', body: {text: RECAP}}),
    it('user_message', {turn_id: 'T2', blocks: text('Did the bench finish?')}),
    it('assistant_message', {turn_id: 'T2', phase: 'answer', blocks: text('Yes: p95 is 41 ms.')}),
  ];
  return {items, turns: [turn('T1'), turn('T2')]};
}

test('projection: the recap is a row of its own, in place, never in the work fold', () => {
  const c = conversation();
  const turns = Object.fromEntries(c.turns.map(t => [t.id, t]));
  const {rows} = P.project({items: c.items, turns});
  assert.deepEqual(rows.map(r => r.type), ['top', 'user', 'fold', 'answer', 'recap', 'user', 'answer']);
  assert.ok(!rows.find(r => r.type === 'fold').items.some(x => x.kind === 'recap'));
});

// About 150 characters: three lines in a wide pane hold it, a narrow one does not.
const SHORT = 'Claude keyed the page cache by runtime epoch and added TestPageCache; p95 page load went from 212 ms to 41 ms. Nothing is waiting for you.';

test('render: the written time beside the source at once; Show more hidden until the drawn card is measured', () => {
  for (const body of [SHORT, RECAP]) {
    const row = {key: 'rc1', type: 'recap', ver: '1', item: {id: 'rc1', kind: 'recap', revision: '1', created_at: '2026-01-01T12:48:00Z', body: {text: body}}};
    const html = R.renderRow(row, {ui: {isOpen: () => false}, agentName: 'Claude'});
    const src = /<span class="src">(.*)<\/span><\/div>$/.exec(html)[1];
    assert.match(src, /^From Claude's away summary · written [^<]+<span class="rc-more" hidden>/, src);
  }
});

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: a recap the three lines hold has no Show more; narrowed until they cut it, Show more; widened again, none`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 900});
    try {
      const c = conversation();
      c.items[3] = Object.assign({}, c.items[3], {body: {text: SHORT}});
      await load(t.page, Object.assign({provider: 'claude', agentName: 'Claude'}, c));
      await t.frame();
      const more = () => t.page.evaluate(() => {
        const c = document.querySelector('#rows .recap'), m = c.querySelector('.rc-more'), b = c.querySelector('.rc-t');
        return {shown: !!m && !m.hidden && m.getBoundingClientRect().width > 0, cut: b.scrollHeight > b.clientHeight + 1, src: c.querySelector('.src').innerText.replace(/\s+/g, ' ').trim()};
      });
      const wide = await more();
      assert.equal(wide.cut, false, 'the whole text in three lines');
      assert.equal(wide.shown, false, 'no Show more');
      assert.match(wide.src, /^From Claude's away summary · written \S+$/);
      await t.page.setViewportSize({width: 300, height: 700});
      await t.frame(); await t.frame();
      const narrow = await more();
      assert.equal(narrow.cut, true, 'three lines cut it at this width');
      assert.equal(narrow.shown, true, 'Show more');
      await t.page.click('#rows .recap .src a');
      await t.frame();
      const open = await more();
      assert.equal(open.shown, true, 'Show less while open');
      assert.match(open.src, /Show less$/);
      await t.page.setViewportSize({width: 900, height: 700});
      await t.frame(); await t.frame();
      assert.equal((await more()).shown, false, 'wide again: three lines would hold it, no Show less');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });


  test(`${engine}: the recap card: clamped to three lines with Show more; expanded with its time and Show less`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 700});
    try {
      await load(t.page, Object.assign({provider: 'claude', agentName: 'Claude'}, conversation()));
      await t.frame();
      const card = () => t.page.evaluate(() => {
        const c = document.querySelector('#rows .recap');
        if (!c) return null;
        const body = c.querySelector('.rc-t');
        const lh = parseFloat(getComputedStyle(body).lineHeight);
        return {lead: c.querySelector('b') && c.querySelector('b').textContent, src: c.querySelector('.src').innerText.replace(/\s+/g, ' ').trim(),
          lines: Math.round(body.getBoundingClientRect().height / lh), inFold: !!c.closest('.wk'), text: body.textContent,
          link: c.querySelector('.src a') && c.querySelector('.src a').textContent, notice: !!c.closest('.yx-notice')};
      });
      const a = await card();
      assert.ok(a, 'a recap card is drawn');
      assert.ok(!a.notice, 'not the one-line notice it was');
      assert.ok(!a.inFold, 'not inside a work fold');
      assert.equal(a.lead, 'Recap');
      assert.match(a.text, /keyed the page cache/);
      assert.equal(a.lines, 3, 'collapsed to three lines');
      assert.match(a.src, /^From Claude's away summary · written \S+ · Show more$/);
      await t.page.click('#rows .recap .src a');
      await t.frame();
      const b = await card();
      assert.ok(b.lines > 3, 'expanded: all of it');
      assert.match(b.src, /^From Claude's away summary · written \S+ · Show less$/);
      await t.page.click('#rows .recap .src a');
      await t.frame();
      assert.equal((await card()).lines, 3, 'collapsed again');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
