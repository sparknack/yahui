// node --test apple/Packages/YahuiApp/Tests/viewer/image.test.mjs
// An image file is drawn fitted and centred in the view (inside its padding,
// with nothing to scroll), whatever its size against the pane: wide, tall,
// square, tiny, larger than the pane in both directions. Narrow, wide and
// split panes; light and dark; the pane resized (the sidebar shown or
// hidden). Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openViewer, engines} from './viewerkit.mjs';

const IMAGES = [['wide', 3000, 1000], ['tall', 1000, 3000], ['square', 1200, 1200], ['tiny', 8, 8], ['screenshot', 1260, 788], ['small', 300, 200]];
const PANES = [{name: 'narrow', width: 420, height: 700, theme: 'light'}, {name: 'wide', width: 1400, height: 820, theme: 'dark'},
  {name: 'split', width: 700, height: 460, theme: 'light'}];

for (const [engine, skip] of engines) {
  for (const pane of PANES) {
    test(`${engine}, ${pane.name} pane (${pane.theme}): an image file is fitted and centred`, {skip}, async () => {
      const t = await openViewer({engine, width: pane.width, height: pane.height, init: {theme: pane.theme, platform: 'mac', fontSize: 12, intents: []}});
      try {
        const files = await t.page.evaluate(list => Object.fromEntries(list.map(([n, w, h]) => {
          const c = document.createElement('canvas'); c.width = w; c.height = h;
          const x = c.getContext('2d'); x.fillStyle = '#d04040'; x.fillRect(0, 0, w, h); x.fillStyle = '#3050c0'; x.fillRect(w * 0.45, h * 0.45, w * 0.1, h * 0.1);
          return [n + '.png', {kind: 'image', url: c.toDataURL('image/png'), mime: 'image/png'}];
        })), IMAGES);
        await t.page.evaluate(f => Object.assign(window.__host.files, f), files);
        const measure = () => t.page.evaluate(() => {
          const c = document.querySelector('#img'), b = c.getBoundingClientRect(), r = c.querySelector('img').getBoundingClientRect(), cs = getComputedStyle(c);
          const px = parseFloat(cs.paddingLeft) + parseFloat(cs.paddingRight), py = parseFloat(cs.paddingTop) + parseFloat(cs.paddingBottom);
          return {dx: r.left + r.width / 2 - (b.left + c.clientLeft + c.clientWidth / 2), dy: r.top + r.height / 2 - (b.top + c.clientTop + c.clientHeight / 2),
            w: r.width, h: r.height, cw: c.clientWidth - px, ch: c.clientHeight - py, scroll: c.scrollHeight > c.clientHeight + 1 || c.scrollWidth > c.clientWidth + 1};
        });
        const check = async ([n, w, h], why) => {
          const m = await measure();
          const at = `${n} (${w}×${h}) in ${pane.name} ${why}`;
          assert.ok(Math.abs(m.dx) <= 1 && Math.abs(m.dy) <= 1, `${at}: centred (off by ${m.dx.toFixed(1)}, ${m.dy.toFixed(1)})`);
          const fit = Math.min(1, m.cw / w, m.ch / h);
          assert.ok(Math.abs(m.w - w * fit) <= 1 && Math.abs(m.h - h * fit) <= 1, `${at}: fitted (${m.w.toFixed(1)}×${m.h.toFixed(1)}, want ${(w * fit).toFixed(1)}×${(h * fit).toFixed(1)})`);
          assert.equal(m.scroll, false, `${at}: nothing to scroll`);
        };
        for (const im of IMAGES) {
          await t.open({tabId: im[0], path: im[0] + '.png', preview: false});
          await t.page.waitForFunction(w => document.querySelector('#img img').naturalWidth === w, im[1]);
          await t.frame();
          await check(im, 'opened');
        }
        // On `square` (larger than every pane): the sidebar shown (a narrower pane), then hidden again.
        await t.page.evaluate(() => yahuiViewer.activateTab({tabId: 'square'}));
        await t.page.waitForFunction(() => document.querySelector('#img img').naturalWidth === 1200);
        for (const width of [Math.round(pane.width * 0.75), pane.width]) {
          await t.page.setViewportSize({width, height: pane.height});
          await t.frame();
          await check(IMAGES[2], `after the pane became ${width} wide`);
        }
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}
