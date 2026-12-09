// node --test apple/Packages/YahuiApp/Tests/chat/hookcontinue.test.mjs
// A Stop hook that blocked the end of a turn (03.03: a `hook` item, outcome
// blocked, `target` the answer it interrupted, that answer not final): the
// answer is interim work, not the turn's answer; one compact line "Stop hook:
// continuing · <reason>"; the turn stays working until the real final
// answer, which is then the turn's answer with the interim one in the fold.
// Constructed protocol data. Chromium and WebKit; the page's time zone is UTC
// (the times are written in UTC, the line shows local time).
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
let p = 0;
const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
const base = () => {
  p = 0;
  return [
    at({id: 'u1', kind: 'user_message', blocks: text('Fix the build')}),
    at({id: 'c1', kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'k1', locations: [], display: {type: 'shell', command: 'make', exit_code: 0}}),
    at({id: 'a1', kind: 'assistant_message', phase: 'answer', blocks: text('Fixed the build.')}),
    at({id: 'h1', kind: 'hook', event: 'Stop', name: 'require-tests', outcome: 'blocked', exit_code: 2, target: 'a1', output: {text: 'Tests were not run\nRun them first.'}}),
  ];
};

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: a Stop hook that continues makes the answer interim; the turn works on until the final answer`, {skip: sk}, async () => {
    const t = await openPage({engine, timezoneId: 'UTC'});
    try {
      const items = base();
      await load(t.page, {meta: {showHooks: true}, items, turns: [{id: 'T1', position: '1', revision: '1', state: 'running', started_at: '2026-01-01T10:00:00Z'}],
        live: {activity: {state: 'working', since: '2026-01-01T10:00:05Z'}}});
      await t.frame();
      const answer = await t.page.evaluate(() => { const a = document.querySelector('[data-item="a1"]'); return a && a.className; });
      assert.ok(answer, 'the interrupted answer is drawn');
      assert.match(answer, /\bwmsg\b/, 'drawn as interim work');
      assert.doesNotMatch(answer, /assistant-markdown/, 'not as the turn\'s answer');
      const line = await t.page.evaluate(() => { const r = document.querySelector('.row[data-key="h1"]'); return r && r.textContent.replace(/\s+/g, ' ').trim(); });
      assert.match(line, /Stop hook: continuing\s*· Tests were not run 10:00$/, line);
      assert.doesNotMatch(line, /blocked/);
      let d = await t.dbg();
      assert.ok(d.types.working, 'still working: ' + JSON.stringify(d.types));

      // The agent goes on and gives its real final answer; the turn ends.
      const more = [
        at({id: 'c2', kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'k2', locations: [], display: {type: 'shell', command: 'make test', exit_code: 0}}),
        at({id: 'a2', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Fixed the build; the tests pass.')}),
      ];
      await load(t.page, {meta: {showHooks: true}, items: [...items, ...more], turns: [{id: 'T1', position: '1', revision: '2', state: 'ended', outcome: 'completed', duration_ms: 9000}]});
      await t.frame();
      d = await t.dbg();
      assert.ok(!d.types.working, 'ended');
      const final = await t.page.evaluate(() => document.querySelector('[data-item="a2"]').className);
      assert.match(final, /assistant-markdown/);
      assert.equal(await t.page.locator('.row[data-key="a1"]').count(), 0, 'the interim answer is in the fold');
      assert.equal(await t.page.locator('.row[data-key="h1"] .hookgo').count(), 1, 'the hook line stays in place');

      // Ended with no later answer marked final: the interrupted one is still not the answer.
      const noFinal = [...items, at({id: 'a3', kind: 'assistant_message', phase: 'answer', blocks: text('Tests pass.')})];
      await load(t.page, {meta: {showHooks: true}, items: noFinal, turns: [{id: 'T1', position: '1', revision: '3', state: 'ended', outcome: 'completed', duration_ms: 9000}]});
      await t.frame();
      assert.equal(await t.page.locator('.row[data-key="a1"]').count(), 0);
      assert.equal(await t.page.locator('.row[data-key="a3"] .assistant-markdown').count(), 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
