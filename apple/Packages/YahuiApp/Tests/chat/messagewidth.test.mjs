// node --test apple/Packages/YahuiApp/Tests/chat/messagewidth.test.mjs
// Settings › Chat › Message width (meta.messageWidth): four presets set the
// message column's maximum width, gutters included: narrow 760, standard 948
// (the default, the width before the setting), wide 1240, full (the pane's
// width). The composer's column follows. CONSTRUCTED data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const BASE = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''};
const text = s => [{type: 'text', body: {text: s}}];

function conversation() {
  const at = (id, p, x) => Object.assign({id, turn_id: 'T1', position: String(p * 256), revision: '1', created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    items: [
      at('u1', 1, {kind: 'user_message', blocks: text('Explain the layout.')}),
      at('a1', 2, {kind: 'assistant_message', phase: 'answer', final: true, blocks: text('The column is centred in the pane. '.repeat(40))}),
    ],
    turns: [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
  };
}

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the message width setting sets the column's width`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 1600, height: 800});
    try {
      await load(t.page, conversation());
      await t.frame();
      const widths = () => t.page.evaluate(() => {
        const col = document.querySelector('.col').getBoundingClientRect();
        const dock = document.querySelector('.pdock-col').getBoundingClientRect();
        const sc = document.querySelector('.scroller');
        return {col: Math.round(col.width), dock: Math.round(dock.width), pane: sc.clientWidth,
          answer: Math.round(document.querySelector('.ans').getBoundingClientRect().width)};
      });
      const set = async w => { await t.page.evaluate(m => yahuiChat.setMeta(m), Object.assign({}, BASE, w ? {messageWidth: w} : {})); await t.frame(); return widths(); };

      const def = await widths();
      assert.equal(def.col, 948, 'standard by default');
      assert.equal((await set('standard')).col, 948);
      const narrow = await set('narrow');
      assert.equal(narrow.col, 760);
      assert.ok(narrow.answer < def.answer, `the message is narrower: ${narrow.answer} < ${def.answer}`);
      const wide = await set('wide');
      assert.equal(wide.col, 1240);
      assert.ok(wide.answer > def.answer, `the message is wider: ${wide.answer} > ${def.answer}`);
      const full = await set('full');
      assert.equal(full.col, full.pane, 'full: the pane\'s width');
      // The composer's column follows the setting.
      for (const w of [narrow, wide]) assert.ok(Math.abs(w.dock - w.col) <= 1, JSON.stringify(w));
      // A preset this page does not know: the default.
      assert.equal((await set('huge')).col, 948);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
