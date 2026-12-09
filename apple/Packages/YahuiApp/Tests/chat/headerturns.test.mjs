// node --test apple/Packages/YahuiApp/Tests/chat/headerturns.test.mjs
// The host (ChatSession.refresh) leaves `turns` out of an apply's header while they are the ones it
// sent last: the page keeps the turns it holds, so a header without them draws exactly what the
// same header with the unchanged turns draws.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: a header without unchanged turns draws the same as one with them`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const c = longConversation(6);
    // The last turn is running; its answer streams.
    c.turns[5] = Object.assign({}, c.turns[5], {state: 'running', outcome: undefined, duration_ms: undefined});
    const last = c.items[c.items.length - 1];
    const live = {activity: {state: 'working', observed_at: '2026-01-01T10:00:01Z', freshness: 'live', label: 'Writing'}};
    const delta = (k, withTurns) => {
      const it = Object.assign({}, last, {revision: String(1 + k), blocks: [{type: 'text', body: {text: 'Answer 5 ' + 'more '.repeat(k)}}], streaming: true});
      const header = {info: {}, live, capabilities: {}, has_more: false};
      if (withTurns) header.turns = c.turns;
      return {header, upserts: [JSON.stringify(it)], removed: []};
    };
    const draw = async withTurns => {
      const t = await openPage({engine});
      try {
        await load(t.page, Object.assign({live}, c));
        await t.frame();
        for (let k = 1; k <= 3; k++) {
          await t.page.evaluate(p => yahuiChat.apply(p), delta(k, withTurns));
          await t.frame();
        }
        assert.deepEqual(t.errors, []);
        return await t.page.evaluate(() => document.getElementById('rows').innerHTML);
      } finally { await t.browser.close(); }
    };
    const withTurns = await draw(true);
    assert.match(withTurns, /more more more/);
    assert.equal(await draw(false), withTurns);
  });
}
