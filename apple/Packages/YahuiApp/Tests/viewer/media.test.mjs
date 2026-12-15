// node --test apple/Packages/YahuiApp/Tests/viewer/media.test.mjs
// Audio and video: the host plays them with its own player over the page. A
// `fileMeta` of kind `media` (mime, size; no chunks) shows the reserved area
// `#media`, and the page tells the host where it is (`mediaFrame`, in the web
// view's points) whenever that changes: shown, another tab or a screen in its
// place (`tabId: null`), a resize, maximize and restore, a banner over it. The
// player's failure (`fileState` `mediaFailed`) is a screen with Try Again. The
// iPhone sheet: the area fills the sheet under its title bar, with the page's
// zoom. CONSTRUCTED data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openViewer, engines, lines} from './viewerkit.mjs';

const FILES = {
  'out/demo.mp4': {kind: 'media', mime: 'video/mp4', size: 178200482},
  'out/talk.m4a': {kind: 'media', mime: 'audio/mp4', size: 2400000},
  'notes.txt': {text: lines(40)},
};

/** The area's box (at zoom 1, CSS px are the web view's points). */
const rectOf = t => t.page.$eval('#media', e => { const r = e.getBoundingClientRect(); return {x: r.left, y: r.top, width: r.width, height: r.height}; });
function near(f, r, why, tol = 0.5) {
  assert.ok(f && f.tabId != null, `${why}: a frame with a tab, got ${JSON.stringify(f)}`);
  for (const k of ['x', 'y', 'width', 'height']) assert.ok(Math.abs(f[k] - r[k]) <= tol, `${why}: ${k} ${f[k]}, want ${r[k]} (${JSON.stringify(f)})`);
}
const last = async t => (await t.mediaFrames()).pop();
/** Waits until the active tab shows its media area. */
async function shownMedia(t) {
  await t.page.waitForFunction(() => JSON.parse(yahuiViewer.debug()).shown === 'media', null, {timeout: 5000}).catch(() => {});
  return t.dbg();
}
/** Waits (bounded) until the last frame posted is `tabId`'s and matches `#media`; the assertions follow. */
const settled = (t, tabId) => t.page.waitForFunction(id => {
  const f = window.__host.posted.filter(m => m.type === 'mediaFrame').pop(), r = document.querySelector('#media').getBoundingClientRect();
  return f && f.tabId === id && Math.abs(f.x - r.left) < 0.5 && Math.abs(f.y - r.top) < 0.5 && Math.abs(f.width - r.width) < 0.5 && Math.abs(f.height - r.height) < 0.5;
}, tabId, {timeout: 5000}).catch(() => {});
const actLabels = t => t.page.$$eval('#screen [data-act]', e => e.map(x => x.textContent));

