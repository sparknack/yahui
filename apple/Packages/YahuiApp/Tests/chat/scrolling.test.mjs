// node --test apple/Packages/YahuiApp/Tests/chat/scrolling.test.mjs
// Jump to latest and the scroll bars in the page (headless Chromium):
// - the button shows only once the view is half a screen or more above the
//   bottom, and its glyph is centred in the circle (1x and 2x);
// - scroll bars: only a thumb, no track, shown while the user scrolls and
//   gone shortly after; the view following the bottom by itself shows none.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip} from './pagekit.mjs';

async function setUp(o) {
  const t = await openPage(o);
  await load(t.page, longConversation(30));
  await t.frame();
  return t;
}
const pill = page => page.evaluate(() => { const b = document.getElementById('latest'); return !b.hidden && getComputedStyle(b).display !== 'none'; });

test('Jump to latest shows only half a screen or more above the bottom', {skip}, async () => {
  const t = await setUp();
  const {page, dbg} = t;
  try {
    let d = await dbg();
    assert.equal(d.following, true);
    assert.equal(await pill(page), false);
    const view = d.clientHeight;
    // A little up: not following any more, but the button stays hidden.
    await page.mouse.move(400, 300);
    await page.mouse.wheel(0, -Math.round(view * 0.3));
    await page.waitForTimeout(250);
    d = await dbg();
    const dist = d.scrollHeight - d.scrollTop - d.clientHeight;
    assert.ok(dist > 30 && dist < view / 2, `scrolled up ${dist}px`);
    assert.equal(d.following, false);
    assert.equal(await pill(page), false, 'hidden under half a screen');
    // Past half a screen: shown.
    await page.mouse.wheel(0, -Math.round(view * 0.4));
    await page.waitForTimeout(250);
    d = await dbg();
    assert.ok(d.scrollHeight - d.scrollTop - d.clientHeight >= view / 2);
    assert.equal(await pill(page), true, 'shown at half a screen');
    // Back down under the threshold: hidden again; the button still jumps.
    await page.mouse.wheel(0, Math.round(view * 0.3));
    await page.waitForTimeout(250);
    assert.equal(await pill(page), false);
    await page.evaluate(() => yahuiChat.scrollBy(-2000));
    await t.frame();
    assert.equal(await pill(page), true);
    await page.click('#latest');
    d = await dbg();
    assert.equal(d.following, true);
    assert.equal(await pill(page), false);
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

for (const scale of [1, 2]) {
  test(`the glyph is centred in the circle at ${scale}x`, {skip}, async () => {
    const t = await setUp({scale, width: 801});
    const {page} = t;
    try {
      await page.evaluate(() => yahuiChat.scrollBy(-3000));
      await t.frame();
      assert.equal(await pill(page), true);
      const g = await page.evaluate(() => {
        const b = document.getElementById('latest'), r = b.getBoundingClientRect(), cs = getComputedStyle(b), bs = getComputedStyle(b, '::before');
        return {x: r.x, y: r.y, w: r.width, h: r.height, bw: parseFloat(cs.borderLeftWidth), before: {pos: bs.position, w: bs.width, h: bs.height, mask: bs.webkitMaskSize || bs.maskSize, transform: cs.transform}};
      });
      // Whole device pixels: no fractional translate blurring it at 1x.
      assert.equal(g.before.transform, 'none');
      assert.equal(Math.round(g.x * scale), g.x * scale, `left edge on a device pixel (${g.x})`);
      assert.equal(g.w, g.h, 'a circle');
      // Pixels: the glyph's ink is centred within half a device pixel.
      // Nothing behind the glass: the transcript hidden for the shot.
      await page.addStyleTag({content: '#scroller { visibility: hidden !important; }'});
      const png = await page.screenshot({clip: {x: g.x, y: g.y, width: g.w, height: g.h}});
      const ink = await page.evaluate(async ([b64, scale]) => {
        const img = new Image(); img.src = 'data:image/png;base64,' + b64; await img.decode();
        const c = document.createElement('canvas'); c.width = img.width; c.height = img.height;
        const x = c.getContext('2d'); x.drawImage(img, 0, 0);
        const d = x.getImageData(0, 0, c.width, c.height).data;
        // The glyph is the darkest ink inside the circle (the border is a light hairline).
        let sx = 0, sy = 0, n = 0;
        const border = 3 * scale;
        for (let yy = border; yy < c.height - border; yy++) for (let xx = border; xx < c.width - border; xx++) {
          const i = (yy * c.width + xx) * 4, lum = (d[i] + d[i + 1] + d[i + 2]) / 3;
          const w = Math.max(0, 140 - lum);
          if (w > 0) { sx += xx * w; sy += yy * w; n += w; }
        }
        return {cx: sx / n, cy: sy / n, w: c.width, h: c.height};
      }, [png.toString('base64'), scale]);
      const dx = ink.cx - (ink.w - 1) / 2, dy = ink.cy - (ink.h - 1) / 2;
      assert.ok(Math.abs(dx) <= 0.6 && Math.abs(dy) <= 0.6, `glyph centre off by (${dx.toFixed(2)}, ${dy.toFixed(2)}) device px`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

test('scroll bars: a thumb only while the user scrolls, no track, gone after; none while following', {skip}, async () => {
  const t = await setUp();
  const {page} = t;
  try {
    const sb = () => page.evaluate(() => {
      const s = document.getElementById('scroller');
      const thumb = getComputedStyle(s, '::-webkit-scrollbar-thumb').backgroundColor;
      const track = getComputedStyle(s, '::-webkit-scrollbar-track').backgroundColor;
      return {on: s.classList.contains('sb-on'), thumb: getComputedStyle(s).getPropertyValue('--sb-thumb').trim(), track, thumbBg: thumb};
    });
    // Pixels in the scroll bar's strip at the right edge (Chromium drawing the page's own scroll bar rules).
    const ink = async () => {
      const png = await page.screenshot({clip: {x: 789, y: 0, width: 11, height: 600}});
      return page.evaluate(async b64 => {
        const img = new Image(); img.src = 'data:image/png;base64,' + b64; await img.decode();
        const c = document.createElement('canvas'); c.width = img.width; c.height = img.height;
        const x = c.getContext('2d'); x.drawImage(img, 0, 0);
        const d = x.getImageData(0, 0, c.width, c.height).data;
        let n = 0; for (let i = 0; i < d.length; i += 4) if ((d[i] + d[i + 1] + d[i + 2]) / 3 < 200) n++;
        return n;
      }, png.toString('base64'));
    };
    let s = await sb();
    assert.equal(s.on, false);
    assert.equal(await ink(), 0, 'nothing drawn at rest: no thumb, no track');
    assert.match(s.thumb, /transparent|rgba\(0, 0, 0, 0\)/, 'no thumb at rest');
    assert.equal(s.track, 'rgba(0, 0, 0, 0)', 'no track');
    // Streaming at the bottom (the view following by itself): no scroll bar.
    for (let i = 0; i < 3; i++) {
      await page.evaluate(i => yahuiChat.apply({upserts: [JSON.stringify({id: 'x' + i, kind: 'notice', text: 'line ' + i + '\n'.repeat(3), position: String(1e6 + i), revision: '1'})]}), i);
      await t.frame();
    }
    assert.equal((await sb()).on, false, 'following the bottom shows no scroll bar');
    // The user scrolls: the thumb shows.
    await page.mouse.move(400, 300);
    await page.mouse.wheel(0, -300);
    await page.waitForTimeout(120);
    s = await sb();
    assert.equal(s.on, true);
    assert.doesNotMatch(s.thumb, /^transparent$|rgba\(0, 0, 0, 0\)/, `thumb shown (${s.thumb})`);
    assert.ok(await ink() > 40, 'the thumb is drawn while scrolling');
    // Shortly after scrolling stops: gone (the class at 500 ms, the fade after it).
    await page.waitForTimeout(1400);
    s = await sb();
    assert.equal(s.on, false);
    assert.match(s.thumb, /transparent|rgba\(0, 0, 0, 0\)|rgba\(\d+, \d+, \d+, 0\)/, `faded out (${s.thumb})`);
    assert.equal(await ink(), 0, 'nothing drawn once faded');
    // A nested scroller (the viewer, a code block) behaves the same; the page's own rule applies everywhere.
    const rule = await page.evaluate(() => [...document.styleSheets].some(ss => { try { return [...ss.cssRules].some(r => r.selectorText === '::-webkit-scrollbar-thumb'); } catch { return false; } }));
    assert.ok(rule, 'styled in the page, whatever the system setting');
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});
