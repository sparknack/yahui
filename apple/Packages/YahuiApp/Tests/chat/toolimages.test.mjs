// node --test apple/Packages/YahuiApp/Tests/chat/toolimages.test.mjs
// A tool result's images (`tool_call.images`, 03.03 §4) are drawn with the
// thumbnails of message image blocks: after the result's text in the
// expanded row; a collapsed image read (a read row whose media is an image)
// shows its first image under the row; a collapsed row of another kind
// reads nothing. An image by reference is read with its type; one named
// only by its file is read through the controlled read (`att:<path>`) up to
// the thumbnail cap; one without data is the stand-in fill and opens
// nothing; one over the cap is not read for a thumbnail. A click opens the
// image viewer, whose ← → walk the conversation's images in order, tool
// images included. A Markdown image naming a file a tool result's image
// named is read like an attachment's (the host reads that file in the link
// scope too). Constructed protocol data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=';
const MB = 1024 * 1024;
const AFTER = '/work/app/out/after.png';
const text = s => [{type: 'text', body: {text: s}}];
const ref = (id, mime = 'image/png', size = 70) => ({id, version: 'g', size, mime});

function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  const tool = (id, x) => at(Object.assign({id, kind: 'tool_call', state: 'succeeded', call_id: 'k' + id, locations: [], duration_ms: 30}, x));
  return {
    info: {cwd: '/work/app'},
    items: [
      at({id: 'u1', kind: 'user_message', blocks: [...text('Check the login screen'), {type: 'image', name: 'mine.png', mime: 'image/png', content: ref('cU')}]}),
      // An image read: no text, one image by reference.
      tool('c1', {name: 'Read', tool_kind: 'read', display: {type: 'read', path: '/work/app/docs/login.png', media: 'image'},
        images: [{content: ref('cR'), mime: 'image/png', width: 2, height: 2}]}),
      // A command whose result returned text and images: by reference (PNG, JPEG), one without data, one over the cap.
      tool('c2', {name: 'exec_command', tool_kind: 'execute', display: {type: 'shell', command: 'npm run shots', exit_code: 0}, output: {text: 'Saved 2 screenshots'},
        images: [{content: ref('cA'), mime: 'image/png'}, {content: ref('cB', 'image/jpeg'), mime: 'image/jpeg'}, {mime: 'image/webp'}, {content: ref('cBig', 'image/png', 5 * MB), mime: 'image/png'}]}),
      // A viewed image named only by its file.
      tool('c3', {name: 'view_image', tool_kind: 'read', display: {type: 'read', path: AFTER, media: 'image'}, images: [{path: AFTER}]}),
      // Another tool: input, output, then its image.
      tool('c4', {name: 'screenshot', tool_kind: 'other', input: {text: '{"url":"https://app.example.com"}'}, output: {text: 'Captured'}, images: [{content: ref('cM'), mime: 'image/png'}]}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: [...text('Fixed.'), {type: 'image', name: 'result.png', mime: 'image/png', content: ref('cZ')}]}),
    ],
    turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 4000}],
  };
}

