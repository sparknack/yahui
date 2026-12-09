// node --test apple/Packages/YahuiApp/Tests/chat/imageviewer.test.mjs
// The image viewer draws the opened image fitted and centred
// in its stage (the pane above the bar), whatever its size against the pane:
// wide, tall, square, tiny, a screenshot about twice the pane, larger than
// the pane in both directions. Narrow, wide and split panes; light and dark;
// an image read after the viewer opened; stepping with ‹ ›; the pane resized
// while open (the sidebar shown or hidden). Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

// [name, width, height]: the first is read only after the viewer opened on it, `screenshot` only once stepped to.
const IMAGES = [['wide', 3000, 1000], ['tall', 1000, 3000], ['square', 1200, 1200], ['tiny', 8, 8], ['screenshot', 1260, 788], ['small', 300, 200]];
const LATE = ['wide', 'screenshot'];
const PANES = [{name: 'narrow', width: 420, height: 700, theme: 'light'}, {name: 'wide', width: 1400, height: 820, theme: 'dark'},
  {name: 'split', width: 700, height: 460, theme: 'light'}];

function conversation() {
  const blocks = IMAGES.map(([n], i) => ({type: 'image', name: n + '.png', size: 70, mime: 'image/png', path: `/h/.yahui/attachments/att_${i}/${n}.png`, attachment_id: 'att_' + i}));
  return {
    items: [{id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', created_at: '2026-01-01T10:00:00Z', blocks: [{type: 'text', body: {text: 'Look'}}, ...blocks]}],
    turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
    capabilities: {available: [], unavailable: {}},
  };
}

/** A PNG of w × h (a frame and a centre mark, so a screenshot shows where it is). */
const png = (page, w, h) => page.evaluate(([w, h]) => {
  const c = document.createElement('canvas'); c.width = w; c.height = h;
  const x = c.getContext('2d');
  x.fillStyle = '#d04040'; x.fillRect(0, 0, w, h);
  x.fillStyle = '#f0f0f0'; x.fillRect(w * 0.05, h * 0.05, w * 0.9, h * 0.9);
  x.fillStyle = '#3050c0'; x.fillRect(w * 0.45, h * 0.45, w * 0.1, h * 0.1);
  return c.toDataURL('image/png');
}, [w, h]);

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;
  for (const pane of PANES) {
    test(`${engine}, ${pane.name} pane (${pane.theme}): the opened image is fitted and centred in the stage`, {skip: sk}, async () => {
      const t = await openPage({engine, width: pane.width, height: pane.height});
      try {
        await t.page.evaluate(th => yahuiChat.setTheme(th), pane.theme);
        await load(t.page, conversation());
        await t.page.waitForFunction(n => document.querySelectorAll('.yx-thumb[data-act="img"]').length === n, IMAGES.length);
        const urls = {};
        for (const [n, w, h] of IMAGES) urls[n] = await png(t.page, w, h);
        const reads = {};
        for (const m of t.posted.filter(m => m.type === 'readContent')) reads[m.id.replace(/^.*\/(\w+)\.png$/, '$1')] = m.req;
        assert.deepEqual(Object.keys(reads).sort(), IMAGES.map(x => x[0]).sort(), 'one read per image');
        const answer = n => t.page.evaluate(([req, u]) => yahuiChat.content(req, {eof: true, size: 70, dataUrl: u}), [reads[n], urls[n]]);
        for (const [n] of IMAGES) if (!LATE.includes(n)) await answer(n);

        /** Waits for image i drawn, then: its centre against the stage's, and its size against the fit. */
        const check = async (i, why) => {
          const [n, w, h] = IMAGES[i];
          await t.page.waitForFunction(([i, w, h]) => { const v = JSON.parse(yahuiChat.imageViewer()); return v.open && v.i === i && v.natural && v.natural.w === w && v.natural.h === h; }, [i, w, h]);
          await t.frame();
          const m = await t.page.evaluate(() => {
            const s = document.querySelector('#imgview .imgv-st').getBoundingClientRect(), r = document.querySelector('#imgview img').getBoundingClientRect();
            return {dx: r.left + r.width / 2 - (s.left + s.width / 2), dy: r.top + r.height / 2 - (s.top + s.height / 2), w: r.width, h: r.height, sw: s.width, sh: s.height};
          });
          const at = `${n} (${w}×${h}) in ${Math.round(m.sw)}×${Math.round(m.sh)}, ${why}`;
          assert.ok(Math.abs(m.dx) <= 1 && Math.abs(m.dy) <= 1, `${at}: centred (off by ${m.dx.toFixed(1)}, ${m.dy.toFixed(1)})`);
          const fit = Math.min(1, m.sw / w, m.sh / h);
          assert.ok(Math.abs(m.w - w * fit) <= 1 && Math.abs(m.h - h * fit) <= 1, `${at}: fitted (${m.w.toFixed(1)}×${m.h.toFixed(1)}, want ${(w * fit).toFixed(1)}×${(h * fit).toFixed(1)})`);
        };

        // Opened before its read is answered: drawn when it arrives.
        await t.page.click('.yx-thumb[data-act="img"] >> nth=0');
        assert.equal(JSON.parse(await t.page.evaluate(() => yahuiChat.imageViewer())).natural, null, 'nothing to draw yet');
        await answer('wide');
        await check(0, 'read after the viewer opened');
        // › through the rest; `screenshot` is read once the viewer is on it.
        for (let i = 1; i < IMAGES.length; i++) {
          await t.page.click('#imgview [data-iv="next"]');
          if (LATE.includes(IMAGES[i][0])) await answer(IMAGES[i][0]);
          await check(i, 'stepped to with ›');
        }
        for (let i = IMAGES.length - 2; i >= 2; i--) {
          await t.page.click('#imgview [data-iv="prev"]');
          await check(i, 'stepped back with ‹');
        }
        // On `square` (larger than every pane): the sidebar shown (a narrower pane), then hidden again.
        const i = 2;
        for (const width of [Math.round(pane.width * 0.75), pane.width]) {
          await t.page.setViewportSize({width, height: pane.height});
          await t.frame();
          const m = await t.page.evaluate(() => {
            const s = document.querySelector('#imgview .imgv-st').getBoundingClientRect(), r = document.querySelector('#imgview img').getBoundingClientRect();
            return {dx: r.left + r.width / 2 - (s.left + s.width / 2), dy: r.top + r.height / 2 - (s.top + s.height / 2)};
          });
          assert.ok(Math.abs(m.dx) <= 1 && Math.abs(m.dy) <= 1, `${IMAGES[i][0]} after the pane became ${width} wide: centred (off by ${m.dx.toFixed(1)}, ${m.dy.toFixed(1)})`);
        }
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}
