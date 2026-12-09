// node --test apple/Packages/YahuiApp/Tests/chat/loading.test.mjs
// While a conversation is loading (no snapshot since the page was reset: a pane shown for the first
// time, a slow machine, a reconnect) the list shows that it is loading, never "No messages yet"
// (that only once loaded and really empty). A watch that ends before loading: why.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, longConversation, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');
const types = rows => rows.map(r => r.type);

test('projection: loading until loaded; empty only when loaded; a failure said', () => {
  assert.deepEqual(types(P.project({items: [], turns: {}, loaded: false}).rows), ['loading']);
  assert.deepEqual(types(P.project({items: [], turns: {}, loaded: false, loadError: 'gone'}).rows), ['loadfail']);
  assert.deepEqual(types(P.project({items: [], turns: {}, loaded: true}).rows), ['empty']);
  // Without the flag (older callers): as before.
  assert.deepEqual(types(P.project({items: [], turns: {}}).rows), ['empty']);
});

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: loading, then empty or messages; a reconnect loads again; a failed watch is said`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      const body = () => t.page.evaluate(() => document.getElementById('rows').innerText);
      const setMeta = () => t.page.evaluate(() => yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', canOpenTerminal: true}));
      await setMeta();
      // A pane shown for the first time: reset, nothing yet (a slow machine).
      await t.page.evaluate(() => yahuiChat.reset({}));
      await t.frame();
      await t.page.waitForTimeout(300);
      assert.equal(await t.page.locator('.loading-c').count(), 1, 'loading');
      assert.doesNotMatch(await body(), /No messages yet/);
      // Loaded and empty.
      await t.page.evaluate(() => yahuiChat.apply({header: {turns: [], info: {}, live: null, capabilities: {}, has_more: false}, upserts: []}));
      await t.frame();
      assert.match(await body(), /No messages yet/);
      assert.equal(await t.page.locator('.loading-c').count(), 0);
      // A reconnect (the host resets the page): loading again, then messages.
      await t.page.evaluate(() => yahuiChat.reset({}));
      await t.frame();
      assert.equal(await t.page.locator('.loading-c').count(), 1);
      const c = longConversation(2);
      await t.page.evaluate(c => yahuiChat.apply({header: {turns: c.turns, info: {}, live: null, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))}), c);
      await t.frame();
      assert.equal(await t.page.locator('.loading-c').count(), 0);
      assert.match(await body(), /Prompt number 1/);
      // A watch that ends before anything loaded: why, not loading forever.
      await t.page.evaluate(() => yahuiChat.reset({}));
      await t.page.evaluate(() => yahuiChat.closed('not_ready'));
      await t.frame();
      assert.match(await body(), /Couldn't load this conversation/);
      // Once loaded, an ending changes nothing in the list.
      await t.page.evaluate(c => { yahuiChat.reset({}); yahuiChat.apply({header: {turns: c.turns, info: {}, live: null, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))}); yahuiChat.closed('x'); }, c);
      await t.frame();
      assert.match(await body(), /Prompt number 1/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // A snapshot of a record the source has not read yet (`index_state: building`, no items): still
  // loading, never an empty list (on the iPhone: a blank chat, a blank gap in the sub-agent
  // sheet); the items that follow show; a record that stays unread is shown as it is after a while.
  test(`${engine}: a snapshot of a record not read yet keeps the loading state until its items come`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      const body = () => t.page.evaluate(() => document.getElementById('rows').innerText);
      await t.page.evaluate(() => yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''}));
      await t.page.evaluate(() => yahuiChat.reset({}));
      await t.page.evaluate(() => yahuiChat.apply({header: {turns: [], info: {}, live: null, capabilities: {}, has_more: false, index_state: 'building'}, upserts: []}));
      await t.frame();
      assert.equal(await t.page.locator('.loading-c').count(), 1, 'still loading');
      assert.doesNotMatch(await body(), /No messages yet/);
      const c = longConversation(3);
      await t.page.evaluate(c => yahuiChat.apply({header: {turns: c.turns, index_state: 'building'}, upserts: c.items.map(i => JSON.stringify(i))}), c);
      await t.frame(); await t.frame();
      assert.equal(await t.page.locator('.loading-c').count(), 0);
      assert.ok((await t.page.locator('#rows > .row').count()) > 1, 'the items show');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