/** Opens the page on the conversation with its work fold open. */
async function opened(engine) {
  const t = await openPage({engine, width: 820, height: 1000});
  await load(t.page, conversation());
  await t.frame();
  await t.page.click('.wk-h');
  await t.page.waitForSelector('.wk-r[data-target="c1"]');
  return t;
}
const reads = t => t.posted.filter(m => m.type === 'readContent');
const readOf = (t, id) => reads(t).filter(m => m.id === id);
/** Answers every read not answered yet with a PNG. */
async function answerAll(t) {
  for (const m of reads(t).filter(m => !m.answered)) {
    m.answered = true;
    await t.page.evaluate(([req, u]) => yahuiChat.content(req, {eof: true, size: 70, dataUrl: u}), [m.req, PNG]);
  }
  await t.frame();
}
/** The thumbnails of a tool row's item (its peek or its detail): [target, has an image]. */
const thumbsOf = (t, id) => t.page.evaluate(id => {
  const row = document.querySelector(`.wk-r[data-target="${id}"]`);
  const out = [];
  for (let el = row.nextElementSibling; el && !el.classList.contains('wk-r'); el = el.nextElementSibling)
    for (const th of el.querySelectorAll('.yx-thumb')) out.push([th.dataset.target, !!th.querySelector('img'), th.querySelector('.img-a') ? 'stand-in' : '']);
  return out;
}, id);

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: collapsed, an image read shows its first image under the row; other rows read nothing`, {skip: sk}, async () => {
    const t = await opened(engine);
    try {
      // The image reads (by reference and by file) peek; the command and the other tool do not.
      assert.equal(await t.page.locator('.wk-peek').count(), 2);
      for (const id of ['c1', 'c3']) assert.equal(await t.page.evaluate(id => document.querySelector(`.wk-r[data-target="${id}"]`).nextElementSibling.className, id), 'wk-peek', id);
      assert.deepEqual(await thumbsOf(t, 'c2'), []);
      assert.deepEqual(await thumbsOf(t, 'c4'), []);
      // Read: the image by reference with its type, no cap; the file through the controlled read, capped.
      const r = readOf(t, 'cR');
      assert.equal(r.length, 1);
      assert.equal(r[0].as, 'dataurl');
      assert.equal(r[0].mime, 'image/png');
      assert.equal(r[0].cap, undefined);
      const a = readOf(t, 'att:' + AFTER);
      assert.equal(a.length, 1);
      assert.equal(a[0].as, 'dataurl');
      assert.equal(a[0].cap, 4 * MB, 'a file of unknown size: the thumbnail cap');
      // Collapsed rows of other kinds: their images are not read.
      for (const id of ['cA', 'cB', 'cBig', 'cM']) assert.deepEqual(readOf(t, id), [], id);
      // Answered: drawn as message thumbnails, named by the file read.
      await answerAll(t);
      await t.page.waitForFunction(() => document.querySelectorAll('.wk-peek .yx-thumb img').length === 2);
      assert.deepEqual(await thumbsOf(t, 'c1'), [['cR@g', true, '']]);
      assert.deepEqual(await thumbsOf(t, 'c3'), [['att:' + AFTER + '@a', true, '']]);
      assert.equal(await t.page.getAttribute('.wk-peek .yx-thumb[data-target="cR@g"]', 'aria-label'), 'Open image login.png');
      assert.equal(await t.page.getAttribute(`.wk-peek .yx-thumb[data-target="att:${AFTER}@a"]`, 'aria-label'), 'Open image after.png');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: expanded, the images follow the result's text; without data a stand-in, over the cap not read`, {skip: sk}, async () => {
    const t = await opened(engine);
    try {
      await t.page.click('.wk-r[data-target="c2"]');
      await t.page.waitForSelector('.wk-d .timgs');
      // After the tool terminal (the output text), in record order.
      assert.ok(await t.page.evaluate(() => {
        const term = document.querySelector('.wk-d .yx-tterm'), imgs = document.querySelector('.wk-d .timgs');
        return !!(term.compareDocumentPosition(imgs) & Node.DOCUMENT_POSITION_FOLLOWING);
      }), 'images after the output');
      await answerAll(t);
      await t.page.waitForFunction(() => document.querySelectorAll('.wk-d .timgs img').length === 2);
      assert.deepEqual(await thumbsOf(t, 'c2'), [['cA@g', true, ''], ['cB@g', true, ''], ['', false, 'stand-in'], ['cBig@g', false, 'stand-in']]);
      assert.equal(readOf(t, 'cB')[0].mime, 'image/jpeg', 'read with its own type');
      assert.deepEqual(readOf(t, 'cBig'), [], 'over the thumbnail cap: not read for a thumbnail');
      // Without data: opens nothing.
      await t.page.click('.wk-d .yx-thumb[data-target=""]');
      assert.equal(JSON.parse(await t.page.evaluate(() => yahuiChat.imageViewer())).open, false);

      // Another tool: the image after the output, in the same box.
      await t.page.click('.wk-r[data-target="c4"]');
      await t.page.waitForFunction(() => document.querySelectorAll('.wk-d').length === 2);
      await answerAll(t);
      const secs = await t.page.evaluate(() => [...document.querySelectorAll('.wk-r[data-target="c4"] + .wk-d .gb > .sec')].map(s => s.querySelector('.timgs') ? 'images' : s.querySelector('.lab').textContent.trim()));
      assert.deepEqual(secs, ['Input', 'Output', 'images']);

      // The image read expanded: its image in the read's box, no longer under the row; collapsed again, it peeks again.
      await t.page.click('.wk-r[data-target="c1"]');
      await t.page.waitForSelector('.wk-r[data-target="c1"] + .wk-d .gb .sec .timgs');
      assert.equal(await t.page.locator('.wk-peek').count(), 1);
      assert.deepEqual(await thumbsOf(t, 'c1'), [['cR@g', true, '']]);
      await t.page.click('.wk-r[data-target="c1"]');
      await t.page.waitForFunction(() => document.querySelectorAll('.wk-peek').length === 2);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a tool image opens the viewer; ← → walk the conversation's images, tool images included`, {skip: sk}, async () => {
    const t = await opened(engine);
    try {
      await t.page.click('.wk-r[data-target="c2"]');
      await t.page.click('.wk-r[data-target="c4"]');
      await t.page.waitForFunction(() => document.querySelectorAll('.wk-d').length === 2);
      await answerAll(t);
      const at = async () => (await t.page.textContent('#imgview .imgv-n')).trim();
      // The second image of the command's result: after the prompt's image, the read, and the command's first.
      await t.page.click('.wk-d .yx-thumb[data-target="cB@g"]');
      await t.page.waitForSelector('#imgview:not([hidden])');
      assert.equal(await at(), 'Image · 4 of 8');
      const order = ['mine.png', 'login.png', 'Image', 'Image', 'Image', 'after.png', 'Image', 'result.png'];
      for (let i = 5; i <= 8; i++) {
        await t.page.keyboard.press('ArrowRight');
        assert.equal(await at(), `${order[i - 1]} · ${i} of 8`);
      }
      // The one over the cap was passed: the viewer read it whole.
      assert.equal(readOf(t, 'cBig').length, 1);
      assert.equal(readOf(t, 'cBig')[0].cap, undefined);
      for (let i = 7; i >= 1; i--) {
        await t.page.keyboard.press('ArrowLeft');
        assert.equal(await at(), `${order[i - 1]} · ${i} of 8`);
      }
      await t.page.keyboard.press('Escape');
      // The image read's own thumbnail under its row.
      await t.page.click('.wk-peek .yx-thumb[data-target="cR@g"]');
      await t.page.waitForSelector('#imgview:not([hidden])');
      assert.equal(await at(), 'login.png · 2 of 8');
      await t.page.waitForFunction(() => JSON.parse(yahuiChat.imageViewer()).natural);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a Markdown image of a file a tool result's image named is a thumbnail; another file outside is read too and stays a link when its read fails`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 820, height: 700});
    try {
      let p = 0;
      const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
      await load(t.page, {info: {cwd: '/work/app'}, turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}], items: [
        at({id: 'u1', kind: 'user_message', blocks: text('Look at it')}),
        at({id: 'c1', kind: 'tool_call', name: 'view_image', tool_kind: 'read', state: 'succeeded', call_id: 'k1', locations: [],
          display: {type: 'read', path: '/elsewhere/viewed.png', media: 'image'}, images: [{path: '/elsewhere/viewed.png'}]}),
        at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Seen: ![viewed](/elsewhere/viewed.png)\n\nNot seen: ![other](/elsewhere/other.png)')}),
      ]});
      await t.page.waitForSelector('.ans .mdimg-l .yx-thumb[data-path="/elsewhere/viewed.png"]');
      await t.page.waitForSelector('.ans .mdimg-l .yx-thumb[data-path="/elsewhere/other.png"]');
      assert.deepEqual([...new Set(reads(t).map(m => m.id))].sort(), ['att:/elsewhere/other.png', 'att:/elsewhere/viewed.png']);
      // The other file is missing: the link it was written as, no notice.
      for (const m of reads(t).filter(m => m.id === 'att:/elsewhere/other.png')) await t.page.evaluate(([req]) => yahuiChat.content(req, {error: 'no longer available', gone: true}), [m.req]);
      await t.page.waitForSelector('.ans a.lk-local[data-path="/elsewhere/other.png"]');
      assert.equal(await t.page.locator('.ans .img-gone').count(), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
