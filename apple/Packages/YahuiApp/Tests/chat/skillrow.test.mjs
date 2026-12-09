// node --test apple/Packages/YahuiApp/Tests/chat/skillrow.test.mjs
// A skill the agent loaded (`display.skill {name, args?}`): its own row, the
// skill's name after the tool's name; opened, the arguments it was given
// (with Copy) above what the call returned, not the call's raw input.
// Without arguments: the output alone. Constructed protocol data. Chromium
// and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  const skill = (id, display) => at({id, kind: 'tool_call', name: 'Skill', tool_kind: 'other', state: 'succeeded', call_id: id, locations: [], display,
    input: {text: JSON.stringify({skill: display.name, args: display.args})}, output: {text: 'Launching skill: ' + display.name}});
  return {
    items: [
      at({id: 'u1', kind: 'user_message', blocks: text('Review it')}),
      skill('s1', {type: 'skill', name: 'review-pr', args: '--strict 42'}),
      skill('s2', {type: 'skill', name: 'changelog'}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Reviewed.')}),
    ],
    turns: [{id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 2000}],
  };
}
const row = (t, id) => t.page.locator(`.wk-r[data-target="${id}"]`);
const detail = (t, id) => t.page.locator(`.wk-r[data-target="${id}"] + .wk-d`);
const labs = (t, id) => detail(t, id).locator('.gb .lab').evaluateAll(ls => ls.map(l => l.firstChild.textContent.trim()));
const posts = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m);

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: a skill call names the skill; opened, its arguments then the output`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conversation());
      await t.frame();
      await t.page.evaluate(() => { for (const k of JSON.parse(yahuiChat.rowKeys('fold'))) yahuiChat.act('fold', k); });
      await t.frame();
      await t.page.evaluate(() => { yahuiChat.act('tool', 's1'); yahuiChat.act('tool', 's2'); });
      await t.frame();

      assert.equal(await row(t, 's1').locator('.n').textContent(), 'Skill');
      assert.equal((await row(t, 's1').locator('code').textContent()).trim(), 'review-pr', 'the skill\'s name, not the raw input');
      assert.deepEqual(await labs(t, 's1'), ['Arguments', 'Output'], 'no raw Input section');
      assert.equal(await detail(t, 's1').locator('.gb .sec').first().locator('pre').textContent(), '--strict 42');
      assert.match(await detail(t, 's1').textContent(), /Launching skill: review-pr/);
      await detail(t, 's1').locator('.lab .cpy').first().click();
      await t.frame();
      assert.deepEqual(posts(t).filter(m => m.type === 'copy').map(m => m.text), ['--strict 42']);

      assert.equal((await row(t, 's2').locator('code').textContent()).trim(), 'changelog');
      assert.deepEqual(await labs(t, 's2'), ['Output'], 'no arguments: the output alone');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
