// node --test apple/Packages/YahuiApp/Tests/chat/longwords.test.mjs
// A word longer than the column (a path, a URL, a token) breaks anywhere in
// a message: the user's bubble, the agent's answer and a sub-agent's message
// stay inside the column, on a phone's width and a narrow pane; code blocks
// keep their lines. CONSTRUCTED data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

// No hyphen or space in it: nothing a line may break at but the rule under test.
const LONG = '/Users/example/projects/demo/' + 'averylongdirectoryname/'.repeat(8) + 'guard/hooks';
const text = s => [{type: 'text', body: {text: s}}];

function conversation() {
  const turns = [{id: 'T0', position: '256', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 3000}];
  const at = (id, p, x) => Object.assign({id, turn_id: 'T0', position: String(p * 256), revision: '1', created_at: '2026-01-01T10:00:00Z'}, x);
  const items = [
    at('u0', 1, {kind: 'user_message', blocks: text('Install the hooks with core.hooksPath set to ' + LONG + ' and run the check.')}),
    at('s0', 2, {kind: 'assistant_message', phase: 'answer', author: {name: 'Reviewer', agent_type: 'general'}, blocks: text('Set it to ' + LONG + ' as asked.')}),
    at('a0', 3, {kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Done: hooks at ' + LONG + '.\n\n```\n' + LONG + '\n```')}),
  ];
  return {items, turns, provider: 'claude', agentName: 'Claude Code'};
}

for (const engine of ['chromium', 'webkit']) {
  for (const width of [390, 560]) {
    test(`${engine}, ${width} px: a long word in a message breaks inside the column`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
      const t = await openPage({engine, width, height: 900});
      try {
        await load(t.page, conversation());
        await t.frame();
        // A sub-agent's message is work: open the fold that holds it.
        await t.page.evaluate(() => { for (const k of JSON.parse(yahuiChat.rowKeys('fold'))) yahuiChat.act('fold', k); });
        await t.frame();
        const r = await t.page.evaluate(() => {
          const col = document.querySelector('#rows').getBoundingClientRect();
          const out = [];
          for (const [what, sel] of [['user', '.node-user'], ['sub-agent', '.ans.by-sub'], ['answer', '.ans:not(.by-sub)']]) {
            const el = document.querySelector(sel);
            if (!el) { out.push([what, 'missing']); continue; }
            // The farthest right any text of it reaches.
            const range = document.createRange(); range.selectNodeContents(el);
            const right = Math.max(...[...range.getClientRects()].filter(x => !x.width || !el.querySelector('pre') || ![...el.querySelectorAll('pre')].some(p => { const b = p.getBoundingClientRect(); return x.top >= b.top - 0.5 && x.bottom <= b.bottom + 0.5; })).map(x => x.right));
            const box = el.getBoundingClientRect();
            out.push([what, right <= box.right + 0.5 && box.right <= col.right + 0.5 ? 'inside' : `out: text to ${right.toFixed(1)}, box to ${box.right.toFixed(1)}, column to ${col.right.toFixed(1)}`]);
          }
          const pre = document.querySelector('.ans pre');
          out.push(['code block', pre && getComputedStyle(pre).whiteSpace === 'pre' ? 'keeps its line' : 'wraps']);
          return out;
        });
        assert.deepEqual(r, [['user', 'inside'], ['sub-agent', 'inside'], ['answer', 'inside'], ['code block', 'keeps its line']]);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}
