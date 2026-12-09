// node --test apple/Packages/YahuiApp/Tests/viewer/perf.test.mjs
// Guards for the viewer's speed that do not depend on the machine: counts of
// work, not milliseconds (the timings are in perf/bench.mjs). A large diff stays
// virtualised and its line diff is computed once per read; a file's chunks do
// not each read the layout.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openViewer, engines, lines} from './viewerkit.mjs';

// ~5,000 distinct lines (~230 KB), an edit every 50 lines.
const old = lines(5000, i => `const v${i} = compute(${(i * 7919) % 10007}, "k${i}");`);
const edit = (s, d) => s.split('\n').map((l, i) => i % 50 === d ? l + ' // edited' : l).join('\n');
const diffs = {
  'a.js': {old, new: edit(old, 10), meta: {status: 'modified', section: 'unstaged'}},
  'b.js': {old, new: edit(old, 30), meta: {status: 'modified', section: 'branch'}},
};

for (const [engine, skip] of engines) {
  test(`${engine}: a 5,000-line diff draws only what is in view; switching tabs does not diff again`, {skip}, async () => {
    const t = await openViewer({engine, diffs, height: 700});
    try {
      await t.openDiff({tabId: 'a', path: 'a.js', section: 'unstaged', status: 'modified'});
      let d = await t.diffReady();
      assert.equal(d.diff.chunks, 100, 'an edit every 50 lines');
      const nodes = await t.page.evaluate(() => document.querySelectorAll('#dview *').length);
      assert.ok(nodes < 2000, `virtualised: ${nodes} elements in the diff (a whole-file change drew ~7,000)`);
      await t.openDiff({tabId: 'b', path: 'b.js', section: 'branch', status: 'modified'});
      await t.diffReady();
      for (let i = 0; i < 6; i++) { await t.page.evaluate(id => yahuiViewer.activateTab(id), i % 2 ? 'b' : 'a'); await t.diffReady(); }
      d = await t.dbg();
      assert.equal(d.stats.diffs, 2, 'one line diff per read, whatever the switches: ' + d.stats.diffs);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: every bundled language (started when first used) parses; Markdown fences too`, {skip}, async () => {
    const t = await openViewer({engine});
    try {
      const r = await t.page.evaluate(() => {
        const out = {};
        for (const id of Object.keys(CM.languages)) {
          const st = CM.EditorState.create({doc: 'x = "a" # 1 // 2\nfn f() { return 3; }\n', extensions: [CM.languages[id]()]});
          const tree = CM.ensureSyntaxTree(st, st.doc.length, 5000);
          out[id] = !!tree && tree.length === st.doc.length;
        }
        return out;
      });
      assert.ok(Object.keys(r).length >= 30, 'the bundled languages: ' + Object.keys(r).join(' '));
      assert.deepEqual(Object.entries(r).filter(([, ok]) => !ok), [], 'every language parses');
      // Markdown's fenced code in another language (started from inside the Markdown parser).
      await t.page.evaluate(() => { window.__host.files['a.md'] = {text: '# T\n\n```rust\nfn main() {}\n```\n'}; yahuiViewer.openFile({tabId: 'm', path: 'a.md'}); });
      await t.loaded();
      await t.page.waitForFunction(() => yahuiViewer.view.contentDOM.querySelector('.tok-keyword'));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a file's chunks do not each read the layout`, {skip}, async () => {
    const t = await openViewer({engine, files: {'big.txt': {text: lines(60000)}}});
    try {
      await t.page.evaluate(() => {
        window.__host.chunk = 64 * 1024;
        // Layout reads made while a chunk is handled (each one a forced style and layout).
        window.__inChunk = false; window.__reads = 0;
        for (const k of ['scrollWidth', 'clientWidth', 'offsetLeft', 'offsetWidth']) {
          const d = Object.getOwnPropertyDescriptor(Element.prototype, k) || Object.getOwnPropertyDescriptor(HTMLElement.prototype, k);
          Object.defineProperty(d.get && Element.prototype.hasOwnProperty(k) ? Element.prototype : HTMLElement.prototype, k, {configurable: true, get() { if (window.__inChunk) window.__reads++; return d.get.call(this); }});
        }
        const chunk = yahuiViewer.fileChunk;
        yahuiViewer.fileChunk = c => { window.__inChunk = true; try { chunk(c); } finally { window.__inChunk = false; } };
      });
      await t.open({tabId: 'b', path: 'big.txt'});
      const d = await t.loaded();
      const reads = await t.page.evaluate(() => window.__reads);
      assert.ok(d.stats.chunks > 20, 'many chunks: ' + d.stats.chunks);
      assert.equal(reads, 0, `no layout read while a chunk is handled (the status path is fitted once a frame): ${reads} reads in ${d.stats.chunks} chunks`);
    } finally { await t.browser.close(); }
  });
}
