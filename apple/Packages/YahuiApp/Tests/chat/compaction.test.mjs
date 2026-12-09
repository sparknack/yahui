// node --test apple/Packages/YahuiApp/Tests/chat/compaction.test.mjs
// Compaction (Codex compacting on its own showed
// nothing): while it runs, the working row "Compacting
// context…" with the spinner in the conversation (the source's activity
// `compacting`, or a compaction item still running); once done, the quiet
// divider "Context compacted". CONSTRUCTED items, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

let pos = 0;
const it = (kind, extra) => Object.assign({id: kind[0] + (++pos), kind, position: String(pos * 256), revision: '1', turn_id: 't1', created_at: '2026-01-01T10:00:00Z'}, extra);
const text = s => [{type: 'text', body: {text: s}}];
const running = {id: 't1', position: '0', revision: '1', state: 'running', started_at: '2026-01-01T10:00:00Z'};
const live = state => ({activity: {state, since: '2026-01-01T10:00:05Z', observed_at: '2026-01-01T10:00:05Z'}, requests: [], queue: [], tasks: []});

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: compacting is the one working row; then the divider "Context compacted"`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      pos = 0;
      const items = [it('user_message', {blocks: text('go on')}), it('tool_call', {name: 'exec_command', tool_kind: 'execute', state: 'succeeded', call_id: 'c1', locations: []})];
      await load(t.page, {items, turns: [running], live: live('compacting')});
      await t.frame();
      const rows = () => t.page.locator('#rows .wk.live');
      assert.equal(await rows().count(), 1, 'one working row');
      assert.equal((await rows().first().textContent()).trim().replace(/\s+/g, ' ').replace(/\d+:\d+.*$/, '').trim(), 'Compacting context…');
      assert.equal(await rows().first().locator('.spin').count(), 1, 'with the spinner');
      assert.equal(await t.page.locator('#dock-activity .tb').count(), 0, 'no banner above the composer');
      // Done: the compaction item, the agent works on.
      await t.page.evaluate(() => yahuiChat.apply({header: {live: {activity: {state: 'working', observed_at: 'x'}, requests: [], queue: [], tasks: []}},
        upserts: [JSON.stringify({id: 'k9', kind: 'compaction', state: 'completed', position: '2560', revision: '1', turn_id: 't1', created_at: '2026-01-01T10:00:30Z'})]}));
      await t.frame();
      assert.doesNotMatch(await t.page.textContent('#rows'), /Compacting/);
      assert.match(await t.page.locator('#rows [role=separator]').last().textContent(), /^Context compacted/);
      // A compaction item still running (opencode) is that working row itself, not a second one.
      await t.page.evaluate(() => yahuiChat.apply({header: {live: {activity: {state: 'compacting', observed_at: 'x'}, requests: [], queue: [], tasks: []}},
        upserts: [JSON.stringify({id: 'k10', kind: 'compaction', state: 'running', position: '2816', revision: '1', turn_id: 't1', created_at: '2026-01-01T10:01:00Z'})]}));
      await t.frame();
      assert.equal(await rows().count(), 1, 'still one working row');
      assert.match(await rows().first().textContent(), /Compacting context…/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
