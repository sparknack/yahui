// node --test apple/Packages/YahuiApp/Tests/chat/sentimages.test.mjs
// Images this device sent, shown at once (docs/01-overview/01.07 "Shown at once"): the host gives the send's
// attachments and its copies of their images (`yahuiChat.sentAttachments`) before the send's result. The send's
// row draws the images at once, in the order sent, with a host that never answers a read; when the record's
// user message arrives the same image elements move into it (no stand-in fill, no second copy, no read); a
// send of attachments only is matched to its message by its attachment ids; a smaller copy of a large image
// stands in for the thumbnail and the viewer still reads the file; a message from another device reads its
// images through the host as before. Constructed protocol data only. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null};
const POLICY = {maxBytes: 20 * 1024 * 1024, maxCount: 10};
const PNG1 = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=';
const PNG2 = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';
const P1 = '/h/.yahui/attachments/att_1/one.png', P2 = '/h/.yahui/attachments/att_2/two.png', P3 = '/h/.yahui/attachments/att_3/big.jpg';
const img = (id, name, path, size = 70) => ({type: 'image', name, size, mime: 'image/png', path, attachment_id: id});
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: 'look', receipt: 'pending', resolved: false, unseen: false}, x);

async function setUp(engine) {
  const t = await openPage({engine, width: 900, height: 800});
  const c = longConversation(2);
  c.live = {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks: []};
  c.capabilities = {available: ['prompt.submit'], unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  const attReads = () => posts('readContent').filter(m => String(m.id).startsWith('att:'));
  const ev = async (fn, a) => { await t.page.evaluate(fn, a); await t.frame(); };
  /** The images drawn in user messages: [row key, src, mark] (`mark`: set on an element by `markImages`). */
  const images = () => t.page.evaluate(() => [...document.querySelectorAll('#rows .node-user .yx-thumb img')]
    .map(i => [i.closest('.row').dataset.key, i.getAttribute('src'), i.__mark ?? null]));
  const markImages = () => t.page.evaluate(() => [...document.querySelectorAll('#rows .node-user .yx-thumb img')].forEach((i, n) => { i.__mark = n; }));
  /** From now on: whether a user message ever drew an image's stand-in fill or its loading box. */
  const watchFill = () => t.page.evaluate(() => {
    window.__fill = false;
    new MutationObserver(ms => { for (const m of ms) for (const n of m.addedNodes) if (n.nodeType === 1 && (n.matches('.img-a, .img-l') || n.querySelector('.node-user .img-a, .node-user .img-l'))) window.__fill = true; })
      .observe(document.getElementById('rows'), {childList: true, subtree: true});
  });
  /** The composer sends `text` with ready image chips; the host answers as ChatWebView does: the send's attachments
   *  and images first, the chips gone, then the entry and its result. */
  const send = async (text, blocks, images, id = 'c1') => {
    await ev(o => yahuiChat.setAttachments(o), {policy: POLICY, chips: blocks.map((b, i) => ({id: 'a' + i, name: b.name, size: b.size, sent: b.size, state: 'ready', thumb: (images[i] || {}).dataUrl}))});
    if (text) await t.page.fill('#composer-input', text);
    await t.page.press('#composer-input', 'Enter');
    await t.frame();
    assert.equal(posts('send').at(-1).attachments.length, blocks.length);
    await ev(o => yahuiChat.sentAttachments(o), {sends: [{commandId: id, blocks}], images});
    await ev(o => yahuiChat.setAttachments(o), {policy: POLICY, chips: []});
    await ev(o => yahuiChat.setOutbox(o), [entry({commandId: id, text, receipt: 'delivered'})]);
    await ev(r => yahuiChat.sendResult(r), {receipt: 'delivered', commandId: id});
  };
  return Object.assign(t, {posts, attReads, ev, images, markImages, watchFill, send});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: a sent message's images show at once, in order, and stay the same elements when the record arrives`, opts, async () => {
    const t = await setUp(engine);
    try {
      const blocks = [img('att_1', 'one.png', P1), img('att_2', 'two.png', P2)];
      await t.send('look', blocks, [{path: P1, dataUrl: PNG1, full: true}, {path: P2, dataUrl: PNG2, full: true}]);
      // The host never answers a read: the send's row draws both images from the copies, in the order sent.
      assert.deepEqual((await t.images()).map(x => x.slice(0, 2)), [['sent:c1', PNG1], ['sent:c1', PNG2]]);
      assert.match(await t.page.textContent('#rows .row[data-key="sent:c1"] .node-user'), /look/);
      assert.deepEqual(t.attReads(), [], 'nothing read back from the machine');
      await t.markImages();
      await t.watchFill();
      // The record: the user message with the same images (by path), and the entry gone.
      await t.ev(bs => {
        yahuiChat.apply({header: {}, upserts: [JSON.stringify({id: 'u9', kind: 'user_message', turn_id: 'T1', position: '99999', revision: '1',
          blocks: [{type: 'text', body: {text: 'look'}}, ...bs]})]});
        yahuiChat.setOutbox([]);
      }, blocks);
      await t.frame();
      assert.deepEqual(await t.images(), [['u9', PNG1, 0], ['u9', PNG2, 1]], 'the same two elements, now in the record, once each');
      assert.equal(await t.page.locator('#rows .row[data-key="sent:c1"]').count(), 0, 'the send\'s row gave way');
      assert.equal(await t.page.evaluate(() => window.__fill), false, 'never the stand-in fill');
      assert.deepEqual(t.attReads(), [], 'the record\'s images are not read back either');
      // Open the first: the viewer shows the copy (whole) without a read.
      await t.page.click('#rows .row[data-key="u9"] .yx-thumb[data-act="img"]');
      await t.page.waitForFunction(() => JSON.parse(yahuiChat.imageViewer()).open);
      assert.equal(await t.page.getAttribute('#imgview img', 'src'), PNG1);
      assert.deepEqual(t.attReads(), []);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a tiny image's thumbnail keeps the 72 px square around it, the image centred at its own size`, opts, async () => {
    const t = await setUp(engine);
    try {
      // A 2×2 PNG, as the iPhone UI test picks: its thumbnail was 4×4 (the image and its border), nothing to tap.
      const blocks = [img('att_1', 'one.png', P1)];
      await t.send('tiny', blocks, [{path: P1, dataUrl: PNG1, full: true}]);
      await t.ev(bs => {
        yahuiChat.apply({header: {}, upserts: [JSON.stringify({id: 'u9', kind: 'user_message', turn_id: 'T1', position: '99999', revision: '1',
          blocks: [{type: 'text', body: {text: 'tiny'}}, ...bs]})]});
        yahuiChat.setOutbox([]);
      }, blocks);
      await t.page.waitForFunction(() => document.querySelector('#rows .row[data-key="u9"] .yx-thumb img')?.complete);
      const m = await t.page.evaluate(() => {
        const th = document.querySelector('#rows .row[data-key="u9"] .yx-thumb'), i = th.querySelector('img');
        const a = th.getBoundingClientRect(), b = i.getBoundingClientRect();
        return {w: a.width, h: a.height, iw: b.width, ih: b.height, dx: (b.left + b.right) / 2 - (a.left + a.right) / 2, dy: (b.top + b.bottom) / 2 - (a.top + a.bottom) / 2};
      });
      assert.ok(m.w >= 72 && m.h >= 72, `the thumbnail is at least 72×72: ${JSON.stringify(m)}`);
      assert.deepEqual([m.iw, m.ih], [2, 2], 'the image at its own size, not stretched');
      assert.ok(Math.abs(m.dx) <= 1 && Math.abs(m.dy) <= 1, `the image centred: ${JSON.stringify(m)}`);
      // A tap in the square, away from the image itself, opens the viewer.
      const box = await t.page.locator('#rows .row[data-key="u9"] .yx-thumb').boundingBox();
      await t.page.mouse.click(box.x + 10, box.y + 10);
      await t.page.waitForFunction(() => JSON.parse(yahuiChat.imageViewer()).open);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: attachments only are matched by their ids; a smaller copy stands in; another device's images are read`, opts, async () => {
    const t = await setUp(engine);
    try {
      // A large image: the host's smaller copy (not whole).
      const blocks = [img('att_3', 'big.jpg', P3, 9 * 1024 * 1024)];
      await t.send('', blocks, [{path: P3, dataUrl: PNG2, full: false}]);
      assert.deepEqual((await t.images()).map(x => x.slice(0, 2)), [['sent:c1', PNG2]]);
      assert.equal(await t.page.locator('#rows .sent-att').count(), 0, 'its image, not "Sent with attachments"');
      await t.markImages();
      // Its record has no text: matched by the attachment id, drawn once.
      await t.ev(bs => {
        yahuiChat.apply({header: {}, upserts: [JSON.stringify({id: 'u9', kind: 'user_message', turn_id: 'T1', position: '99999', revision: '1', blocks: bs})]});
      }, blocks);
      await t.frame();
      assert.deepEqual(await t.images(), [['u9', PNG2, 0]], 'the entry still in the outbox, the record drawn once');
      assert.deepEqual(t.attReads(), []);
      // The viewer reads the file whole, showing the copy until then.
      await t.page.click('#rows .row[data-key="u9"] .yx-thumb[data-act="img"]');
      await t.page.waitForFunction(() => JSON.parse(yahuiChat.imageViewer()).open);
      assert.equal(await t.page.getAttribute('#imgview img', 'src'), PNG2);
      assert.deepEqual(t.attReads().map(m => [m.id, m.as]), [['att:' + P3, 'dataurl']]);
      await t.page.keyboard.press('Escape');

      // Another device's message: its image is read through the host.
      const other = '/h/.yahui/attachments/att_9/other.png';
      await t.ev(b => {
        yahuiChat.apply({header: {}, upserts: [JSON.stringify({id: 'u10', kind: 'user_message', turn_id: 'T1', position: '99999999', revision: '1',
          blocks: [{type: 'text', body: {text: 'from the Mac'}}, b]})]});
      }, img('att_9', 'other.png', other));
      await t.page.waitForFunction(() => document.querySelector('#rows .row[data-key="u10"] .yx-thumb[aria-busy] .img-l'));
      const reads = t.attReads().filter(m => m.id === 'att:' + other);
      assert.equal(reads.length, 1, 'read through the host');
      await t.ev(([req, png]) => yahuiChat.content(req, {eof: true, dataUrl: png}), [reads[0].req, PNG1]);
      await t.page.waitForFunction(p => [...document.querySelectorAll('#rows .row[data-key="u10"] .yx-thumb img')].some(i => i.getAttribute('src') === p), PNG1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
