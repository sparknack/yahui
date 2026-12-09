// node --test apple/Packages/YahuiApp/Tests/viewer/diff.test.mjs
// Diff tabs (the Changes tab): unified by default, side by
// side when chosen and wide (remembered, never switched under the user),
// unchanged regions collapsed, F7 / ⇧F7 through the changes, J / K through
// the files, one-sided changes, images, binary / too large / submodule
// screens, conflicts, sides in chunks, a reload that keeps the reader's
// place, the ± tab beside the plain file tab, the phone layout.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openViewer, engines, lines} from './viewerkit.mjs';

const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=';
const base = lines(300, i => `fn f${i}() { ${i} }`);
// Two changes far apart (lines 20 and 250) and one added line.
const edited = base.split('\n').map((l, i) => i === 19 ? 'fn f19() { changed }' : i === 249 ? 'fn f249() { also changed }' : l).join('\n').replace('fn f100() { 100 }\n', 'fn f100() { 100 }\nfn added() {}\n');

const diffs = {
  'src/lib.rs': {old: base, new: edited, meta: {status: 'modified', section: 'unstaged', additions: 3, deletions: 2, oldLabel: 'Index', newLabel: 'Working tree'}},
  'src/new.rs': {old: null, new: 'pub fn new() {}\npub fn more() {}\n', meta: {status: 'untracked', section: 'untracked'}},
  'src/old.rs': {old: 'gone\nfor good\n', new: null, meta: {status: 'deleted', section: 'staged', additions: 0, deletions: 2}},
  'logo.png': {old: {state: 'image', size: 70, url: PNG}, new: {state: 'image', size: 72, url: PNG}, meta: {status: 'modified', binary: true}},
  'app.bin': {old: {state: 'binary', size: 5000}, new: {state: 'binary', size: 6000}, meta: {status: 'modified', binary: true}},
  'huge.log': {old: {state: 'tooLarge', size: 40e6}, new: {state: 'tooLarge', size: 41e6}, patch: true, meta: {status: 'modified'}},
  'vendor/lib': {old: {state: 'error', detail: 'not a regular file'}, new: {state: 'error'}, patch: true, submodule: {old: 'abc1234def', new: 'def5678abc'}, meta: {status: 'modified', submodule: true}},
  'conf.toml': {old: 'a = 1\n', new: 'x = 0\n<<<<<<< HEAD\na = 1\n=======\na = 2\n>>>>>>> topic\ny = 3\n', meta: {status: 'unmerged', section: 'conflicted'}},
};

