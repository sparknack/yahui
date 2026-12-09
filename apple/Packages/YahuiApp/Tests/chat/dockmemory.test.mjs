// node --test apple/Packages/YahuiApp/Tests/chat/dockmemory.test.mjs
// Each conversation keeps its own open dock card. A reset of the same
// conversation (a refresh, a reconnect) keeps the card open; a reset into
// another conversation shows that one's last state, and one never seen
// before starts with no card open. Every conversation's task list is the
// same card (`work`), so a card shared across conversations would open by
// itself in any conversation that has tasks.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, skip, skipWebKit} from './pagekit.mjs';

const task = (id, state) => ({id, kind: 'subagent', state, title: 'agent ' + id, launched_by: 't:' + id});
const live = tasks => ({activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks});

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the open work card is remembered per conversation`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      // A reset into the conversation `key` (or the same one again), with running tasks of its own.
      const show = async (key, ids) => {
        await t.page.evaluate(([key, l]) => {
          yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''});
          yahuiChat.reset({draftKey: key, draft: ''});
          yahuiChat.apply({header: {turns: [], info: {}, live: l, capabilities: {}, has_more: false}, upserts: []});
        }, [key, live(ids.map(id => task(id, 'running')))]);
        await t.frame();
      };
      const open = async () => (await t.page.locator('#dock-activity .yx-card.dockc').count()) === 1;
      const strip = () => t.page.locator('#dock-activity .tb.work').count();
      const rows = () => t.page.$$eval('#dock-activity .sarow b', bs => bs.map(b => b.textContent));

      await show('A', ['a1', 'a2']);
      assert.equal(await open(), false, 'A, never seen: closed');
      await t.page.click('#dock-activity .tb.work');
      await t.frame();
      assert.equal(await open(), true, 'A: opened');
      assert.deepEqual(await rows(), ['agent a1', 'agent a2']);

      await show('B', ['b1']);
      assert.equal(await open(), false, 'B, never seen, has tasks: closed');
      assert.equal(await strip(), 1, 'B: its collapsed row is there');
      await t.page.click('#dock-activity .tb.work');
      await t.frame();
      assert.equal(await open(), true, 'B: opened');
      assert.deepEqual(await rows(), ['agent b1']);

      await show('A', ['a1', 'a2']);
      assert.equal(await open(), true, 'back to A: open, as left');
      assert.deepEqual(await rows(), ['agent a1', 'agent a2']);

      await show('A', ['a1', 'a2']);
      assert.equal(await open(), true, 'A reset into A: still open');

      // Closed in A, then B (left open) and back: A stays closed, B stays open.
      await t.page.click('#dock-activity .dockc .strip-x');
      await t.frame();
      assert.equal(await open(), false, 'A: closed');
      await show('B', ['b1']);
      assert.equal(await open(), true, 'B: still open');
      await show('A', ['a1', 'a2']);
      assert.equal(await open(), false, 'A: still closed');

      await show('C', ['c1']);
      assert.equal(await open(), false, 'C, never seen: closed');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
