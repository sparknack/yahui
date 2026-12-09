// node --test apple/Packages/YahuiApp/Tests/chat/earlierpages.test.mjs
// Earlier pages are read before the reader reaches the top (readers scroll up a lot): no `loadEarlier`
// while more than two screens are loaded above the view, exactly one once fewer are, and none more while
// that one is on its way (until the host's setLoading(false)); then the next one at the threshold again.
// Folds drawn meanwhile read nothing. CONSTRUCTED items, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const asked = t => t.posted.filter(m => m.type === 'loadEarlier').length;
const scrollTo = async (t, y) => { await t.page.evaluate(y => { document.getElementById('scroller').scrollTop = y; }, y); await t.frame(); await t.frame(); };
const view = t => t.page.evaluate(() => { const s = document.getElementById('scroller'); return {top: s.scrollTop, h: s.clientHeight, all: s.scrollHeight}; });

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: an earlier page is asked for once fewer than two screens are loaded above, one at a time`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, height: 600});
    try {
      await load(t.page, longConversation(40));
      await t.page.evaluate(() => yahuiChat.apply({header: {has_more: true}}));
      await t.frame(); await t.frame();
      const v = await view(t);
      assert.ok(v.all > v.h * 8, 'a long list');
      assert.ok(v.top > v.h * 2, 'at the bottom, far from the top');
      assert.equal(asked(t), 0, 'far from the top: nothing asked');
      // Up, still more than two screens above: nothing.
      await scrollTo(t, v.h * 2 + 200);
      assert.equal(asked(t), 0, 'two screens and more above: nothing asked');
      // Across the threshold: exactly one.
      await scrollTo(t, v.h * 2 - 100);
      assert.equal(asked(t), 1, 'fewer than two screens above: one page asked for');
      // On to the top while it is on its way: no second one.
      for (const y of [v.h, v.h / 2, 0]) await scrollTo(t, y);
      assert.equal(asked(t), 1, 'one at a time');
      // The page arrives above (the row being read stays): the next one again only at the threshold.
      await t.page.evaluate(() => {
        const items = [];
        for (let i = 0; i < 30; i++) items.push(JSON.stringify({id: 'old' + i, kind: 'user_message', turn_id: null, position: String(1 + i), revision: '1', created_at: '2026-01-01T09:00:00Z',
          blocks: [{type: 'text', body: {text: 'Older prompt ' + i + '\n\n' + 'Some text. '.repeat(30)}}]}));
        yahuiChat.apply({header: {has_more: true}, upserts: items});
        yahuiChat.setLoading(false);
      });
      await t.frame(); await t.frame();
      const after = await view(t);
      if (after.top >= after.h * 2) assert.equal(asked(t), 1, 'the page put more than two screens above: nothing more yet');
      // Up as a reader goes, half a screen at a time. The new rows above are drawn at estimated heights until
      // measured, and measuring them keeps the row being read, so a jump lands where the measured rows put it:
      // the threshold is the measured distance, not the scroll asked for.
      let v2 = after;
      for (let i = 0; i < 60 && asked(t) === 1 && v2.top > 0; i++) {
        assert.ok(v2.top >= v2.h * 2, `two screens and more above (${v2.top}): nothing asked yet`);
        await scrollTo(t, Math.max(0, v2.top - v2.h / 2));
        v2 = await view(t);
      }
      assert.equal(asked(t), 2, 'at the threshold again: the next page');
      assert.ok(v2.top < v2.h * 2, `asked with fewer than two screens above (${v2.top})`);
      assert.deepEqual(t.posted.filter(m => m.type === 'loadItems'), [], 'no fold read on the way');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: without earlier history nothing is asked, however close to the top`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, height: 600});
    try {
      await load(t.page, longConversation(40));
      await t.frame();
      for (const y of [1000, 200, 0]) await scrollTo(t, y);
      assert.equal(asked(t), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
