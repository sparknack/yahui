// node --test apple/Packages/YahuiApp/Tests/chat/copy.test.mjs
// Every copy control in the chat page is the same icon button: two overlapped
// rounded squares, the label as its tooltip; after copying a check for about 2 s, the tooltip
// unchanged. Code blocks, the Copy after the final answer, a tool terminal's command, a section's
// body, a failed turn's details.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
function conversation() {
  let p = 0;
  const at = (x, turn = 'T1') => Object.assign({position: String(++p * 256), revision: '1', turn_id: turn, created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    items: [
      at({id: 'u1', kind: 'user_message', blocks: text('Run it')}),
      at({id: 'c1', kind: 'tool_call', name: 'exec_command', tool_kind: 'execute', state: 'succeeded', call_id: 'k', locations: [], display: {type: 'shell', command: 'make all', exit_code: 0}, output: {text: 'built'}}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Done:\n\n```sh\nmake all\n```')}),
      at({id: 'u2', kind: 'user_message', blocks: text('Again')}, 'T2'),
    ],
    turns: [
      {id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000},
      {id: 'T2', position: String(256 * 5), revision: '1', state: 'ended', outcome: 'failed', error: {category: 'provider', code: 'E1', message: {text: 'it broke'}}},
    ],
  };
}

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: one copy button style; a check after copying, the tooltip kept`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 900, height: 1200});
    try {
      await load(t.page, conversation());
      await t.page.evaluate(() => yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', showCopyFinal: true}));
      await t.frame();
      await t.page.click('.wk-h');
      await t.frame();
      await t.page.click('.wk-r[data-target="c1"]');
      await t.frame();
      const buttons = await t.page.$$eval('.cpy', bs => bs.map(b => ({title: b.title, aria: b.getAttribute('aria-label'), text: b.textContent.trim(), tag: b.tagName,
        icon: getComputedStyle(b.firstElementChild).webkitMaskImage || getComputedStyle(b.firstElementChild).maskImage, w: b.getBoundingClientRect().width})));
      const titles = buttons.map(b => b.title).sort();
      for (const want of ['Copy as Markdown', 'Copy code', 'Copy command', 'Copy details']) assert.ok(titles.includes(want), `${want} in ${titles}`);
      for (const b of buttons) {
        assert.equal(b.tag, 'BUTTON');
        assert.equal(b.text, '', 'an icon, no text');
        assert.equal(b.title, b.aria);
        assert.match(b.icon, /svg/);
      }
      assert.equal(new Set(buttons.map(b => b.icon)).size, 1, 'one icon');
      // No copy control left as text.
      assert.equal(await t.page.evaluate(() => [...document.querySelectorAll('#rows a, #rows button')].filter(e => /^Copy/.test(e.textContent.trim())).length), 0);
      // Copy: the check, then back after about 2 s; the tooltip stays.
      const b = t.page.locator('.msg-copy');
      const icon0 = await b.evaluate(e => getComputedStyle(e.firstElementChild).webkitMaskImage || getComputedStyle(e.firstElementChild).maskImage);
      await b.click();
      assert.equal(await b.evaluate(e => e.classList.contains('done')), true);
      assert.notEqual(await b.evaluate(e => getComputedStyle(e.firstElementChild).webkitMaskImage || getComputedStyle(e.firstElementChild).maskImage), icon0, 'the check');
      assert.equal(await b.getAttribute('title'), 'Copy as Markdown');
      await t.page.waitForTimeout(1600);
      assert.equal(await b.evaluate(e => e.classList.contains('done')), true, 'still a check at 1.6 s');
      await t.page.waitForTimeout(700);
      assert.equal(await b.evaluate(e => e.classList.contains('done')), false, 'back after 2 s');
      const copied = t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'copy');
      assert.deepEqual(copied.at(-1), {type: 'copy', text: 'Done:\n\n```sh\nmake all\n```'});
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
