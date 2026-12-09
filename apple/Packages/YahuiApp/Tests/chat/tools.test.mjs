// node --test apple/Packages/YahuiApp/Tests/chat/tools.test.mjs
// A command that succeeded shows a check mark, not "exit 0", in its row
// and in the expanded tool terminal's header; a failure keeps its exit
// code; the header stays on one line however long the command (the
// command is cut with an ellipsis). Made-up items, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
const LONG = 'cargo test --workspace --no-fail-fast -- --nocapture --test-threads=1 ' + 'some/very/long/path/argument '.repeat(8);

function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  const sh = (id, state, code, command) => at({id, kind: 'tool_call', name: 'exec_command', tool_kind: 'execute', state, call_id: id, locations: [], duration_ms: 1200,
    display: {type: 'shell', command, exit_code: code}, output: {text: 'line one\nline two'}});
  return {
    items: [at({id: 'u1', kind: 'user_message', blocks: text('Run them')}), sh('ok1', 'succeeded', 0, LONG), sh('bad1', 'failed', 2, 'false'),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Done.')})],
    turns: [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 3000}],
  };
}

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: success is a check mark, failure its exit code; the terminal header is one line`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 460, height: 800});
    try {
      await load(t.page, conversation());
      await t.frame();
      await t.page.click('.wk-h');
      await t.frame();
      const row = id => t.page.locator(`.wk-r[data-target="${id}"]`);
      const okRow = await row('ok1').innerText();
      assert.match(okRow, /✓/);
      assert.doesNotMatch(okRow, /exit 0/);
      assert.match(await row('bad1').innerText(), /exit 2/);
      for (const id of ['ok1', 'bad1']) { await row(id).click(); await t.frame(); }
      const heads = await t.page.evaluate(() => [...document.querySelectorAll('.yx-tterm-head')].map(h => {
        const label = h.querySelector('span');
        const code = h.querySelector('code');
        return {text: h.innerText, labelLines: label.getClientRects().length, labelH: label.getBoundingClientRect().height,
          lineH: parseFloat(getComputedStyle(h).fontSize) * 1.6, h: h.getBoundingClientRect().height, cut: code.scrollWidth > code.clientWidth,
          right: h.getBoundingClientRect().right, kidsRight: Math.max(...[...h.children].map(k => k.getBoundingClientRect().right))};
      }));
      assert.equal(heads.length, 2);
      const [ok, bad] = heads;
      assert.match(ok.text, /✓/);
      assert.doesNotMatch(ok.text, /exit 0/);
      assert.match(bad.text, /exit 2/);
      for (const h of heads) {
        assert.equal(h.labelLines, 1, '"Tool terminal" on one line');
        assert.ok(h.labelH <= h.lineH, `label ${h.labelH}px tall`);
        assert.ok(h.kidsRight <= h.right + 0.5, 'nothing spills out of the header');
      }
      assert.ok(ok.cut, 'the long command is cut, not wrapped');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
