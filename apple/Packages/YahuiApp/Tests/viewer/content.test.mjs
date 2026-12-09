// node --test apple/Packages/YahuiApp/Tests/viewer/content.test.mjs
// Content arrives in chunks: the first is shown at once, the rest appended
// without drawing the page again, the reading position kept; open at a line
// or a range (centred, flashed); a 5 MB file stays fast; restore a snapshot.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openViewer, engines, lines} from './viewerkit.mjs';

for (const [engine, skip] of engines) {
  test(`${engine}: chunks: first shown at once, appended in place, progress, position kept`, {skip}, async () => {
    const text = lines(4000);
    const t = await openViewer({engine, files: {'big.txt': {text, slow: 60}}});
    try {
      await t.page.evaluate(() => { window.__host.chunk = 16 * 1024; });
      await t.open({tabId: 't1', path: 'big.txt', rootLabel: 'repo', preview: true});
      await t.page.waitForFunction(() => JSON.parse(yahuiViewer.debug()).doc);
      let d = await t.dbg();
      const tab = d.tabs[0];
      assert.equal(d.shown, 'text');
      assert.ok(!tab.done && d.doc.length < text.length, 'shown before the whole file arrived');
      assert.match(await t.page.textContent('#s-load'), /Loading \d+%/);
      assert.equal(await t.page.isVisible('#progress'), true);
      // The reader scrolls while the rest comes in: the position stays.
      await t.page.evaluate(() => { yahuiViewer.view.scrollDOM.scrollTop = 600; });
      await t.frame();
      const top = (await t.dbg()).top;
      d = await t.loaded();
      assert.equal(d.doc.length, text.length, 'every chunk appended');
      assert.deepEqual(d.top, top, 'scroll position kept while appending');
      assert.equal(d.stats.renders, 1, 'the page drawn once; chunks only append');
      assert.equal(d.stats.dropped, 0);
      assert.equal(await t.page.isVisible('#progress'), false);
      const reqs = await t.posted('requestRead');
      assert.equal(reqs.length, 1);
      assert.deepEqual(Object.keys(reqs[0]).sort(), ['maxBytes', 'path', 'readId', 'tabId', 'type']);
      assert.deepEqual(t.errors, []); assert.deepEqual(t.remote, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: CR LF split across chunks, stale and out-of-order chunks dropped`, {skip}, async () => {
    const t = await openViewer({engine});
    try {
      await t.page.evaluate(() => { window.__host.auto = false; });
      await t.open({tabId: 'x', path: 'crlf.txt', preview: false});
      const r = (await t.posted('requestRead'))[0];
      await t.page.evaluate(r => {
        const V = yahuiViewer;
        V.fileMeta({tabId: 'x', readId: r.readId, size: 12, kind: 'text'});
        V.fileChunk({tabId: 'x', readId: r.readId, offset: 0, text: 'ab\r', done: false});
        V.fileChunk({tabId: 'x', readId: 'old', offset: 3, text: 'ZZZ', done: false}); // another read
        V.fileChunk({tabId: 'x', readId: r.readId, offset: 9, text: 'QQ', done: false}); // a gap
        V.fileChunk({tabId: 'x', readId: r.readId, offset: 3, text: '\ncd\r\nef\n', done: true});
      }, r);
      const d = await t.dbg();
      assert.equal(d.doc.lines, 4, 'ab / cd / ef / (end): CR LF is one break');
      assert.equal(d.stats.dropped, 2);
      assert.equal(await t.page.evaluate(() => yahuiViewer.view.state.doc.toString()), 'ab\ncd\nef\n');
    } finally { await t.browser.close(); }
  });

  test(`${engine}: offsets are UTF-8 bytes: ASCII and multi-byte chunks (é, 中, 😀) all taken`, {skip}, async () => {
    const text = lines(3000, i => i % 200 === 0 ? `línea ${i} 中文 😀` : `line ${i} plain`);
    const t = await openViewer({engine, files: {'u.txt': {text}}});
    try {
      await t.page.evaluate(() => { window.__host.chunk = 1000; });   // some chunks ASCII only, some not
      await t.open({tabId: 'u', path: 'u.txt'});
      const d = await t.loaded();
      assert.equal(d.stats.dropped, 0, 'every offset matched');
      assert.ok(d.stats.chunks > 40, 'in many chunks: ' + d.stats.chunks);
      assert.equal(await t.page.evaluate(() => yahuiViewer.view.state.doc.toString()), text);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: open at a line, a range, and again in the same tab`, {skip}, async () => {
    const t = await openViewer({engine, files: {'a.py': {text: lines(1000, i => `x_${i + 1} = ${i + 1}`)}}});
    try {
      await t.open({tabId: 'p', path: 'a.py', preview: true, line: 500, column: 3});
      let d = await t.loaded();
      const line = await t.page.evaluate(() => { const v = yahuiViewer.view, s = v.state; return s.doc.lineAt(s.selection.main.head).number; });
      assert.equal(line, 500);
      assert.equal(d.selection.head - (await t.page.evaluate(() => yahuiViewer.view.state.doc.line(500).from)), 2, 'column 3');
      assert.equal(d.flash, 1, 'the line flashes');
      // Centred: the line's box is in the middle third of the editor.
      const pos = await t.page.evaluate(() => { const v = yahuiViewer.view, b = v.lineBlockAt(v.state.doc.line(500).from), r = v.scrollDOM.getBoundingClientRect(); return (b.top + v.documentTop - r.top) / r.height; });
      assert.ok(pos > 0.3 && pos < 0.7, 'centred: ' + pos);
      assert.equal(d.language, 'python');
      await t.page.waitForTimeout(1800);
      assert.equal((await t.dbg()).flash, 1, 'the line stays marked');
      // A range, in the tab already open (no second tab, no second read).
      await t.open({tabId: 'other', path: 'a.py', preview: true, line: 20, endLine: 22});
      d = await t.dbg();
      assert.equal(d.tabs.length, 1); assert.equal(d.active, 'p');
      assert.equal((await t.posted('requestRead')).length, 1);
      assert.equal(d.flash, 3, 'three lines flash');
      const sel = await t.page.evaluate(() => { const s = yahuiViewer.view.state, r = s.selection.main; return [s.doc.lineAt(r.from).number, s.doc.lineAt(r.to).number, r.from === s.doc.line(20).from, r.to === s.doc.line(22).to]; });
      assert.deepEqual(sel, [20, 22, true, true]);
      assert.match(await t.page.textContent('#s-pos'), /Ln 22, Col \d+ \(\d+ selected\)/);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a range opened from a link stays marked through time, clicks, keys, scrolling and a reload, until another range or file`, {skip}, async () => {
    const t = await openViewer({engine, files: {'a.py': {text: lines(400, i => `x_${i + 1} = ${i + 1}`)}, 'b.py': {text: lines(50)}}});
    try {
      await t.open({tabId: 'a', path: 'a.py', line: 100, endLine: 104});
      await t.loaded();
      // Which lines carry the mark (their numbers), drawn or not.
      const marked = () => t.page.evaluate(() => { const v = yahuiViewer.view; return [...v.contentDOM.querySelectorAll('.cm-line.cm-flash')].map(el => v.state.doc.lineAt(v.posAtDOM(el)).number); });
      // ...and drawn: the line's own background is the mark (not faded to transparent).
      const fill = () => t.page.evaluate(() => { const el = yahuiViewer.view.contentDOM.querySelector('.cm-line.cm-flash'); return el ? getComputedStyle(el).backgroundColor : null; });
      const range = [100, 101, 102, 103, 104];
      await t.page.waitForTimeout(2000);
      assert.deepEqual(await marked(), range, 'after a moment');
      assert.notEqual(await fill(), 'rgba(0, 0, 0, 0)', 'still drawn after a moment');
      // A click in the text and cursor moves (a new selection).
      const box = await t.page.locator('.cm-line.cm-flash').nth(2).boundingBox();
      await t.page.mouse.click(box.x + 20, box.y + box.height / 2);
      await t.page.keyboard.press('ArrowDown'); await t.page.keyboard.press('Shift+ArrowDown');
      await t.frame();
      assert.deepEqual(await marked(), range, 'after a click and cursor moves');
      // Scrolled away and back.
      await t.page.evaluate(() => { yahuiViewer.view.scrollDOM.scrollTop = 0; }); await t.frame();
      await t.page.evaluate(() => { const v = yahuiViewer.view; v.dispatch({effects: v.constructor.scrollIntoView(v.state.doc.line(100).from, {y: 'center'})}); });
      await t.frame(); await t.frame();
      assert.deepEqual(await marked(), range, 'after scrolling away and back');
      // The file changed and was read again.
      await t.page.evaluate(() => { window.__host.files['a.py'].text += 'tail = 1\n'; yahuiViewer.fileChanged({tabId: 'a'}); yahuiViewer.command('reload'); });
      await t.page.waitForFunction(() => yahuiViewer.view.state.doc.toString().includes('tail = 1'));
      await t.frame();
      assert.deepEqual(await marked(), range, 'after a reload of the content');
      // Another range: only it.
      await t.open({tabId: 'a', path: 'a.py', line: 110, endLine: 111});
      await t.frame();
      assert.deepEqual(await marked(), [110, 111], 'another range replaces it');
      // Another file, then back: nothing marked in the first any more.
      await t.open({tabId: 'b', path: 'b.py'});
      await t.loaded();
      await t.page.evaluate(() => yahuiViewer.activateTab('a')); await t.frame();
      assert.deepEqual(await marked(), [], 'another file opened: the mark is gone');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a 5 MB file: chunks append in milliseconds, only the visible lines are drawn`, {skip}, async () => {
    const text = lines(80000, i => `${i + 1}\tsome log line with words and numbers ${i * 7} ` + 'abc '.repeat(i % 12));
    const t = await openViewer({engine, files: {'big.log': {text}}});
    try {
      await t.page.evaluate(() => { window.__host.chunk = 256 * 1024; });
      const t0 = Date.now();
      await t.open({tabId: 'b', path: 'big.log', preview: true});
      const d = await t.loaded();
      const ms = Date.now() - t0;
      assert.ok(text.length > 5e6, 'over 5 MB');
      assert.equal(d.doc.length, text.length);
      assert.ok(d.stats.chunks >= 20, 'in chunks: ' + d.stats.chunks);
      assert.equal(d.stats.renders, 1, 'no full redraw per chunk');
      assert.ok(d.renderedLines < 400, 'virtualised: ' + d.renderedLines + ' lines in the DOM');
      assert.ok(d.stats.chunkMsMax < 250, 'slowest chunk ' + d.stats.chunkMsMax + ' ms');
      assert.ok(ms < 15000, 'loaded in ' + ms + ' ms');
      // Jump to the end and back: still a few lines in the DOM, quickly.
      const jump = await t.page.evaluate(async () => {
        const t0 = performance.now();
        yahuiViewer.openFile({tabId: 'b', path: 'big.log', line: 79990});
        await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
        return performance.now() - t0;
      });
      assert.ok(jump < 1000, 'jump ' + jump + ' ms');
      const e = await t.dbg();
      assert.ok(e.top.line > 79900, 'at the end: ' + e.top.line);
      assert.ok(e.renderedLines < 400);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: restore a snapshot: tabs and view state, only the active tab read`, {skip}, async () => {
    const files = {'one.rs': {text: lines(600)}, 'two.md': {text: '# Two\n\nText.\n'}};
    const t = await openViewer({engine, files});
    try {
      await t.page.evaluate(() => yahuiViewer.setTabs({active: 'k1', tabs: [
        {tabId: 'k1', path: 'one.rs', rootLabel: 'r', preview: false, view: {scroll: {line: 300, offset: 0}, selection: {anchor: 50, head: 60}, wrap: true, mode: 'source'}},
        {tabId: 'k2', path: 'two.md', rootLabel: 'r', preview: true, view: {mode: 'preview'}},
      ]}));
      let d = await t.loaded();
      assert.deepEqual(d.tabs.map(x => x.id), ['k1', 'k2']);
      assert.equal((await t.posted('requestRead')).length, 1, 'only the active tab is read');
      assert.equal(d.top.line, 300);
      assert.deepEqual(d.selection, {anchor: 50, head: 60});
      assert.equal(d.tabs[0].wrap, true);
      await t.page.click('[data-tab="k2"]');
      d = await t.loaded();
      assert.equal(d.shown, 'markdown', 'its preview mode restored');
      assert.equal((await t.posted('requestRead')).length, 2);
      // Back: the first tab's state was kept in the page (no new read).
      await t.page.click('[data-tab="k1"]');
      d = await t.dbg();
      assert.equal(d.top.line, 300);
      assert.equal((await t.posted('requestRead')).length, 2);
      const snap = JSON.parse(await t.page.evaluate(() => yahuiViewer.snapshot()));
      assert.equal(snap.active, 'k1');
      assert.equal(snap.tabs[0].view.scroll.line, 300);
      assert.equal(snap.tabs[1].view.mode, 'preview');
      const last = (await t.posted('tabsChanged')).pop();
      assert.equal(last.active, 'k1');
      assert.deepEqual(last.tabs.map(x => x.tabId), ['k1', 'k2']);
    } finally { await t.browser.close(); }
  });
}
