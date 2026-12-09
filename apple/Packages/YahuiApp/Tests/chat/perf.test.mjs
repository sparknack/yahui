// node --test apple/Packages/YahuiApp/Tests/chat/perf.test.mjs
// The chat page's performance guard (the numbers: perf/bench.mjs). Counts, not
// milliseconds, so it holds on a loaded machine: in a long conversation one change (a streaming
// answer growing, the live state alone) projects, draws and lays out O(1) rows, not O(n); the DOM
// holds only the rows near the view. Pages fed the way the host feeds them: the whole header with
// every change (ChatWebView.push), the changed items.
// Runs in Chromium, and in WebKit when Playwright's WebKit is installed (pagekit `skipWebKit`).
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, skip, skipWebKit} from './pagekit.mjs';
import {conversation, header, markdown, META} from './perf/data.mjs';

const work = async t => (await t.dbg()).stats.work;
const delta = (a, b) => ({projected: b.projected - a.projected, drawn: b.drawn - a.drawn, laid: b.laid - a.laid});

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: one change in a long conversation touches O(1) rows`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 800, height: 700});
    try {
      const c = conversation(4000, {running: true});
      const live = {activity: {state: 'working'}, requests: [], queue: [], tasks: []};
      const head = header(c, {live});
      await t.page.evaluate(({meta, head, items}) => { yahuiChat.setMeta(meta); yahuiChat.reset({}); yahuiChat.apply({header: head, upserts: items}); }, {meta: META, head, items: c.items});
      for (let i = 0; i < 4; i++) await t.frame();
      const d = await t.dbg();
      assert.ok(d.rows > 2000, `${d.rows} rows`);
      assert.ok(d.rendered < 60, `only the rows near the view are in the DOM: ${d.rendered}`);
      assert.equal(t.errors.length, 0, t.errors.join('\n'));

      // The answer streams: each update is the whole header again and the one item.
      const last = c.items[c.items.length - 1], text = markdown(7, 4000);
      for (let k = 0; k < 6; k++) {
        const w0 = await work(t);
        const it = Object.assign({}, last, {revision: String(10 + k), blocks: [{type: 'text', body: {text: text.slice(0, 300 + k * 200)}}]});
        await t.page.evaluate(({head, it}) => yahuiChat.apply({header: head, upserts: [it]}), {head, it});
        await t.frame();
        const w = delta(w0, await work(t));
        assert.ok(w.projected <= 2 && w.drawn <= 3 && w.laid <= 20, `a streaming update touched ${JSON.stringify(w)} of ${d.rows} rows`);
      }
      // The live state alone changes (the activity's words, the queue).
      for (let k = 0; k < 4; k++) {
        const w0 = await work(t);
        const h = Object.assign({}, head, {live: Object.assign({}, live, {activity: {state: 'working', label: 'Bash step ' + k}, queue: k % 2 ? [{text: {text: 'next'}, delivery: 'queued'}] : []})});
        await t.page.evaluate(h => yahuiChat.apply({header: h, upserts: []}), h);
        await t.frame();
        const w = delta(w0, await work(t));
        assert.ok(w.projected <= 2 && w.drawn <= 3 && w.laid <= 20, `a live update touched ${JSON.stringify(w)} of ${d.rows} rows`);
      }
      assert.equal(t.errors.length, 0, t.errors.join('\n'));
    } finally { await t.browser.close(); }
  });
}
