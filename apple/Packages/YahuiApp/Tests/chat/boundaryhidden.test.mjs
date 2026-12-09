// node --test apple/Packages/YahuiApp/Tests/chat/boundaryhidden.test.mjs
// A boundary that hid turns (`Boundary.turns_hidden`): a rewind says how far
// it went ("Rewound 2 turns", "Rewound 1 turn"); any other boundary adds "N
// turns hidden" after its words; none (or 0) changes nothing. Constructed
// protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
function conversation(boundaries) {
  let p = 0;
  const at = (turn, x) => Object.assign({position: String(++p * 256), revision: '1'}, turn ? {turn_id: turn} : {}, x);
  const items = [at('T1', {id: 'u1', kind: 'user_message', blocks: text('Hello')}), at('T1', {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Hi.')})];
  boundaries.forEach((b, i) => items.push(at(null, Object.assign({id: 'b' + i, kind: 'boundary'}, b))));
  return {items, turns: [{id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}]};
}

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: a boundary says how many turns it hid`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conversation([
        {reason: 'rolled_back', turns_hidden: 2},
        {reason: 'rolled_back', turns_hidden: 1},
        {reason: 'rolled_back'},
        {reason: 'history_reloaded', turns_hidden: 3, detail: 'compacted'},
        {reason: 'resumed', turns_hidden: 0},
      ]));
      await t.frame();
      const lines = await t.page.evaluate(() => [...document.querySelectorAll('.row[data-key^="b"] .sessdiv')].map(d => ({
        word: d.querySelector('b').textContent, facts: d.querySelector('b + span').textContent,
      })));
      assert.deepEqual(lines, [
        {word: 'Rewound 2 turns', facts: ''},
        {word: 'Rewound 1 turn', facts: ''},
        {word: 'Rewound', facts: ''},
        {word: 'History reloaded from the source', facts: '· 3 turns hidden · compacted'},
        {word: 'Resumed', facts: ''},
      ]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
