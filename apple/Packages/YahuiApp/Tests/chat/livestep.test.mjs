// node --test apple/Packages/YahuiApp/Tests/chat/livestep.test.mjs
// One live step while the agent works: a running call or "Thinking",
// never "Worked" plus a separate "Thinking…" row between steps. Thinking
// without text is a step of the fold like a running call; each change rolls
// the old step up and the new one in. CONSTRUCTED items, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const at = '2026-01-01T10:00:00Z';
const item = (id, n, kind, extra) => Object.assign({id, kind, position: String(n * 256), revision: '1', turn_id: 't1', created_at: at}, extra);
const call = (id, n, state) => item(id, n, 'tool_call', {name: 'Bash', tool_kind: 'execute', state, call_id: id, locations: [], started_at: at, display: {type: 'shell', command: 'step ' + id}});
// Thinking without text, or with a summary and its title (Codex): both are steps of the fold.
const think = (id, n, text) => item(id, n, 'reasoning', text ? {visibility: 'summary', subject: 'Title ' + id, body: {text: `**Title ${id}**\n${'more words '.repeat(40)}`}} : {visibility: 'redacted'});
const turn = {id: 't1', position: '0', revision: '1', state: 'running', started_at: at};
const live = {activity: {state: 'working', observed_at: at}, requests: [], queue: [], tasks: []};

/** tool, think, tool, think, tool as the record grows: each step's items. */
function steps(text) {
  const prompt = item('u', 1, 'user_message', {blocks: [{type: 'text', body: {text: 'go'}}]});
  const out = [];
  const done = [];
  let n = 2;
  for (const [i, k] of ['a', 'r1', 'b', 'r2', 'c'].entries()) {
    if (k.startsWith('r')) { done.push(think(k, n++, text)); out.push({items: [prompt, ...done], want: 'think:' + k, title: text ? 'Title ' + k : ''}); continue; }
    out.push({items: [prompt, ...done, call(k, n, 'running')], want: k});
    done.push(call(k, n++, 'succeeded'));
    // The call returned, nothing recorded yet: the agent thinks.
    if (i < 4) out.push({items: [prompt, ...done], want: 'think', title: ''});
  }
  return out;
}

for (const engine of ['chromium', 'webkit']) for (const text of [false, true]) {
  test(`${engine}: tool, think${text ? ' (with a summary)' : ''}, tool, think, tool: one fold, never "Worked", always one live row that rolls`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      let prev = null;
      for (const [i, s] of steps(text).entries()) {
        if (i === 0) await load(t.page, {items: s.items, turns: [turn], live});
        else await t.page.evaluate(u => yahuiChat.apply({upserts: u.map(x => JSON.stringify(x))}), s.items);
        await t.frame();
        const r = await t.page.evaluate(() => {
          const rows = document.querySelector('#rows');
          const liveRows = [...rows.querySelectorAll('.wk-live > .wk-r, .wk-roll > .wk-r:last-child, .wk.live > .wk-h[role=status]')];
          return {folds: rows.querySelectorAll('.wk').length, text: rows.textContent, live: liveRows.length, now: (rows.querySelector('.wk-live') || {}).dataset?.live,
            rolled: !!rows.querySelector('.wk-roll'), title: (() => { const c = rows.querySelector('.wk-live > .wk-r.think code, .wk-roll > .wk-r.think:last-child code'); return c ? {t: c.textContent, h: c.getBoundingClientRect().height} : null; })()};
        });
        const where = `step ${i} (${s.want})`;
        assert.equal(r.folds, 1, `${where}: one fold`);
        assert.doesNotMatch(r.text, /Worked/, `${where}: no Worked header`);
        assert.doesNotMatch(r.text, /Thinking…/, `${where}: no working row of its own`);
        assert.equal(r.live, 1, `${where}: one live row`);
        assert.equal(r.now, s.want, `${where}: the live step`);
        if (s.want.startsWith('think')) {
          assert.equal(r.title.t, s.title, `${where}: the block's title after Thinking`);
          assert.ok(r.title.h < 24, `${where}: on one line`);
        }
        if (prev && prev !== s.want) assert.ok(r.rolled, `${where}: the change rolls`);
        prev = s.want;
      }
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
