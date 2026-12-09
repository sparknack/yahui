// node --test apple/Packages/YahuiApp/Tests/viewer/states.test.mjs
// Every state's quiet screen or banner (loading, too large, binary, image,
// not found, deleted, permission denied, offline, changed on disk, folder
// gone), the Markdown preview (the chat's renderer, links through the host,
// Mermaid), the theme, the iPhone layout, no network.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openViewer, engines, lines} from './viewerkit.mjs';

// A 2×2 PNG.
const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=';

for (const [engine, skip] of engines) {
  test(`${engine}: state screens with their actions`, {skip}, async () => {
    const files = {
      'huge.bin': {text: 'x', size: 40 * 1024 * 1024},
      'app.o': {kind: 'binary', size: 5000, mime: 'application/x-object'},
      'nul.dat': {text: 'abc\u0000def'},
      'logo.png': {kind: 'image', url: PNG, mime: 'image/png'},
      'secret.txt': {state: 'permissionDenied'},
      'far.txt': {state: 'offline', detail: 'studio-mac is offline'},
      'gone/x.txt': {state: 'rootGone'},
    };
    const t = await openViewer({engine, files});
    const screen = async (tabId, path) => {
      await t.open({tabId, path, rootLabel: 'repo', preview: false});
      await t.page.waitForFunction(id => { const d = JSON.parse(yahuiViewer.debug()); const x = d.tabs.find(y => y.id === id); return x && x.state !== 'loading'; }, tabId);
      const d = await t.dbg();
      return {d, title: await t.page.textContent('#screen b').catch(() => null), acts: await t.page.$$eval('#screen [data-act]', e => e.map(x => x.dataset.act))};
    };
    try {
      // Loading: the skeleton until something arrives.
      await t.page.evaluate(() => { window.__host.auto = false; });
      await t.open({tabId: 'w', path: 'wait.txt', preview: false});
      assert.equal(await t.page.isVisible('#screen .vw-loading'), true);
      await t.page.evaluate(() => { window.__host.auto = true; });

      let s = await screen('h', 'huge.bin');
      assert.equal(s.d.screen, 'tooLarge');
      assert.match(s.title, /huge\.bin is too large/);
      assert.match(await t.page.textContent('#screen'), /40\.0 MB/);
      assert.deepEqual(s.acts, ['openInTerminal', 'openExternal', 'copyPath']);
      assert.ok((await t.posted('cancelRead')).some(m => m.tabId === 'h'), 'the read is cancelled');
      await t.page.click('#screen [data-act="openInTerminal"]');
      assert.deepEqual((await t.posted('intent')).pop(), {type: 'intent', action: 'openInTerminal', tabId: 'h', path: 'huge.bin', absolutePath: null});

      s = await screen('b', 'app.o');
      assert.equal(s.d.screen, 'binary');
      assert.match(await t.page.textContent('#screen'), /application\/x-object/);
      assert.deepEqual(s.acts, ['openExternal', 'copyPath'], 'Show in Finder only when the host offers it');

      s = await screen('n', 'nul.dat');
      assert.equal(s.d.screen, 'binary', 'a NUL in the text: binary');

      await t.open({tabId: 'i', path: 'logo.png', preview: false});
      await t.page.waitForFunction(() => document.querySelector('#img img').naturalWidth === 2);
      let d = await t.dbg();
      assert.equal(d.shown, 'image');
      assert.equal(await t.page.textContent('#s-pos'), '2 × 2');
      await t.page.click('#img');
      assert.equal(await t.page.$eval('#img', e => e.classList.contains('actual')), true, 'a click shows it at its size');

      s = await screen('m', 'missing.txt');
      assert.equal(s.d.screen, 'notFound'); assert.deepEqual(s.acts, ['close', 'copyPath']);
      assert.equal(await t.page.$eval('[data-tab="m"]', e => e.classList.contains('gone')), true);
      s = await screen('p', 'secret.txt');
      assert.equal(s.d.screen, 'permissionDenied'); assert.deepEqual(s.acts, ['openInTerminal', 'copyPath']);
      s = await screen('o', 'far.txt');
      assert.equal(s.d.screen, 'offline'); assert.match(await t.page.textContent('#screen'), /studio-mac is offline/);
      await t.page.evaluate(() => { window.__host.files['far.txt'] = {text: 'back\n'}; });
      await t.page.click('#screen [data-act="retry"]');
      d = await t.loaded();
      assert.equal(d.shown, 'text', 'Try Again reads it again');
      s = await screen('g', 'gone/x.txt');
      assert.equal(s.d.screen, 'rootGone'); assert.deepEqual(s.acts, ['close']);
      await t.page.click('#screen [data-act="close"]');
      assert.equal((await t.dbg()).tabs.some(x => x.id === 'g'), false);
      assert.deepEqual(t.errors, []); assert.deepEqual(t.remote, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: changed on disk → Reload keeps the place; deleted keeps the content dimmed; offline banner`, {skip}, async () => {
    const t = await openViewer({engine, files: {'log.txt': {text: lines(500)}}});
    try {
      await t.open({tabId: 'l', path: 'log.txt', preview: false, line: 250});
      await t.loaded();
      await t.page.waitForTimeout(50);
      const top = (await t.dbg()).top;
      await t.page.evaluate(() => { window.__host.files['log.txt'] = {text: 'NEW FIRST LINE\n' + window.__host.files['log.txt'].text}; yahuiViewer.fileChanged({tabId: 'l'}); });
      assert.equal(await t.page.isVisible('#banner.changed'), true);
      assert.match(await t.page.textContent('#banner'), /changed on disk/);
      await t.page.click('#banner [data-act="reload"]');
      const d = await t.loaded();
      await t.page.waitForFunction(() => document.querySelector('#banner').hidden);
      assert.equal(await t.page.evaluate(() => yahuiViewer.view.state.doc.line(1).text), 'NEW FIRST LINE');
      assert.equal(d.top.line, top.line, 'the same line number stays at the top');
      assert.equal((await t.posted('requestRead')).length, 2);
      // Deleted: the last content stays, dimmed, with a banner.
      await t.page.evaluate(() => yahuiViewer.fileState({tabId: 'l', state: 'deleted'}));
      let e = await t.dbg();
      assert.equal(e.shown, 'text'); assert.equal(e.tabs[0].banner, 'deleted');
      assert.equal(await t.page.$eval('#app', x => x.classList.contains('dim')), true);
      assert.match(await t.page.textContent('#banner'), /deleted/);
      // Offline with content: a banner, the content stays.
      await t.page.evaluate(() => yahuiViewer.fileState({tabId: 'l', state: 'offline'}));
      e = await t.dbg();
      assert.equal(e.shown, 'text'); assert.equal(e.tabs[0].banner, 'offline');
      assert.equal(await t.page.$eval('#app', x => x.classList.contains('dim')), false);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: Markdown: Source | Preview with the chat's renderer, links through the host, Mermaid offline`, {skip}, async () => {
    const md = '# Read me\n\nSee [the guide](../docs/guide.md#L12) and [site](https://example.com).\n\n<b>raw</b>\n\n```js\nconst a = 1;\n```\n\n```mermaid\ngraph TD\n  A --> B\n```\n';
    const t = await openViewer({engine, files: {'pkg/README.md': {text: md}, 'big.md': {text: 'x', size: 3 * 1024 * 1024}}});
    try {
      await t.open({tabId: 'r', path: 'pkg/README.md', preview: false});
      await t.loaded();
      assert.equal(await t.page.isVisible('#mdseg'), true);
      await t.page.keyboard.press((process.platform === 'darwin' ? 'Meta' : 'Control') + '+Shift+v').catch(() => {});
      if ((await t.dbg()).shown !== 'markdown') await t.page.click('#mdseg [data-mode="preview"]');
      assert.equal((await t.dbg()).shown, 'markdown');
      assert.equal(await t.page.textContent('#md h1'), 'Read me');
      assert.equal(await t.page.$$eval('#md b', e => e.length), 0, 'raw HTML stays text');
      await t.page.waitForSelector('#md .mmd[data-state="ok"] svg', {timeout: 15000});
      await t.page.click('#md a[data-kind="local"]');
      assert.deepEqual((await t.posted('openLink')).pop(), {type: 'openLink', kind: 'local', url: '../docs/guide.md#L12', path: 'docs/guide.md', relative: true, line: 12, tabId: 'r'});
      await t.page.click('#md a[data-kind="web"]');
      assert.equal((await t.posted('openLink')).pop().url, 'https://example.com');
      await t.page.hover('#md .cb');
      await t.page.click('#md .cb [data-copy-code]');
      assert.equal((await t.posted('copy')).pop().text, 'const a = 1;');
      assert.equal((await t.dbg()).tabs[0].mode, 'preview');
      assert.equal((await t.posted('tabsChanged')).pop().tabs[0].view.mode, 'preview', 'reported to the host');
      await t.page.click('#mdseg [data-mode="source"]');
      assert.equal((await t.dbg()).shown, 'text');
      // Too large to preview: Source only.
      await t.open({tabId: 'g', path: 'big.md', preview: false});
      await t.page.waitForFunction(() => JSON.parse(yahuiViewer.debug()).active === 'g');
      assert.equal(await t.page.isDisabled('#mdseg [data-mode="preview"]'), true);
      assert.deepEqual(t.remote, [], 'no network');
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the code sits on a plate of its own in both themes; the diff's added and removed lines stay apart on it`, {skip}, async () => {
    const diffs = {'d.rs': {old: 'a\nb\nc\n', new: 'a\nB\nc\n', meta: {status: 'modified', section: 'unstaged', additions: 1, deletions: 1}}};
    const t = await openViewer({engine, files: {'m.rs': {text: 'fn main() { let x = "s"; }\n'}}, diffs});
    try {
      const clear = c => c === 'transparent' || /^rgba\(.*,\s*0\)$/.test(c);
      const bg = sel => t.page.$eval(sel, e => getComputedStyle(e).backgroundColor);
      await t.open({tabId: 'a', path: 'm.rs', preview: false});
      await t.loaded();
      const light = await bg('#editor');
      assert.ok(!clear(light), 'the editor has a background: ' + light);
      assert.ok(clear(await bg('.cm-gutters')), 'line numbers on the same plate (the gutter draws none of its own)');
      await t.page.evaluate(() => yahuiViewer.setTheme('dark'));
      const dark = await bg('#editor');
      assert.ok(!clear(dark) && dark !== light, 'the plate follows the theme: ' + dark);
      await t.page.evaluate(() => yahuiViewer.setTheme('light'));
      await t.openDiff({tabId: 'd', path: 'd.rs', section: 'unstaged', status: 'modified', preview: false});
      await t.diffReady();
      assert.equal(await bg('#dview'), light, 'the diff on the same plate');
      const add = await bg('#dview .cm-changedLine'), del = await bg('#dview .cm-deletedChunk');
      assert.ok(!clear(add) && !clear(del) && add !== del, `added ${add}, removed ${del}`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: theme follows the host; the iPhone layout; font size`, {skip}, async () => {
    const t = await openViewer({engine, files: {'m.rs': {text: 'fn main() { let x = "s"; }\n'}}});
    try {
      await t.open({tabId: 'a', path: 'm.rs', preview: false});
      await t.loaded();
      await t.page.waitForSelector('.tok-keyword');
      const colours = () => t.page.evaluate(() => ({text: getComputedStyle(document.querySelector('.cm-content')).color, kw: getComputedStyle(document.querySelector('.tok-keyword')).color}));
      const light = await colours();
      await t.page.evaluate(() => yahuiViewer.setTheme('dark'));
      const dark = await colours();
      assert.notEqual(light.text, dark.text); assert.notEqual(light.kw, dark.kw);
      assert.equal((await t.dbg()).theme, 'dark');
      await t.page.evaluate(() => yahuiViewer.setFontSize(16));
      assert.equal(await t.page.$eval('.cm-content', e => getComputedStyle(e).fontSize), '16px');
      // The phone: no tab row, a title bar, nothing editable (no keyboard on a tap).
      await t.page.evaluate(() => yahuiViewer.init({platform: 'phone'}));
      assert.equal(await t.page.isVisible('#tabs'), false);
      assert.equal(await t.page.isVisible('#max'), false);
      assert.equal(await t.page.isVisible('#title'), true);
      assert.equal(await t.page.textContent('#title-name'), 'm.rs');
      assert.equal(await t.page.getAttribute('.cm-content', 'contenteditable'), 'false');
      assert.equal(await t.page.evaluate(() => document.documentElement.dataset.platform), 'phone');
      // CSS zoom on the root (the phone's text size): positions still map to the text.
      await t.page.evaluate(() => { document.documentElement.style.zoom = '1.25'; yahuiViewer.view.requestMeasure(); });
      await t.frame();
      const ok = await t.page.evaluate(() => { const v = yahuiViewer.view, c = v.coordsAtPos(5); return v.posAtCoords({x: c.left + 1, y: (c.top + c.bottom) / 2}); });
      assert.ok(ok >= 4 && ok <= 6, 'position under zoom: ' + ok);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
