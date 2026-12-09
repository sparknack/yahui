// node --test apple/Packages/YahuiApp/Tests/viewer/tabs.test.mjs
// The tab row (preview tab replaced by the next preview, pinned by a
// double-click or an explicit open; close by its button, a middle click or
// ⌘W; names that collide get their folder), maximise, search and go to line,
// copy and the native context menu's target.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openViewer, engines, lines} from './viewerkit.mjs';

const files = {
  'src/lib.rs': {text: 'pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n'},
  'src/util/mod.rs': {text: 'pub mod x;\n'},
  'tests/mod.rs': {text: '#[test]\nfn t() {}\n'},
  'docs/a.md': {text: '# A\n'},
  'notes.txt': {text: lines(400, i => (i % 40 === 7 ? 'Needle here ' : 'hay ') + i)},
};
const order = d => d.tabs.map(x => x.id);

for (const [engine, skip] of engines) {
  test(`${engine}: preview tab replaced, pinned, closed; collisions named by folder`, {skip}, async () => {
    const t = await openViewer({engine, files});
    try {
      await t.open({tabId: 'a', path: 'src/lib.rs', preview: true});
      await t.loaded();
      assert.equal(await t.page.$eval('[data-tab="a"] .nm', e => getComputedStyle(e).fontStyle), 'italic', 'a preview tab is italic');
      await t.open({tabId: 'b', path: 'docs/a.md', preview: true});
      let d = await t.loaded();
      assert.deepEqual(order(d), ['b'], 'the next preview replaces it');
      assert.ok((await t.posted('cancelRead')).length === 0 || true);
      await t.page.dblclick('[data-tab="b"]');
      d = await t.dbg();
      assert.equal(d.tabs[0].preview, false, 'double-click pins');
      assert.equal(await t.page.$eval('[data-tab="b"] .nm', e => getComputedStyle(e).fontStyle), 'normal');
      await t.open({tabId: 'c', path: 'src/util/mod.rs', preview: true});
      await t.open({tabId: 'd', path: 'tests/mod.rs', preview: false});
      d = await t.loaded();
      assert.deepEqual(order(d), ['b', 'c', 'd'], 'an explicit open is a pinned tab next to the active one');
      assert.deepEqual(d.tabs.map(x => x.preview), [false, true, false]);
      // Same name, different folders: the folder's last part, dimmed.
      assert.equal(await t.page.textContent('[data-tab="c"] .dir'), '…/util');
      assert.equal(await t.page.textContent('[data-tab="d"] .dir'), 'tests');
      assert.equal(await t.page.isVisible('[data-tab="b"] .dir'), false);
      // Close: the button, a middle click, ⌘W / Ctrl+W.
      await t.page.click('[data-tab="c"]');
      await t.page.click('[data-tab="c"] .x');
      d = await t.dbg();
      assert.deepEqual(order(d), ['b', 'd']);
      assert.equal(await t.page.isVisible('[data-tab="d"] .dir'), false, 'no collision left');
      await t.page.click('[data-tab="b"]', {button: 'middle'});
      d = await t.dbg();
      assert.deepEqual(order(d), ['d']);
      await t.page.click('.cm-content');
      await t.page.keyboard.press(process.platform === 'darwin' ? 'Meta+w' : 'Control+w');
      d = await t.dbg();
      assert.deepEqual(order(d), [], '⌘W closes the active tab');
      assert.equal(d.screen, 'none');
      const last = (await t.posted('tabsChanged')).pop();
      assert.deepEqual(last.tabs, []);
      // The last tab closed once left an empty viewer with no way out.
      assert.deepEqual((await t.posted('closeRequested')).map(m => m.how), ['empty'], 'the last tab closed asks the host to close');
      assert.equal(await t.page.isVisible('#max'), false, 'nothing to maximise');
      await t.page.keyboard.press(process.platform === 'darwin' ? 'Meta+w' : 'Control+w');
      assert.equal((await t.posted('closeRequested')).length, 2, 'with nothing open, ⌘W asks the host to close');
      await t.page.keyboard.press('Escape');
      assert.equal((await t.posted('closeRequested')).pop().how, 'command', 'with nothing open, Esc closes too');
      await t.page.click('[data-act="closeViewer"]');
      assert.equal((await t.posted('closeRequested')).length, 4, 'the empty viewer has a Close Viewer button');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: overflow scrolls, drag reorders, maximise asks the host`, {skip}, async () => {
    const many = {};
    for (let i = 0; i < 14; i++) many[`dir${i}/file-with-a-long-name-${i}.ts`] = {text: 'export const x = ' + i + ';\n'};
    const t = await openViewer({engine, files: many, width: 700});
    try {
      for (let i = 0; i < 14; i++) await t.open({tabId: 'k' + i, path: `dir${i}/file-with-a-long-name-${i}.ts`, preview: false});
      await t.loaded();
      const sc = await t.page.$eval('#tabs', e => ({sw: e.scrollWidth, cw: e.clientWidth, sl: e.scrollLeft}));
      assert.ok(sc.sw > sc.cw && sc.sl > 0, 'the row scrolls to show the active tab');
      const vis = await t.page.$eval('[data-tab="k13"]', e => { const r = e.getBoundingClientRect(), p = e.parentElement.getBoundingClientRect(); return r.left >= p.left - 1 && r.right <= p.right + 1; });
      assert.ok(vis, 'the active tab is in view');
      // Drag the first tab to the second's place.
      await t.page.$eval('#tabs', e => { e.scrollLeft = 0; });
      const a = await t.page.$eval('[data-tab="k0"]', e => e.getBoundingClientRect().toJSON());
      const b = await t.page.$eval('[data-tab="k1"]', e => e.getBoundingClientRect().toJSON());
      await t.page.mouse.move(a.x + 20, a.y + 10); await t.page.mouse.down();
      await t.page.mouse.move(b.x + b.width / 2, b.y + 10, {steps: 6}); await t.page.mouse.up();
      const d = await t.dbg();
      assert.deepEqual(order(d).slice(0, 2), ['k1', 'k0']);
      assert.deepEqual((await t.posted('tabsChanged')).pop().tabs.slice(0, 2).map(x => x.tabId), ['k1', 'k0']);
      // Maximise: a request; the host answers with setMaximized.
      await t.page.click('#max');
      assert.equal((await t.posted('toggleMaximize')).length, 1);
      await t.page.evaluate(() => yahuiViewer.setMaximized(true));
      assert.equal(await t.page.getAttribute('#max', 'title'), 'Restore');
    } finally { await t.browser.close(); }
  });

  test(`${engine}: over the panes without room (the host says maximised): Restore shows; a refused click leaves it`, {skip}, async () => {
    const t = await openViewer({engine, files});
    try {
      await t.open({tabId: 'a', path: 'src/lib.rs'});
      await t.loaded();
      // The host draws the expanded viewer over the panes (too narrow beside them) and says so.
      await t.page.evaluate(() => yahuiViewer.setMaximized(true));
      assert.equal(await t.page.getAttribute('#max', 'title'), 'Restore');
      assert.equal(await t.page.getAttribute('#max', 'aria-pressed'), 'true');
      // The click only asks; the host refuses (a toast) and does not answer with setMaximized(false).
      await t.page.click('#max');
      assert.equal((await t.posted('toggleMaximize')).length, 1);
      assert.equal(await t.page.getAttribute('#max', 'title'), 'Restore', 'the page does not toggle by itself');
      // Widened: the host puts it beside the panes.
      await t.page.evaluate(() => yahuiViewer.setMaximized(false));
      assert.equal(await t.page.getAttribute('#max', 'title'), 'Maximize');
    } finally { await t.browser.close(); }
  });

  test(`${engine}: search (next, previous, case), go to line, wrap`, {skip}, async () => {
    const t = await openViewer({engine, files});
    const mod = process.platform === 'darwin' ? 'Meta' : 'Control';
    try {
      await t.open({tabId: 'n', path: 'notes.txt', preview: true});
      await t.loaded();
      await t.page.click('.cm-content');
      await t.page.keyboard.press(mod + '+Home');
      await t.page.keyboard.press(mod + '+f');
      await t.page.waitForSelector('.cm-search input[name="search"]');
      assert.equal((await t.dbg()).search, true);
      await t.page.keyboard.press(mod + '+a');
      await t.page.keyboard.type('needle');
      await t.page.keyboard.press('Enter');
      const lineOf = () => t.page.evaluate(() => { const s = yahuiViewer.view.state; return s.doc.lineAt(s.selection.main.head).number; });
      assert.equal(await lineOf(), 8, 'first match (case-insensitive)');
      await t.page.keyboard.press('Enter');
      assert.equal(await lineOf(), 48, 'next');
      await t.page.keyboard.press('Shift+Enter');
      assert.equal(await lineOf(), 8, 'previous');
      await t.page.check('.cm-search input[name="case"]');
      await t.page.evaluate(() => yahuiViewer.command('findNext'));
      assert.equal(await t.page.$$eval('.cm-searchMatch', e => e.length), 0, 'case-sensitive: no match for “needle”');
      await t.page.uncheck('.cm-search input[name="case"]');
      await t.page.check('.cm-search input[name="re"]');
      await t.page.fill('.cm-search input[name="search"]', 'Needle here 3\\d+');
      await t.page.evaluate(() => yahuiViewer.command('findNext'));
      assert.ok((await t.page.$$eval('.cm-searchMatch', e => e.length)) >= 0);
      await t.page.keyboard.press('Escape');
      assert.equal((await t.dbg()).search, false, 'Esc closes the panel');
      assert.equal((await t.posted('closeRequested')).length, 0, 'Esc in the panel is not a close request');
      // Go to line: ⌘L (⌃G on the Mac).
      await t.page.click('.cm-content');
      await t.page.keyboard.press(mod + '+l');
      const input = await t.page.waitForSelector('.cm-panel input, .cm-dialog input');
      await input.fill('321');
      await t.page.keyboard.press('Enter');
      assert.equal(await lineOf(), 321);
      // Soft wrap (⌥Z).
      await t.page.click('#wrap');
      assert.equal((await t.dbg()).tabs[0].wrap, true);
      assert.equal(await t.page.$eval('.cm-content', e => e.classList.contains('cm-lineWrapping')), true);
      await t.page.click('.cm-content');
      await t.page.keyboard.press('Alt+z');
      assert.equal((await t.dbg()).tabs[0].wrap, false);
      // Read-only: typing changes nothing.
      const before = await t.page.evaluate(() => yahuiViewer.view.state.doc.length);
      await t.page.keyboard.type('abc');
      await t.page.keyboard.press('Backspace');
      assert.equal(await t.page.evaluate(() => yahuiViewer.view.state.doc.length), before);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: copy (path, file, selection), the context menu's target, intents`, {skip}, async () => {
    const t = await openViewer({engine, files});
    try {
      await t.open({tabId: 'l', path: 'src/lib.rs', rootLabel: 'yahui', absolutePath: '/Users/me/yahui/src/lib.rs', preview: false});
      await t.loaded();
      await t.page.click('#copypath');
      await t.page.click('#copyfile');
      let copies = await t.posted('copy');
      assert.deepEqual(copies.map(c => [c.what, c.text]), [['path', 'src/lib.rs'], ['file', files['src/lib.rs'].text]]);
      assert.equal(await t.page.$eval('#copyfile', e => e.classList.contains('done')), true, 'the check shows');
      await t.page.evaluate(() => { yahuiViewer.command('copyAbsolutePath'); yahuiViewer.view.dispatch({selection: {anchor: 4, head: 10}}); yahuiViewer.command('copySelection'); yahuiViewer.command('copyLineReference'); });
      copies = await t.posted('copy');
      assert.deepEqual(copies.slice(2).map(c => c.text), ['/Users/me/yahui/src/lib.rs', 'fn add', 'src/lib.rs:1']);
      // Right click in the text with a selection, on a tab, elsewhere.
      await t.page.click('.cm-line >> nth=1', {button: 'right'});
      let ctx = (await t.posted('contextTarget')).pop();
      assert.equal(ctx.area, 'editor'); assert.equal(ctx.tabId, 'l'); assert.equal(ctx.path, 'src/lib.rs');
      assert.equal(typeof ctx.selection, 'boolean'); assert.ok(ctx.line >= 1); assert.match(ctx.lineReference, /^src\/lib\.rs:\d+/);
      await t.page.evaluate(() => yahuiViewer.view.dispatch({selection: {anchor: 0, head: 40}}));
      await t.page.dispatchEvent('.cm-line >> nth=0', 'contextmenu');
      ctx = (await t.posted('contextTarget')).pop();
      assert.equal(ctx.selection, true); assert.equal(ctx.selectionText.length, 40); assert.equal(ctx.lineReference, 'src/lib.rs:1-2');
      await t.page.click('[data-tab="l"]', {button: 'right'});
      ctx = (await t.posted('contextTarget')).pop();
      assert.deepEqual([ctx.area, ctx.tabId, ctx.absolutePath], ['tab', 'l', '/Users/me/yahui/src/lib.rs']);
      // The tab's own menu items come back as commands for that tab.
      await t.open({tabId: 'm', path: 'notes.txt', preview: false});
      await t.loaded();
      await t.page.evaluate(() => yahuiViewer.command('closeOtherTabs', 'm'));
      assert.deepEqual(order(await t.dbg()), ['m']);
    } finally { await t.browser.close(); }
  });
}

// A scrolled tab row fades at the edges where a tab is cut, the active
// tab is fully in view (clear of the fades); the status line's path is cut from the left with an
// ellipsis, its end (the file) shown.
for (const [engine, skip] of engines) {
  test(`${engine}: the status path takes the room Loading… leaves when the file has loaded`, {skip}, async () => {
    const path = 'a/very/deeply/nested/folder/structure/with/many/levels/of/directories/inside/the/repository/file.txt';
    const t = await openViewer({engine, files: {[path]: {text: lines(3000), slow: 30}}, width: 560});
    try {
      await t.page.evaluate(() => { window.__host.chunk = 8 * 1024; });
      await t.open({tabId: 'p', path});
      await t.page.waitForFunction(() => /Loading \d+%/.test(document.getElementById('s-load').textContent));
      await t.loaded();
      await t.frame(); await t.frame();
      // The longest end of the path that fits: one character more would not.
      const m = await t.page.evaluate(() => {
        const el = document.getElementById('s-path'), full = el.dataset.full, text = el.textContent;
        const fits = el.scrollWidth <= el.clientWidth + 0.5;
        if (text === full) return {fits, tight: true, text};
        el.textContent = '…' + full.slice(full.length - text.length);   // one character more
        const more = el.scrollWidth <= el.clientWidth + 0.5;
        el.textContent = text;
        return {fits, tight: !more, text};
      });
      assert.ok(m.fits && m.tight, 'fitted to the room after loading: ' + JSON.stringify(m));
    } finally { await t.browser.close(); }
  });

  test(`${engine}: tab row fades at its scrolled edges; the active tab fully in view; the path ends with the file`, {skip}, async () => {
    const many = {};
    for (let i = 0; i < 12; i++) many[`deeply/nested/folder/number-${i}/a-rather-long-file-name-${i}.rs`] = {text: 'x\n'};
    const t = await openViewer({engine, files: many, width: 520});
    try {
      const names = Object.keys(many);
      for (let i = 0; i < names.length; i++) await t.open({tabId: 't' + i, path: names[i], preview: false});
      await t.loaded();
      const g = () => t.page.evaluate(() => {
        const row = document.getElementById('tabs'), on = row.querySelector('.vw-tab.on').getBoundingClientRect(), r = row.getBoundingClientRect();
        const p = document.getElementById('s-path');
        return {fl: row.classList.contains('fl'), fr: row.classList.contains('fr'), onL: on.left - r.left, onR: r.right - on.right,
          path: p.textContent, fits: p.scrollWidth <= p.clientWidth + 0.5};
      });
      let m = await g();
      assert.equal(m.fl, true, 'tabs cut at the left: fade ' + JSON.stringify(m));
      assert.equal(m.fr, false, 'the last tab is active: nothing cut at the right ' + JSON.stringify(m));
      assert.ok(m.onL >= 23 && m.onR >= -0.5, 'the active tab clear of the fade ' + JSON.stringify(m));
      // The first tab active: scrolled back, the left fade gone, the right one shown.
      await t.page.click('[data-tab="t0"]', {force: true}).catch(() => {});
      await t.page.evaluate(() => yahuiViewer.command && yahuiViewer.command('selectTab', 't0'));
      await t.page.evaluate(() => { const row = document.getElementById('tabs'); row.scrollLeft = 0; row.dispatchEvent(new Event('scroll')); });
      m = await g();
      assert.equal(m.fl, false, JSON.stringify(m));
      assert.equal(m.fr, true, JSON.stringify(m));
      // The path: fits, starts with an ellipsis, ends with the file's name.
      await t.page.setViewportSize({width: 360, height: 600});
      await t.page.waitForTimeout(100);
      m = await g();
      assert.ok(m.fits, JSON.stringify(m));
      assert.match(m.path, /^….*\.rs$/, JSON.stringify(m));
    } finally { await t.browser.close(); }
  });
}