for (const [engine, skip] of engines) {
  test(`${engine}: a media file: the area is reserved and its rect goes to the host; no chunks, no cancel; the size in the status line`, {skip}, async () => {
    const t = await openViewer({engine, files: FILES});
    try {
      await t.open({tabId: 'v', path: 'out/demo.mp4', preview: false});
      const d = await shownMedia(t);
      assert.equal(d.shown, 'media');
      assert.equal(d.screen, null, 'no screen');
      assert.equal(await t.page.isVisible('#media'), true);
      assert.equal(await t.page.isVisible('#screen'), false);
      const f = await t.mediaFrames();
      assert.equal(f.length, 1, 'one frame: ' + JSON.stringify(f));
      assert.equal(f[0].tabId, 'v');
      near(f[0], await rectOf(t), 'the frame is the area');
      assert.ok(f[0].width > 800 && f[0].height > 400, 'the content area: ' + JSON.stringify(f[0]));
      assert.deepEqual(await t.posted('cancelRead'), [], 'the read is not cancelled');
      assert.equal(await t.page.textContent('#s-size'), '169.9 MB');
      assert.equal(await t.page.textContent('#s-pos'), '');
      assert.equal(await t.page.textContent('#s-lang'), '');
      // The header's tools as for an image.
      assert.equal(await t.page.isVisible('#wrap'), false);
      assert.equal(await t.page.isVisible('#copyfile'), false);
      assert.equal(await t.page.isVisible('#max'), true);
      assert.equal(await t.page.isVisible('#copypath'), true);
      assert.deepEqual(t.errors, []); assert.deepEqual(t.remote, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: another tab in its place posts tabId null; back again, the rect; closing it, null`, {skip}, async () => {
    const t = await openViewer({engine, files: FILES});
    try {
      await t.open({tabId: 'v', path: 'out/demo.mp4', preview: false});
      await shownMedia(t);
      const r = await rectOf(t);
      await t.open({tabId: 'n', path: 'notes.txt', preview: false});
      await t.loaded();
      let f = await t.mediaFrames();
      assert.deepEqual(f.slice(1), [{tabId: null}], 'a text tab in its place: null, once');
      await t.page.evaluate(() => yahuiViewer.activateTab('v'));
      await shownMedia(t);
      f = await t.mediaFrames();
      assert.equal(f.length, 3, JSON.stringify(f));
      assert.equal(f[2].tabId, 'v');
      near(f[2], r, 'back again');
      // Another media tab: its own id (none of the first in between once it is shown).
      await t.open({tabId: 'a', path: 'out/talk.m4a', preview: false});
      await settled(t, 'a');
      f = await t.mediaFrames();
      assert.deepEqual(f[3], {tabId: null}, 'while it is read: null');
      assert.equal(f.length, 5, JSON.stringify(f));
      near(f[4], r, 'the other media tab');
      assert.equal(f[4].tabId, 'a');
      // Closed (its ×): the next tab is the text: null.
      await t.page.click('[data-tab="a"] .x');
      assert.deepEqual(await last(t), {tabId: null});
      // The text closed: the first media tab again.
      await t.page.click('[data-tab="n"] .x');
      await settled(t, 'v');
      near(await last(t), r, 'the media tab left');
      // The last tab closed: null before the viewer is asked to close.
      await t.page.click('[data-tab="v"] .x');
      const posted = await t.posted();
      const nul = posted.map((m, i) => m.type === 'mediaFrame' && m.tabId == null ? i : -1).filter(i => i >= 0).pop();
      const close = posted.findIndex(m => m.type === 'closeRequested');
      assert.ok(nul >= 0 && close > nul, `null (${nul}) before closeRequested (${close})`);
      assert.deepEqual(await t.posted('cancelRead'), [], 'closing a media tab cancels no read');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a resize, maximize and restore post the new rect`, {skip}, async () => {
    const t = await openViewer({engine, files: FILES, width: 900, height: 600});
    try {
      await t.open({tabId: 'v', path: 'out/demo.mp4', preview: false});
      await shownMedia(t);
      const r0 = await rectOf(t);
      near(await last(t), r0, 'opened');
      await t.page.setViewportSize({width: 700, height: 480});
      await settled(t, 'v');
      let r = await rectOf(t);
      assert.ok(r.width < r0.width && r.height < r0.height, JSON.stringify([r0, r]));
      near(await last(t), r, 'after a resize');
      // Maximize: the host says so (the frame again at once), then gives the viewer the panes' room.
      const n = (await t.mediaFrames()).length;
      await t.page.evaluate(() => yahuiViewer.setMaximized(true));
      const f = await t.mediaFrames();
      assert.equal(f.length, n + 1, 'maximize posts the frame');
      near(f[n], r, 'maximize, before the room grows');
      await t.page.setViewportSize({width: 1300, height: 800});
      await settled(t, 'v');
      r = await rectOf(t);
      assert.ok(r.width > 1200, JSON.stringify(r));
      near(await last(t), r, 'maximized');
      assert.equal(await t.page.getAttribute('#max', 'aria-pressed'), 'true');
      await t.page.evaluate(() => yahuiViewer.setMaximized(false));
      await t.page.setViewportSize({width: 700, height: 480});
      await settled(t, 'v');
      const big = r;
      r = await rectOf(t);
      assert.ok(r.width < big.width && r.height < big.height, JSON.stringify([big, r]));
      near(await last(t), r, 'restored');
      assert.equal(await t.page.getAttribute('#max', 'aria-pressed'), 'false');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: changed on disk: the area stays under the banner (a new rect); Reload reads it again`, {skip}, async () => {
    const t = await openViewer({engine, files: FILES});
    try {
      await t.open({tabId: 'v', path: 'out/demo.mp4', preview: false});
      await shownMedia(t);
      const r0 = await rectOf(t);
      // The player's stream found the file changed: the changed banner over the area.
      await t.page.evaluate(() => yahuiViewer.fileState({tabId: 'v', state: 'changed'}));
      assert.equal(await t.page.isVisible('#banner.changed'), true);
      assert.match(await t.page.textContent('#banner'), /changed on disk/);
      await settled(t, 'v');
      const r1 = await rectOf(t);
      assert.ok(r1.y > r0.y + 10, `moved down by the banner: ${r0.y} → ${r1.y}`);
      near(await last(t), r1, 'under the banner');
      assert.equal((await t.dbg()).shown, 'media');
      // The file watch says it too: still the banner; the file is not read again under the player.
      await t.page.evaluate(() => yahuiViewer.fileChanged({tabId: 'v'}));
      assert.equal((await t.posted('requestRead')).length, 1, 'not read again');
      assert.equal((await t.dbg()).shown, 'media');
      assert.equal(await t.page.isVisible('#banner.changed'), true);
      // Reload: read again; the area goes while it is read and comes back where it was.
      const n = (await t.mediaFrames()).length;
      await t.page.click('#banner [data-act="reload"]');
      assert.equal((await t.posted('requestRead')).length, 2);
      await settled(t, 'v');
      const after = (await t.mediaFrames()).slice(n);
      assert.deepEqual(after[0], {tabId: null}, 'while it is read');
      near(after[after.length - 1], r0, 'read again, no banner');
      assert.equal(await t.page.isVisible('#banner'), false);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the player can't play it: "Couldn't play", tabId null; Try Again reads it again`, {skip}, async () => {
    const t = await openViewer({engine, files: FILES});
    try {
      await t.open({tabId: 'v', path: 'out/demo.mp4', preview: false});
      await shownMedia(t);
      const r = await rectOf(t);
      const read = (await t.posted('requestRead')).pop().readId;
      await t.page.evaluate(id => yahuiViewer.fileState({tabId: 'v', readId: id, state: 'mediaFailed'}), read);
      let d = await t.dbg();
      assert.equal(d.screen, 'mediaFailed');
      assert.equal(d.shown, 'screen');
      assert.equal(await t.page.isVisible('#media'), false);
      assert.deepEqual(await last(t), {tabId: null}, 'the screen in its place');
      assert.equal(await t.page.textContent('#screen b'), "Couldn't play demo.mp4");
      assert.equal(await t.page.textContent('#screen b + div'), "This device can't play this file.");
      assert.deepEqual(await actLabels(t), ['Try Again', 'Open in Default App', 'Copy Path']);
      // The host's reason when it has one.
      await t.page.evaluate(id => yahuiViewer.fileState({tabId: 'v', readId: id, state: 'mediaFailed', detail: 'The file is damaged.'}), read);
      assert.equal(await t.page.textContent('#screen b + div'), 'The file is damaged.');
      await t.page.click('#screen [data-act="openExternal"]');
      assert.deepEqual((await t.posted('intent')).pop(), {type: 'intent', action: 'openExternal', tabId: 'v', path: 'out/demo.mp4', absolutePath: null});
      await t.page.click('#screen [data-act="copyPath"]');
      assert.equal((await t.posted('copy')).pop().text, 'out/demo.mp4');
      // A host that can't open files in their default app: not offered.
      await t.page.evaluate(() => yahuiViewer.init({intents: []}));
      assert.deepEqual(await actLabels(t), ['Try Again', 'Copy Path']);
      // Try Again: read again; the area comes back.
      await t.page.evaluate(() => { window.__host.auto = false; });
      await t.page.click('#screen [data-act="retry"]');
      const reads = await t.posted('requestRead');
      assert.equal(reads.length, 2, 'Try Again posts requestRead');
      assert.equal(reads[1].tabId, 'v');
      // A late failure of the player before (naming no read) while it is read again: not this read's.
      await t.page.evaluate(() => yahuiViewer.fileState({tabId: 'v', state: 'mediaFailed'}));
      assert.equal(await t.page.isVisible('#screen .vw-loading'), true, 'still reading');
      await t.page.evaluate(m => { window.__host.auto = true; window.__host.serve(m); }, reads[1]);
      await settled(t, 'v');
      d = await t.dbg();
      assert.equal(d.shown, 'media');
      near(await last(t), r, 'shown again');
      // A late failure naming the earlier read: not this read's either.
      await t.page.evaluate(id => yahuiViewer.fileState({tabId: 'v', readId: id, state: 'mediaFailed'}), read);
      assert.equal((await t.dbg()).shown, 'media');
      // A text tab is no player's.
      await t.open({tabId: 'n', path: 'notes.txt', preview: false});
      await t.loaded();
      await t.page.evaluate(() => yahuiViewer.fileState({tabId: 'n', state: 'mediaFailed'}));
      d = await t.dbg();
      assert.equal(d.shown, 'text');
      assert.equal(d.tabs.find(x => x.id === 'n').state, 'ready');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a 2 GB media file is not too large`, {skip}, async () => {
    const t = await openViewer({engine, files: {'film.mov': {kind: 'media', mime: 'video/quicktime', size: 2 * 1024 ** 3}}});
    try {
      await t.open({tabId: 'g', path: 'film.mov', preview: false});
      const d = await shownMedia(t);
      assert.equal(d.shown, 'media');
      assert.equal(d.screen, null);
      assert.equal(d.tabs[0].kind, 'media');
      assert.deepEqual(await t.posted('cancelRead'), []);
      assert.equal(await t.page.textContent('#s-size'), '2048.0 MB');
      assert.equal((await last(t)).tabId, 'g');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the phone: the area fills the sheet under its title bar, in points with the page's zoom`, {skip}, async () => {
    const W = 390, H = 700;
    const t = await openViewer({engine, files: FILES, width: W, height: H, init: {theme: 'light', platform: 'phone', fontSize: 12, intents: []}});
    try {
      await t.open({tabId: 'v', path: 'out/demo.mp4', preview: false});
      await shownMedia(t);
      assert.equal(await t.page.textContent('#title-name'), 'demo.mp4');
      assert.equal(await t.page.isVisible('#status'), false, 'no status line under the player');
      // Zoom 1: CSS px are points; the title bar ends at `top`.
      const top = await t.page.$eval('#bar', e => e.getBoundingClientRect().bottom);
      assert.ok(top >= 44 && top <= 46, 'the title bar: ' + top);
      near(await last(t), {x: 0, y: top, width: W, height: H - top}, 'zoom 1');
      // The phone's text size: CSS zoom on the root (set by the host); the title bar draws larger.
      const zoomed = async (z, why) => {
        await t.page.waitForFunction(y => { const f = window.__host.posted.filter(m => m.type === 'mediaFrame').pop(); return f && Math.abs(f.y - y) < 1; }, top * z, {timeout: 5000}).catch(() => {});
        near(await last(t), {x: 0, y: top * z, width: W, height: H - top * z}, why, 1);
      };
      await t.page.evaluate(() => { document.documentElement.style.zoom = '1.250'; });
      await zoomed(1.25, 'zoom 1.25');
      // An engine that measures boxes without the zoom (the iPhone's WebKit): the same points.
      await t.page.evaluate(() => {
        const orig = Element.prototype.getBoundingClientRect;
        const scale = () => { const p = document.createElement('div'); p.style.cssText = 'position:absolute;visibility:hidden;left:0;top:0;width:100px;height:100px;'; document.body.appendChild(p); const h = orig.call(p).height; p.remove(); return h / 100; };
        Element.prototype.getBoundingClientRect = function () { const r = orig.call(this), s = scale(); return new DOMRect(r.x / s, r.y / s, r.width / s, r.height / s); };
        document.documentElement.style.zoom = '0.900';
      });
      await zoomed(0.9, 'boxes without the zoom, zoom 0.9');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
