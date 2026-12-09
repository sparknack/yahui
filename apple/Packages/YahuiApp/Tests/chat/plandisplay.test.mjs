// node --test apple/Packages/YahuiApp/Tests/chat/plandisplay.test.mjs
// Plans in the conversation:
// - a plan tool call (`display.plan`) opens to its document as Markdown with
//   a copy button (a document by reference loads first); the row ends with
//   "Edited by you" when the user changed the plan before approving it
//   (`edited_by_user`);
// - the plan's explanation (`ToolDisplay.todo.explanation`, live
//   `Plan.explanation`) above its steps, in the tool's detail and the dock's
//   plan card.
// Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
const PLAN = '## Reader change\n\n1. Read the record in one pass.\n2. Keep positions stable.\n3. Add the page tests.';
const steps = [{content: 'Read the record', status: 'completed'}, {content: 'Add the page tests', status: 'in_progress', active_form: 'Adding the page tests'}, {content: 'Update the docs', status: 'pending'}];
function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  const tool = (id, name, display) => at({id, kind: 'tool_call', name, tool_kind: 'other', state: 'succeeded', call_id: id, locations: [], display});
  return {
    items: [
      at({id: 'u1', kind: 'user_message', blocks: text('Plan it')}),
      tool('pl1', 'ExitPlanMode', {type: 'plan', path: '/Users/example/proj/.plans/reader.md', edited_by_user: true, body: {text: PLAN}}),
      tool('pl2', 'ExitPlanMode', {type: 'plan', body: {content: {id: 'plan-doc', version: '1', size: PLAN.length, mime: 'text/markdown'}}}),
      tool('td1', 'TodoWrite', {type: 'todo', explanation: 'Reader first, then the page.', entries: steps}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Planned.')}),
    ],
    turns: [{id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 2000}],
    info: {cwd: '/Users/example/proj'},
    live: {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks: [],
      plan: {kind: 'todo', explanation: 'Reader first, then the page.', entries: steps}},
  };
}
// A tool's row, and its detail (the next sibling, when open).
const row = (t, id) => t.page.locator(`.wk-r[data-target="${id}"]`);
const detail = (t, id) => t.page.locator(`.wk-r[data-target="${id}"] + .wk-d`);
const posts = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m);

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: a plan tool call opens to its document; an edited plan says so; explanations above the steps`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conversation());
      await t.frame();
      await t.page.evaluate(() => { for (const k of JSON.parse(yahuiChat.rowKeys('fold'))) yahuiChat.act('fold', k); });
      await t.frame();
      await t.page.evaluate(() => { for (const id of ['pl1', 'pl2', 'td1']) yahuiChat.act('tool', id); });
      await t.frame();

      assert.equal((await row(t, 'pl1').locator('.end').textContent()).trim(), 'Edited by you');
      assert.equal((await row(t, 'pl1').locator('code').textContent()).trim(), '.plans/reader.md');
      const pl1 = detail(t, 'pl1');
      assert.equal(await pl1.locator('.plan-md h2').textContent(), 'Reader change');
      assert.deepEqual(await pl1.locator('.plan-md ol li').allTextContents(), ['Read the record in one pass.', 'Keep positions stable.', 'Add the page tests.']);
      await pl1.locator('.gb .lab .cpy').click();
      await t.frame();
      assert.deepEqual(posts(t).filter(m => m.type === 'copy').map(m => m.text), [PLAN]);

      // Not edited: no mark. A document by reference: read, then drawn as Markdown.
      assert.equal((await row(t, 'pl2').locator('.end').textContent()).trim(), '');
      const read = posts(t).find(m => m.type === 'readContent' && m.id === 'plan-doc');
      assert.ok(read, 'the document is read');
      await t.page.evaluate(([req, s]) => yahuiChat.content(req, {text: s, nextOffset: s.length, eof: true}), [read.req, PLAN]);
      await t.frame();
      assert.equal(await detail(t, 'pl2').locator('.plan-md h2').textContent(), 'Reader change');

      // The todo tool: its explanation, then its steps.
      const order = await detail(t, 'td1').evaluate(d => [...d.querySelectorAll('.plan-x, .yx-steplist')].map(x => x.className));
      assert.deepEqual(order, ['plan-x', 'yx-steplist']);
      assert.equal(await detail(t, 'td1').locator('.plan-x').textContent(), 'Reader first, then the page.');

      // The dock's plan card.
      await t.page.evaluate(() => yahuiChat.act('strip', 'plan'));
      await t.frame();
      assert.equal(await t.page.locator('#dock-activity .yx-card.dockc .plan-x').textContent(), 'Reader first, then the page.');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
