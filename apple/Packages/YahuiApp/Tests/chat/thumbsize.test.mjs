// node --test apple/Packages/YahuiApp/Tests/chat/thumbsize.test.mjs
// An image's thumbnail (a message's image, a Markdown image in an answer) is
// the image's own shape (at most 160 px high, at most the column wide), not a
// fixed square with empty space beside a wide or a tall picture; until the
// image is read, the stand-in keeps the 72 px square. An image smaller than
// that square in both directions stays centred in it at its own size; one
// smaller in only one direction (40×160) hugs. CONSTRUCTED data, Chromium and
// WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SHOTS = [['wide', 400, 100], ['tall', 100, 400], ['narrow', 40, 160], ['small', 60, 30]];

/** The thumbnails `sel` (one per shot, read as `att:<path(name)>`): stand-in squares, then, once the
 * host answers each read with an image of that shape, the box that fits it. */
async function checkThumbs(t, sel, path) {
  await t.page.waitForFunction(sel => document.querySelectorAll(sel).length === 4, sel);
  const boxes = () => t.page.evaluate(sel => [...document.querySelectorAll(sel)].map(el => {
    const r = el.getBoundingClientRect(), i = el.querySelector('img'), ir = i && i.getBoundingClientRect();
    return {w: r.width, h: r.height, img: ir && {w: ir.width, h: ir.height, dx: (ir.left + ir.right - r.left - r.right) / 2, dy: (ir.top + ir.bottom - r.top - r.bottom) / 2}};
  }), sel);
  // Before the reads answer: the stand-in squares (72 px and the 1 px border).
  assert.deepEqual((await boxes()).map(b => [Math.round(b.w), Math.round(b.h)]), [[74, 74], [74, 74], [74, 74], [74, 74]], 'stand-ins');
  const reads = t.posted.filter(m => m.type === 'readContent' && m.id.startsWith('att:'));
  for (const [n, w, h] of SHOTS) {
    const r = reads.find(m => m.id === 'att:' + path(n));
    assert.ok(r, `${n} is read`);
    await t.page.evaluate(([req, w, h]) => {
      const cv = document.createElement('canvas'); cv.width = w; cv.height = h;
      const g = cv.getContext('2d'); g.fillStyle = '#3a7'; g.fillRect(0, 0, w, h);
      yahuiChat.content(req, {eof: true, size: 900, dataUrl: cv.toDataURL('image/png')});
    }, [r.req, w, h]);
  }
  // Each image, once loaded, is marked with how its box fits it.
  await t.page.waitForFunction(sel => [...document.querySelectorAll(sel)].filter(el => el.querySelector('img[data-fit]')).length === 4, sel);
  await t.frame();
  const b = await boxes();
  for (let k = 0; k < SHOTS.length; k++) {
    const [n, w, h] = SHOTS[k], x = b[k];
    const want = Math.min(1, 160 / h);
    assert.ok(Math.abs(x.img.w - w * want) <= 1 && Math.abs(x.img.h - h * want) <= 1, `${n}: the image at its shape, ${JSON.stringify(x.img)}`);
    if (w < 72 && h < 72) {
      // Smaller than the square both ways: the 72 px square (and its 1 px border), the image centred in it.
      assert.ok(Math.abs(x.w - 74) <= 0.5 && Math.abs(x.h - 74) <= 0.5, `${n}: the 72 px square, ${JSON.stringify(x)}`);
      assert.ok(Math.abs(x.img.dx) <= 1 && Math.abs(x.img.dy) <= 1, `${n}: the image centred, ${JSON.stringify(x)}`);
    } else {
      // The box is the image and its 1 px border: no empty space beside it.
      assert.ok(Math.abs(x.w - x.img.w) <= 2.5 && Math.abs(x.h - x.img.h) <= 2.5, `${n}: the thumbnail hugs the image, ${JSON.stringify(x)}`);
    }
    assert.ok(x.h <= 162.5, `${n}: at most 160 px high`);
  }
}

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: a message image's thumbnail fits the image, up to 160 px high; a small one sits in the 72 px square`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 800, height: 800});
    try {
      const c = longConversation(1);
      const path = n => `/h/.yahui/attachments/${n}/${n}.png`;
      c.items.push({id: 'u9', kind: 'user_message', turn_id: 'T0', position: '99999', revision: '1', blocks: [{type: 'text', body: {text: 'these four'}},
        ...SHOTS.map(([n]) => ({type: 'image', name: n + '.png', size: 900, mime: 'image/png', path: path(n), attachment_id: n}))]});
      await load(t.page, c);
      await t.page.evaluate(() => yahuiChat.reveal('u9'));
      await checkThumbs(t, '.node-user .yx-thumb[data-act="img"]', path);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a Markdown image's thumbnail follows the same rule`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 800, height: 800});
    try {
      const path = n => `/work/app/out/${n}.png`;
      await load(t.page, {
        info: {cwd: '/work/app'},
        items: [
          {id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', blocks: [{type: 'text', body: {text: 'Plot them'}}]},
          {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, turn_id: 'T1', position: '512', revision: '1',
            blocks: [{type: 'text', body: {text: 'The plots:\n\n' + SHOTS.map(([n]) => `![${n}](out/${n}.png)`).join('\n\n')}}]},
        ],
        turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
      });
      await checkThumbs(t, '.ans .mdimg-l .yx-thumb[data-act="img"]', path);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// While an image is read its thumbnail is a box with a light shimmer (it was only a flat colour), the size the
// thumbnail will take: the image's shape when the record says its size, else the square. When the read answers,
// the image takes its place in the same box; a failed read's stand-in fill or the no-longer-available notice
// replaces it, and the shimmer ends. In light and dark; still under Reduce Motion.
const ref = id => ({id, version: 'l', size: 70, mime: 'image/png'});
const LOADS = [
  {n: 'wide', w: 400, h: 100, dims: true}, {n: 'tall', w: 100, h: 400, dims: true}, {n: 'plain', w: 300, h: 200},
  {n: 'broken', answer: {error: 'not an image'}}, {n: 'gone', answer: {error: 'no longer available', gone: true}},
];
function loading() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    info: {cwd: '/work/app'},
    items: [
      at({id: 'u1', kind: 'user_message', blocks: [{type: 'text', body: {text: 'Look at these'}},
        ...LOADS.map(x => Object.assign({type: 'image', name: x.n + '.png', mime: 'image/png', content: ref('c-' + x.n)}, x.dims ? {width: x.w, height: x.h} : {}))]}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: [{type: 'text', body: {text: 'The plot:\n\n![plot](out/plot.png)'}}]}),
    ],
    turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
  };
}
/** Every thumbnail (the user's five, then the answer's Markdown image): its box, what it holds, the shimmer. */
const states = page => page.evaluate(() => [...document.querySelectorAll('.yx-thumb[data-act="img"], .img-gone')].map(el => {
  const r = el.getBoundingClientRect(), l = el.querySelector('.img-l'), cs = l && getComputedStyle(l);
  return {box: [Math.round(r.width), Math.round(r.height)], busy: el.getAttribute('aria-busy'), img: !!el.querySelector('img'), fill: !!el.querySelector('.img-a'),
    gone: el.classList.contains('img-gone'), shimmer: l ? {bg: cs.backgroundImage.startsWith('linear-gradient'), moves: l.getAnimations().some(a => a.animationName === 'skel')} : null};
}));

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: an image being read is a box with a light shimmer the size its thumbnail will take; the image, a failed read's fill or the notice replaces it`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900, height: 900});
    try {
      await load(t.page, loading());
      await t.page.waitForFunction(() => document.querySelectorAll('.yx-thumb[data-act="img"]').length === 6);
      await t.frame();
      const before = await states(t.page);
      for (const [i, s] of before.entries()) {
        assert.equal(s.busy, 'true', `${i}: being read`);
        assert.deepEqual(s.shimmer, {bg: true, moves: true}, `${i}: the shimmer, not a flat colour`);
        assert.ok(!s.fill && !s.img, `${i}: no stand-in fill, no image yet`);
      }
      // The size it will take: the image's shape (at most 160 px high) and the 1 px border; else the 72 px square.
      assert.deepEqual(before.map(s => s.box), [[402, 102], [42, 162], [74, 74], [74, 74], [74, 74], [74, 74]]);
      for (const theme of ['dark', 'light']) {
        await t.page.evaluate(th => yahuiChat.setTheme(th), theme);
        const s = await t.page.evaluate(() => { const l = document.querySelector('.img-l'); const cs = getComputedStyle(l); return {bg: cs.backgroundImage, under: getComputedStyle(l.parentElement).backgroundColor}; });
        assert.match(s.bg, /^linear-gradient\(90deg, rgba\(136, 136, 136, 0\.13/, `${theme}: the neutral shimmer over ${s.under}`);
      }
      // The host answers: the images (of their shapes), a failed read, an image whose bytes are gone; the plot fails.
      const reads = t.posted.filter(m => m.type === 'readContent');
      for (const x of LOADS) {
        const m = reads.find(r => r.id === 'c-' + x.n);
        await t.page.evaluate(([req, x]) => {
          let r = x.answer;
          if (!r) { const cv = document.createElement('canvas'); cv.width = x.w; cv.height = x.h; cv.getContext('2d').fillRect(0, 0, x.w, x.h); r = {eof: true, size: 900, dataUrl: cv.toDataURL('image/png')}; }
          yahuiChat.content(req, r);
        }, [m.req, x]);
      }
      const plot = reads.find(r => r.id === 'att:/work/app/out/plot.png');
      await t.page.evaluate(req => yahuiChat.content(req, {error: 'not found'}), plot.req);
      await t.page.waitForFunction(() => document.querySelectorAll('.yx-thumb img[data-fit]').length === 3 && !document.querySelector('.img-l'));
      await t.frame();
      const after = await states(t.page);
      assert.deepEqual(after.map(s => [s.img, s.fill, s.gone, s.busy, s.shimmer]),
        [[true, false, false, null, null], [true, false, false, null, null], [true, false, false, null, null],
          [false, true, false, null, null], [false, false, true, null, null], [false, true, false, null, null]], JSON.stringify(after));
      // The images with their size in the record took the box their loading one had: nothing moved.
      assert.deepEqual(after.slice(0, 2).map(s => s.box), before.slice(0, 2).map(s => s.box));
      assert.equal(await t.page.evaluate(() => document.getAnimations().filter(a => a.animationName === 'skel').length), 0, 'the shimmer ended');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: Reduce Motion: the loading box keeps its light fill and does not move`, {skip: sk}, async () => {
    const t = await openPage({engine, media: {reducedMotion: 'reduce'}});
    try {
      await load(t.page, loading());
      await t.page.waitForFunction(() => document.querySelectorAll('.yx-thumb .img-l').length === 6);
      const s = await states(t.page);
      assert.ok(s.every(x => x.shimmer && x.shimmer.bg && !x.shimmer.moves), JSON.stringify(s));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// An image named only by its file has no size in the record, so its loading box starts as the square. The host's
// read states the size with the image's first chunk (`contentSize`, before the rest of the image comes), and the box
// takes the image's shape: a message's image and a Markdown image alike. The image, once read, takes that same box,
// so nothing moves. A block's own size wins over the read's; a size said after the image came changes nothing.
// CONSTRUCTED data, the host faked; Chromium and WebKit.
const SIZED = [
  {n: 'a', w: 400, h: 100}, {n: 'b', w: 100, h: 400},
  // Its block says 400×100; the read says another size.
  {n: 'c', w: 400, h: 100, own: true, said: [100, 400]},
];
function pathImages() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    info: {cwd: '/work/app'},
    items: [
      at({id: 'u1', kind: 'user_message', blocks: [{type: 'text', body: {text: 'Look at these'}},
        ...SIZED.map(x => Object.assign({type: 'image', path: `/work/app/${x.n}.png`, name: x.n + '.png'}, x.own ? {width: x.w, height: x.h} : {}))]}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: [{type: 'text', body: {text: 'The plot:\n\n![plot](out/plot.png)'}}]}),
    ],
    turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
  };
}
/** Every thumbnail (the user's three, then the answer's Markdown image): its rect, whether it is being read, whether
 *  it holds the image. */
const rects = page => page.evaluate(() => [...document.querySelectorAll('.yx-thumb[data-act="img"]')].map(el => {
  const r = el.getBoundingClientRect();
  return {rect: [r.left, r.top, r.width, r.height].map(Math.round), busy: el.getAttribute('aria-busy') === 'true', img: !!el.querySelector('img')};
}));
const boxOf = s => s.rect.slice(2);
/** Until the rows stand still: the list slides the rows a change moved, a frame or two after it drew them, so the
 *  thumbnails' rects the same for three frames with nothing sliding (the loading shimmer runs on); at most 2 s. */
const still = t => t.page.evaluate(() => new Promise(done => {
  let last = null, same = 0, n = 0;
  const tick = () => {
    const now = JSON.stringify([...document.querySelectorAll('.yx-thumb[data-act="img"]')].map(el => { const r = el.getBoundingClientRect(); return [r.left, r.top, r.width, r.height]; }));
    const sliding = document.getAnimations().some(a => a.animationName !== 'skel' && a.playState === 'running');
    same = !sliding && now === last ? same + 1 : 0; last = now;
    if (same >= 3 || ++n > 120) done(); else requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
}));

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: an image named only by its file takes its shape when its read states the size, before the image comes; the image keeps that box`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900, height: 900});
    try {
      await load(t.page, pathImages());
      await t.page.waitForFunction(() => document.querySelectorAll('.yx-thumb .img-l').length === 4);
      await still(t);
      // Asked, no answer yet: the 72 px square and its 1 px border, but for the block that says its own size.
      assert.deepEqual((await rects(t.page)).map(boxOf), [[74, 74], [74, 74], [402, 102], [74, 74]], 'before the size');
      const reads = t.posted.filter(m => m.type === 'readContent');
      const req = path => { const m = reads.find(r => r.id === 'att:' + path); assert.ok(m, `${path} is read`); return m.req; };
      const all = [...SIZED.map(x => ({path: `/work/app/${x.n}.png`, w: x.w, h: x.h, said: x.said || [x.w, x.h]})),
        {path: '/work/app/out/plot.png', w: 300, h: 200, said: [300, 200]}];
      // The first chunks state the sizes.
      for (const x of all) await t.page.evaluate(([req, w, h]) => yahuiChat.contentSize(req, {width: w, height: h}), [req(x.path), ...x.said]);
      await still(t);
      const sized = await rects(t.page);
      // The image's shape (at most 160 px high) and the border; the block's own size stays.
      assert.deepEqual(sized.map(boxOf), [[402, 102], [42, 162], [402, 102], [242, 162]], 'the size the read stated');
      assert.ok(sized.every(s => s.busy && !s.img), `still being read: ${JSON.stringify(sized)}`);
      // The rest of each image comes: it takes the box it had.
      for (const x of all) {
        await t.page.evaluate(([req, w, h]) => {
          const cv = document.createElement('canvas'); cv.width = w; cv.height = h;
          cv.getContext('2d').fillRect(0, 0, w, h);
          yahuiChat.content(req, {eof: true, size: 900, dataUrl: cv.toDataURL('image/png')});
        }, [req(x.path), x.w, x.h]);
      }
      await t.page.waitForFunction(() => document.querySelectorAll('.yx-thumb img[data-fit]').length === 4 && !document.querySelector('.img-l'));
      await still(t);
      const loaded = await rects(t.page);
      assert.ok(loaded.every(s => !s.busy && s.img), JSON.stringify(loaded));
      assert.deepEqual(loaded.map(s => s.rect), sized.map(s => s.rect), 'the same rect once the image came');
      // A size said after the image came changes nothing.
      await t.page.evaluate(req => yahuiChat.contentSize(req, {width: 100, height: 400}), req('/work/app/a.png'));
      await still(t);
      assert.deepEqual((await rects(t.page)).map(s => s.rect), loaded.map(s => s.rect), 'a size after the image');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