for (const [engine, skip] of engines) {
  test(`${engine}: unified by default, collapsed regions, F7 through the changes, counts`, {skip}, async () => {
    const t = await openViewer({engine, diffs, width: 800});
    try {
      await t.openDiff({tabId: 'd1', path: 'src/lib.rs', section: 'unstaged', status: 'modified', preview: true});
      let d = await t.diffReady();
      assert.equal(d.shown, 'diff');
      assert.equal(d.diff.layout, 'unified', 'unified by default');
      assert.equal(d.diff.adds, 3); assert.equal(d.diff.dels, 2);
      assert.ok(d.diff.chunks >= 3, 'three changes: ' + d.diff.chunks);
      assert.ok(d.diff.collapsed >= 2, 'unchanged regions collapsed: ' + d.diff.collapsed);
      assert.match(await t.page.textContent('#dview .cm-collapsedLines'), /^Show \d+ unchanged lines$/);
      assert.match(await t.page.textContent('#s-diff'), /\+3\s+−2/);
      assert.equal(await t.page.isVisible('#dseg'), false, 'no side-by-side toggle while narrow');
      assert.equal(await t.page.isVisible('[data-tab="d1"] .gl'), true, 'the ± glyph');
      // F7 / ⇧F7: the next and previous change (the first is shown at open).
      const line0 = d.diff.line;
      assert.equal(line0, 20, 'opened at its first change');
      await t.page.focus('#dview .cm-content');
      await t.page.keyboard.press('F7');
      d = await t.dbg();
      assert.ok(d.diff.line > line0, `F7 moves on: ${line0} → ${d.diff.line}`);
      const l1 = d.diff.line;
      await t.page.keyboard.press('F7');
      d = await t.dbg();
      assert.ok(d.diff.line > l1, `F7 again: ${l1} → ${d.diff.line} (${d.diff.chunks} changes)`);
      await t.page.keyboard.press('Shift+F7');
      d = await t.dbg();
      assert.equal(d.diff.line, l1, '⇧F7 back');
      // A click on a collapsed region shows it.
      const before = (await t.dbg()).diff.collapsed;
      await t.page.click('#dview .cm-collapsedLines');
      assert.equal((await t.dbg()).diff.collapsed, before - 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: side by side when wide (remembered), not forced while narrow; maximised offers it`, {skip}, async () => {
    const t = await openViewer({engine, diffs, width: 1200});
    try {
      await t.openDiff({tabId: 'd1', path: 'src/lib.rs', section: 'unstaged', status: 'modified'});
      let d = await t.diffReady();
      assert.equal(d.diff.layout, 'unified', 'unified until chosen, even when wide');
      assert.equal(await t.page.isVisible('#dseg'), true, 'offered when wide');
      await t.page.click('#dseg [data-layout="split"]');
      d = await t.dbg();
      assert.equal(d.diff.layout, 'split');
      assert.equal(await t.page.locator('#dview .cm-mergeView .cm-editor').count(), 2);
      assert.deepEqual((await t.posted('prefs')).map(m => m.diffLayout), ['split'], 'the choice goes to the host');
      // Narrow: unified (no room), the choice kept; wide again: side by side again.
      await t.page.setViewportSize({width: 700, height: 600});
      await t.page.waitForFunction(() => JSON.parse(yahuiViewer.debug()).diff.layout === 'unified');
      assert.equal(await t.page.isVisible('#dseg'), false);
      await t.page.evaluate(() => yahuiViewer.setMaximized(true));
      d = await t.dbg();
      assert.equal(d.diff.layout, 'split', 'maximised: room for it');
      assert.equal(d.diffLayout, 'split');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: added, deleted, image, binary, too large, submodule, conflict`, {skip}, async () => {
    const t = await openViewer({engine, diffs, width: 900});
    try {
      await t.openDiff({tabId: 'a', path: 'src/new.rs', section: 'untracked', status: 'untracked'});
      let d = await t.diffReady();
      assert.equal(d.diff.old, 'absent');
      assert.equal(d.diff.adds, 2, 'all additions (counted from the change)');
      assert.equal(d.diff.dels, 0);
      assert.match(await t.page.textContent('#dhead'), /Untracked/);

      await t.openDiff({tabId: 'b', path: 'src/old.rs', section: 'staged', status: 'deleted'});
      d = await t.diffReady();
      assert.equal(d.diff.new, 'absent');
      assert.ok(d.diff.deletedLines >= 1, 'the old text shown as deleted');
      assert.match(await t.page.textContent('#dhead'), /Deleted/);
      assert.equal(await t.page.isVisible('#dopen'), false, 'no Open File for a deleted file');

      await t.openDiff({tabId: 'c', path: 'logo.png', section: 'unstaged', status: 'modified'});
      d = await t.diffReady();
      assert.equal(d.diff.shown, 'image');
      assert.equal(d.diff.images, 2, 'before and after');

      await t.openDiff({tabId: 'e', path: 'app.bin', section: 'unstaged', status: 'modified'});
      d = await t.diffReady();
      assert.equal(d.screen, 'dBinary');
      assert.match(await t.page.textContent('#screen'), /Binary file changed.*4\.9 KB → 5\.9 KB/s);

      await t.openDiff({tabId: 'f', path: 'huge.log', section: 'unstaged', status: 'modified'});
      d = await t.diffReady();
      assert.equal(d.screen, 'dTooLarge');
      await t.page.click('#screen [data-act="copyPatch"]');
      assert.equal((await t.posted('copyPatch')).length, 1, 'Copy Patch asks the host');

      await t.openDiff({tabId: 'g', path: 'vendor/lib', section: 'unstaged', status: 'modified'});
      d = await t.diffReady();
      assert.equal(d.screen, 'dSubmodule');
      assert.match(await t.page.textContent('#screen'), /Submodule changed.*abc1234 → def5678/s);

      await t.openDiff({tabId: 'h', path: 'conf.toml', section: 'conflicted', status: 'unmerged'});
      d = await t.diffReady();
      assert.equal(d.diff.shown, 'conflict');
      assert.equal(d.diff.conflictMarkers, 3, 'the markers highlighted');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: sides in chunks; J/K ask for the next file; Open File at the line; a change reloads quietly unless read`, {skip}, async () => {
    const t = await openViewer({engine, diffs, width: 900});
    try {
      await t.page.evaluate(() => { window.__host.chunk = 1000; });
      await t.open({tabId: 'p', path: 'src/lib.rs', preview: false});
      await t.openDiff({tabId: 'd1', path: 'src/lib.rs', section: 'unstaged', status: 'modified', preview: false});
      let d = await t.diffReady();
      assert.deepEqual(d.diff.chars, [base.length, edited.length], 'both sides whole from many chunks');
      assert.deepEqual(d.tabs.map(x => x.id), ['p', 'd1'], 'the file tab and the diff tab of the same path, both open');
      await t.page.click('#dview .cm-content');
      await t.page.keyboard.press('j');
      await t.page.keyboard.press('Alt+ArrowUp');
      assert.deepEqual((await t.posted('nextFile')).map(m => m.delta), [1, -1]);
      await t.page.keyboard.press('F7');
      const line = (await t.dbg()).diff.line;
      await t.page.click('#dopen');
      const o = (await t.posted('openFileAt')).pop();
      assert.equal(o.path, 'src/lib.rs'); assert.equal(o.line, line);
      // Not read yet (a fresh tab): a change reloads it in place, no banner.
      await t.openDiff({tabId: 'd2', path: 'src/new.rs', section: 'untracked', status: 'untracked'});
      await t.diffReady();
      await t.page.evaluate(() => { window.__host.diffs['src/new.rs'].new += 'pub fn third() {}\n'; yahuiViewer.fileChanged({tabId: 'd2'}); });
      await t.page.waitForFunction(() => JSON.parse(yahuiViewer.debug()).diff.adds === 3);
      d = await t.dbg();
      assert.equal(d.tabs.find(x => x.id === 'd2').banner, null, 'reloaded quietly');
      // Read (scrolled, clicked): a banner instead; Reload takes it in, the place kept.
      await t.page.click('#dview .cm-content');
      await t.page.evaluate(() => { window.__host.diffs['src/new.rs'].new += 'pub fn fourth() {}\n'; yahuiViewer.fileChanged({tabId: 'd2'}); });
      await t.page.waitForFunction(() => JSON.parse(yahuiViewer.debug()).tabs.find(x => x.id === 'd2').banner === 'changed');
      assert.equal((await t.dbg()).diff.adds, 3, 'still what was read');
      await t.page.click('#banner [data-act="reload"]');
      await t.page.waitForFunction(() => JSON.parse(yahuiViewer.debug()).diff.adds === 4);
      // The tabs (with their diff) come back after a relaunch.
      const snap = JSON.parse(await t.page.evaluate(() => yahuiViewer.snapshot()));
      assert.equal(snap.tabs.find(x => x.tabId === 'd1').diff.section, 'unstaged');
      await t.page.evaluate(s => yahuiViewer.setTabs(s), snap);
      d = await t.diffReady();
      assert.ok(d.tabs.some(x => x.id === 'd1'));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a large file edited far apart shows just those edits (a line diff), each narrowed to what changed`, {skip}, async () => {
    // ~250 KB of distinct lines; the edits 5,900 lines apart. CodeMirror's character diff gave up
    // here: one change of every line between them, removed and added, all drawn.
    const big = lines(6000, i => `const v${i} = compute(${(i * 7919) % 10007}, "k${i}");`);
    const L = big.split('\n');
    L[20] = L[20].replace('compute', 'computeNew');
    L[600] = L[600].replace('const', 'let').replace('"k600"', '"key600"');   // two edits in one line
    for (const i of [1200, 2400, 3600, 4800]) L[i] += ' // edited';
    L.splice(3000, 1);                                 // a line removed
    L.splice(5900, 0, 'inserted();', 'inserted2();');  // two lines added
    // Random edits too: every unchanged stretch must be the same text on both sides.
    let seed = 7; const rnd = n => (seed = (seed * 48271) % 2147483647) % n;
    const R = big.split('\n');
    for (let k = 0; k < 300; k++) { const i = rnd(R.length - 1), op = rnd(3); if (op === 0) R.splice(i, 1); else if (op === 1) R.splice(i, 0, 'new ' + k); else R[i] += ' // ' + k; }
    // Few distinct lines (no line found once on each side): the whole file through Myers.
    const dup = lines(12000, i => i % 3 ? '}' : '  x();'), D = dup.split('\n');
    for (let k = 0; k < 40; k++) D[k * 290 + 5] = '  y();';
    const t = await openViewer({engine, diffs: {'big.js': {old: big, new: L.join('\n')}, 'rnd.js': {old: big, new: R.join('\n')}, 'dup.js': {old: dup, new: D.join('\n')}}, width: 900});
    try {
      await t.openDiff({tabId: 'b', path: 'big.js', section: 'unstaged', status: 'modified'});
      const d = await t.diffReady();
      assert.equal(d.diff.chunks, 8, 'eight changes');
      assert.equal(d.diff.adds, 8, 'six changed and two added lines');
      assert.equal(d.diff.dels, 7, 'six changed and one removed line');
      const marks = await t.page.evaluate(() => {
        const v = CM.EditorView.findFromDOM(document.querySelector('#dview .cm-editor')), at = v.state.doc.line(601).from;
        const c = CM.getChunks(v.state).chunks.find(x => x.fromB === at);
        return c && c.changes.map(x => v.state.sliceDoc(at + x.fromB, at + x.toB));
      });
      assert.deepEqual(marks, ['let', 'ey'], 'each edit of the line marked on its own: ' + JSON.stringify(marks));
      assert.ok(d.diff.deletedLines < 20, 'only the removed lines in view are drawn: ' + d.diff.deletedLines);
      assert.equal(await t.page.textContent('#dview .cm-changedText'), 'New', 'the change narrowed to its characters');
      const check = path => t.page.evaluate(path => {
        const v = CM.EditorView.findFromDOM(document.querySelector('#dview .cm-editor')), c = CM.getChunks(v.state);
        const a = window.__host.diffs[path].old, b = v.state.doc.toString();
        let pa = 0, pb = 0, bad = 0;
        for (const x of c.chunks) { if (a.slice(pa, x.fromA) !== b.slice(pb, x.fromB)) bad++; pa = x.toA; pb = x.toB; }
        if (a.slice(pa) !== b.slice(pb)) bad++;
        return {bad, chunks: c.chunks.length, changed: c.chunks.reduce((n, x) => n + x.toA - x.fromA + x.toB - x.fromB, 0)};
      }, path);
      await t.openDiff({tabId: 'r', path: 'rnd.js', section: 'unstaged', status: 'modified'});
      await t.diffReady();
      let r = await check('rnd.js');
      assert.equal(r.bad, 0, 'the text between changes is the same on both sides');
      assert.ok(r.chunks > 200 && r.chunks <= 300 && r.changed < 300 * 60, 'about one change per edit, each about a line: ' + JSON.stringify(r));
      await t.openDiff({tabId: 'u', path: 'dup.js', section: 'unstaged', status: 'modified'});
      await t.diffReady();
      r = await check('dup.js');
      assert.equal(r.bad, 0);
      assert.ok(r.chunks === 40 && r.changed < 40 * 20, 'one change per edited line: ' + JSON.stringify(r));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the phone: unified only, no toggle`, {skip}, async () => {
    const t = await openViewer({engine, diffs, width: 390, height: 700, touch: true, init: {theme: 'dark', platform: 'phone', fontSize: 13, diffLayout: 'split'}});
    try {
      await t.openDiff({tabId: 'd1', path: 'src/lib.rs', section: 'unstaged', status: 'modified'});
      const d = await t.diffReady();
      assert.equal(d.diff.layout, 'unified');
      assert.equal(await t.page.isVisible('#dseg'), false);
      assert.equal(await t.page.isVisible('#tabs'), false);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
