// node --test apple/Packages/YahuiApp/Tests/chat/hover.test.mjs
// Hover texts say something the element does not already show (hover
// information was wrong everywhere): a sweep over a conversation
// with most row kinds finds no hover that repeats its element's own text
// and no empty one; links show their full address; a mention its full
// path; no hover over a whole answer (the model's name was); no control
// that cannot work (Retry, Check status that did nothing).
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
function conversation() {
  let p = 0;
  const at = (x, turn = 'T1') => Object.assign({position: String(++p * 256), revision: '1', turn_id: turn, created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    items: [
      at({id: 'u1', kind: 'user_message', blocks: [...text('Look at https://example.com/a'), {type: 'mention', path: '/w/proj/src/deep/main.rs'}]}),
      at({id: 'p1', kind: 'peer_message', state: 'delivered', from: '/root/a', to: '/root', message_type: 'MESSAGE', body: {text: 'hi'}}),
      at({id: 'c1', kind: 'tool_call', name: 'exec_command', tool_kind: 'execute', state: 'unknown', call_id: 'k', locations: [], display: {type: 'shell', command: 'make'}}),
      at({id: 'n1', kind: 'notice', text: 'odd level', level: 'chatter'}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, model: 'gpt-x', blocks: text('See [docs](https://example.com/docs).')}),
      at({id: 'u2', kind: 'user_message', blocks: text('Again')}, 'T2'),
    ],
    turns: [
      {id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000},
      {id: 'T2', position: String(256 * 7), revision: '1', state: 'ended', outcome: 'failed', error: {category: 'transient', code: 'ECONNRESET', message: {text: 'connection reset by peer'}}},
    ],
  };
}

test('hover texts add something; none repeats what is shown; no dead controls', {skip}, async () => {
  const t = await openPage({width: 900, height: 1200});
  try {
    await load(t.page, conversation());
    await t.frame();
    await t.page.click('.wk-h');
    await t.frame();
    // Links are left out: a link always shows its full address, even when that is its text.
    const titles = await t.page.$$eval('#rows [title]:not(a[data-link])', els => els.map(e => ({title: e.getAttribute('title'), text: e.textContent.trim(), tag: e.tagName, cls: e.className})));
    for (const x of titles) {
      assert.ok(x.title.trim(), `empty hover on ${x.tag}.${x.cls}`);
      assert.notEqual(x.title.trim(), x.text, `the hover repeats the text: ${x.tag}.${x.cls} "${x.title}"`);
    }
    assert.equal(await t.page.locator('#rows .ans[title], #rows [role="article"][title]').count(), 0, 'no hover over a whole message');
    assert.equal(await t.page.getAttribute('.chipx', 'title'), '/w/proj/src/deep/main.rs');
    for (const a of await t.page.$$eval('#rows a[data-link]', as => as.map(a => [a.getAttribute('title'), a.dataset.link]))) assert.equal(a[0], a[1]);
    assert.equal(await t.page.locator('[data-act="noop"]').count(), 0, 'no control that does nothing');
    assert.match(await t.page.getAttribute('.wk-r[data-target="c1"]', 'title'), /doesn't say how this call ended/);
    assert.equal(await t.page.locator('button:has-text("Retry")').count(), 0);
    assert.equal(await t.page.locator('button.cpy[title="Copy details"]').count(), 1);
    assert.match(await t.page.getAttribute('.mark-int.bad', 'title'), /connection reset/);
    assert.equal(await t.page.getAttribute('#latest', 'title'), 'Jump to latest (⌘↓)');
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});
