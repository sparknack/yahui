// node --test apple/Packages/YahuiApp/Tests/chat/attachments.test.mjs
// Attachments in the composer (docs/01-overview/01.07): "+"
// only with a policy; chips (thumbnail or type, name, size, a progress ring,
// ×, an error with Retry); Send waits for uploads (Return queues it, Esc
// cancels); an attachments-only message; drop and paste with the limits
// checked first; the composer's height rule with the chips row; the phone's
// "+" menu. In the transcript: an attachment image read through the host,
// a file chip that opens the file viewer; the image viewer (zoom, step,
// close). And localhost links of another machine (01.06): the hover and
// the menu.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
const POLICY = {maxBytes: 20 * 1024 * 1024, maxCount: 10};
const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=';

async function setUp({phone = false, width = 1000, conv} = {}) {
  const t = await openPage(phone ? {width: 390, height: 800, touch: true} : {width, height: 800});
  if (phone) {
    await t.page.evaluate(() => new Promise(r => {
      document.getElementById('pane').classList.add('v-body', 'phone');
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
    }));
  }
  const c = conv || longConversation(2);
  c.capabilities = c.capabilities || {available: ['prompt.submit'], unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  const sent = type => t.posted.filter(m => m.type === type);
  const set = o => t.page.evaluate(o => yahuiChat.setAttachments(o), o);
  return Object.assign(t, {sent, set});
}

test('"+" with a policy; chips with progress; Return queues the send until the upload is done; Esc cancels', {skip}, async () => {
  const t = await setUp();
  try {
    assert.equal(await t.page.isVisible('#composer-add'), false, 'no policy: no "+"');
    assert.ok(t.sent('attachPolicy').length >= 1, 'the page asks for the policy');
    await t.set({chips: [], policy: POLICY});
    assert.equal(await t.page.isVisible('#composer-add'), true);
    assert.equal(await t.page.getAttribute('#composer-add', 'title'), 'Attach Files…');
    await t.page.click('#composer-add');
    assert.deepEqual(t.sent('attachPick').map(m => m.source), ['files']);

    await t.set({policy: POLICY, chips: [{id: 'a1', name: 'Screen Shot 2026-12-01 at 10.00.00 with a long name.png', size: 4 * 1024 * 1024, sent: 1024 * 1024, state: 'uploading', thumb: PNG}]});
    assert.equal(await t.page.isVisible('#composer-att .att-c.busy .att-ring'), true, 'the ring while uploading');
    assert.match(await t.page.textContent('#composer-att .att-n b'), /…/, 'the name loses its middle');
    assert.match(await t.page.textContent('#composer-att .att-n i'), /25% · 4\.0 MB/);
    assert.equal(await t.page.getAttribute('#composer-send', 'title'), 'Uploading…');
    // Return: queued, nothing sent; Esc: not queued any more.
    await t.page.click('#composer-input');
    await t.page.keyboard.press('Enter');
    assert.equal(t.sent('send').length, 0);
    assert.match(await t.page.textContent('#composer-att'), /Sends when the upload finishes/);
    await t.page.keyboard.press('Escape');
    assert.equal(JSON.parse(await t.page.evaluate(() => yahuiChat.attachments())).queued, false);
    // Again, then the upload ends: sent with no text, the chip's id.
    await t.page.keyboard.press('Enter');
    await t.set({policy: POLICY, chips: [{id: 'a1', name: 'shot.png', size: 4 * 1024 * 1024, sent: 4 * 1024 * 1024, state: 'ready', thumb: PNG}]});
    await t.frame();
    assert.deepEqual(t.sent('send').map(m => [m.text, m.attachments]), [['', ['a1']]], 'an attachments-only message');
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

test('a failed chip blocks Send and offers Retry; × removes; the controls keep the last-line rule with chips', {skip}, async () => {
  const t = await setUp();
  try {
    const ta = t.page.locator('#composer-input');
    await ta.click(); await t.page.keyboard.insertText('look');
    await t.frame();
    const before = await ta.evaluate(el => ({h: el.getBoundingClientRect().height, below: el.closest('#composer').classList.contains('below')}));
    await t.set({policy: POLICY, chips: [
      {id: 'a1', name: 'notes.md', size: 2048, sent: 2048, state: 'ready', local: true},
      {id: 'a2', name: 'big.bin', size: 3000, sent: 0, state: 'failed', error: 'The machine can\'t be reached. Retry when it\'s back.', retry: true},
    ]});
    await t.frame();
    const after = await ta.evaluate(el => ({h: el.getBoundingClientRect().height, below: el.closest('#composer').classList.contains('below'),
      ctl: el.closest('#composer').querySelector('.mc-ctl').getBoundingClientRect().bottom, ta: el.getBoundingClientRect().bottom,
      chipsAbove: document.getElementById('composer-att').getBoundingClientRect().bottom <= el.getBoundingClientRect().top + 1}));
    assert.equal(after.h, before.h, 'the text keeps its height');
    assert.equal(after.below, false, 'a short last line keeps the controls beside it');
    assert.ok(after.chipsAbove, 'the chips row is above the text');
    assert.equal(await t.page.isDisabled('#composer-send'), true, 'a failed chip blocks Send');
    assert.match(await t.page.textContent('.att-c.fail'), /can't be reached/);
    // One line: the error cut with an ellipsis; the whole of it in the tooltip and the label; Retry stays.
    const f = await t.page.evaluate(() => {
      const c = document.querySelector('.att-c.fail'), i = c.querySelector('.att-n i'), r = c.querySelector('.att-r').getBoundingClientRect();
      return {lines: i.getBoundingClientRect().height <= parseFloat(getComputedStyle(i).fontSize) * 1.6 ? 1 : 2, cut: i.scrollWidth > i.clientWidth,
        ellipsis: getComputedStyle(i).textOverflow, title: c.title, label: c.getAttribute('aria-label'), retry: r.width > 0 && r.right <= c.getBoundingClientRect().right};
    });
    assert.equal(f.lines, 1, JSON.stringify(f));
    assert.equal(f.ellipsis, 'ellipsis', JSON.stringify(f));
    assert.match(f.title, /Retry when it's back/);
    assert.match(f.label, /big\.bin: The machine can't be reached\. Retry when it's back\./);
    assert.ok(f.retry, JSON.stringify(f));
    assert.equal(await t.page.isVisible('.att-c:not(.fail) .att-ring'), false, 'a local reference has no progress');
    await t.page.click('[data-att-retry="a2"]');
    await t.page.click('[data-att-x="a1"]');
    assert.deepEqual(t.sent('attachRetry').map(m => m.id), ['a2']);
    assert.deepEqual(t.sent('attachRemove').map(m => m.id), ['a1']);
    // A hidden pane (no width) never grows the box.
    await t.page.evaluate(() => { document.getElementById('composer').style.width = '0px'; });
    await t.set({policy: POLICY, chips: [{id: 'a1', name: 'notes.md', size: 2048, sent: 2048, state: 'ready'}]});
    await t.frame();
    assert.ok((await ta.evaluate(el => el.getBoundingClientRect().height)) <= after.h + 1, 'no growth at zero width');
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

test('drop and paste: files go to the host as bytes; the limits first', {skip}, async () => {
  const t = await setUp();
  try {
    await t.set({chips: [], policy: {maxBytes: 1000, maxCount: 10}});
    await t.page.evaluate(() => {
      const dt = new DataTransfer();
      dt.items.add(new File(['hello'], 'hello.txt', {type: 'text/plain'}));
      dt.items.add(new File([new Uint8Array(5000)], 'huge.bin', {type: 'application/octet-stream'}));
      const c = document.getElementById('composer');
      c.dispatchEvent(new DragEvent('dragenter', {dataTransfer: dt, bubbles: true}));
      window.__lit = c.classList.contains('drop');
      c.dispatchEvent(new DragEvent('drop', {dataTransfer: dt, bubbles: true, cancelable: true}));
    });
    await t.page.waitForFunction(() => true);
    await new Promise(r => setTimeout(r, 300));
    assert.equal(await t.page.evaluate(() => window.__lit), true, 'the composer lights up');
    assert.deepEqual(t.sent('attachData').map(m => [m.name, m.data]), [['hello.txt', 'aGVsbG8=']], 'the oversized file is refused before reading');
    assert.match(await t.page.textContent('#announce'), /too large to attach/);
    await t.page.evaluate(() => {
      const dt = new DataTransfer();
      dt.items.add(new File([new Uint8Array([137, 80, 78, 71])], 'image.png', {type: 'image/png'}));
      document.getElementById('composer-input').dispatchEvent(new ClipboardEvent('paste', {clipboardData: dt, bubbles: true, cancelable: true}));
    });
    await new Promise(r => setTimeout(r, 300));
    assert.deepEqual(t.sent('attachData').map(m => m.name), ['hello.txt', 'image.png'], 'a pasted image');
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

test('the phone: the chips row first, "+" offers Photo Library and Choose Files', {skip}, async () => {
  const t = await setUp({phone: true});
  try {
    await t.set({policy: POLICY, chips: [{id: 'a1', name: 'p.png', size: 10, sent: 10, state: 'ready', thumb: PNG}]});
    const order = await t.page.evaluate(() => {
      const a = document.getElementById('composer-att').getBoundingClientRect(), ta = document.getElementById('composer-input').getBoundingClientRect();
      return a.bottom <= ta.top + 1;
    });
    assert.ok(order, 'chips above the text');
    await t.page.click('#composer-add');
    assert.deepEqual(await t.page.$$eval('.lkm .r b', e => e.map(x => x.textContent)), ['Photo Library', 'Choose Files']);
    await t.page.click('.lkm [data-src="photos"]');
    assert.deepEqual(t.sent('attachPick').map(m => m.source), ['photos']);
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

test('the transcript: attachment images through the host, a file chip opens the viewer; the image viewer', {skip}, async () => {
  const c = longConversation(1);
  c.items.push({id: 'u9', kind: 'user_message', turn_id: 'T0', position: '99999', revision: '1', blocks: [
    {type: 'text', body: {text: 'what is wrong here?'}},
    {type: 'image', name: 'one.png', size: 70, mime: 'image/png', path: '/h/.yahui/attachments/att_1/one.png', attachment_id: 'att_1'},
    {type: 'image', name: 'two.png', size: 70, mime: 'image/png', path: '/h/.yahui/attachments/att_2/two.png', attachment_id: 'att_2'},
    {type: 'file', name: 'notes.md', size: 2048, mime: 'text/markdown', path: '/h/.yahui/attachments/att_3/notes.md', attachment_id: 'att_3'},
  ]});
  const t = await setUp({conv: c});
  try {
    await t.page.evaluate(() => yahuiChat.reveal && yahuiChat.reveal('u9'));
    await t.page.waitForFunction(() => document.querySelectorAll('.yx-thumb[data-act="img"]').length === 2);
    const reads = t.sent('readContent').filter(m => m.id.startsWith('att:'));
    assert.deepEqual(reads.map(m => [m.id, m.as]).sort(), [['att:/h/.yahui/attachments/att_1/one.png', 'dataurl'], ['att:/h/.yahui/attachments/att_2/two.png', 'dataurl']]);
    for (const r of reads) await t.page.evaluate(([req, png]) => yahuiChat.content(req, {eof: true, size: 70, dataUrl: png}), [r.req, PNG]);
    await t.page.waitForFunction(() => document.querySelectorAll('.yx-thumb img').length === 2);
    await t.page.click('.chipx.att-file');
    assert.deepEqual(t.sent('openAttachment').map(m => m.path), ['/h/.yahui/attachments/att_3/notes.md']);
    // The viewer: open, step, zoom, close.
    await t.page.click('.yx-thumb[data-act="img"]');
    await t.page.waitForFunction(() => JSON.parse(yahuiChat.imageViewer()).natural);
    let v = JSON.parse(await t.page.evaluate(() => yahuiChat.imageViewer()));
    assert.equal(v.open, true); assert.equal(v.n, 2); assert.equal(v.i, 0);
    await t.page.keyboard.press('ArrowRight');
    v = JSON.parse(await t.page.evaluate(() => yahuiChat.imageViewer()));
    assert.equal(v.i, 1, '→ the next image');
    await t.page.waitForFunction(() => JSON.parse(yahuiChat.imageViewer()).natural);
    await t.page.dblclick('#imgview img');
    v = JSON.parse(await t.page.evaluate(() => yahuiChat.imageViewer()));
    assert.ok(v.scale >= 1 && v.scale > v.fit - 0.001, 'a double click: 100 %');
    // Its menu stays open (the page's link menu does not close it) and Copy Image asks the host.
    await t.page.click('#imgview img', {button: 'right'});
    assert.deepEqual(await t.page.$$eval('.lkm [data-ia]', e => e.map(x => x.dataset.ia)), ['imageCopy', 'imageSave']);
    await t.page.click('.lkm [data-ia="imageCopy"]');
    assert.equal(t.sent('imageCopy').length, 1);
    assert.ok((t.sent('imageCopy')[0].dataUrl || '').startsWith('data:image/png'), 'with the image');
    await t.page.keyboard.press('Escape');
    assert.equal(JSON.parse(await t.page.evaluate(() => yahuiChat.imageViewer())).open, false, 'Esc closes');
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

test('a localhost link of another machine: the hover says it forwards; the menu', {skip}, async () => {
  const c = longConversation(1);
  c.items.push({id: 'a9', kind: 'assistant_message', turn_id: 'T0', phase: 'answer', position: '99999', revision: '1',
    blocks: [{type: 'text', body: {text: 'Open http://localhost:3000/app?x=1#top to see it.'}}]});
  const t = await setUp({conv: c});
  try {
    await t.page.evaluate(() => yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', machine: 'box', machineLocal: false, markHtml: ''}));
    await t.page.waitForFunction(() => [...document.querySelectorAll('a[data-link]')].some(a => a.dataset.link.includes('localhost:3000')));
    const a = t.page.locator('a[data-link*="localhost:3000"]').first();
    await a.hover();
    assert.match(await a.getAttribute('title'), /opens through a forward to box/);
    await a.click({button: 'right'});
    assert.deepEqual(await t.page.$$eval('.lkm .r b', e => e.map(x => x.textContent)), ['Copy Link Address', 'Open Through Forward']);
    const lm = t.sent('linkMenu').pop();
    assert.equal(lm.kind, 'web');
    await t.page.evaluate(tok => yahuiChat.linkMenuAdd({token: tok, items: ['forwardCopy', 'forwardStop']}), lm.token);
    assert.deepEqual(await t.page.$$eval('.lkm .r b', e => e.map(x => x.textContent)), ['Copy Link Address', 'Open Through Forward', 'Copy Forwarded Address', 'Stop Forwarding']);
    await t.page.click('.lkm [data-lk="forwardCopy"]');
    assert.deepEqual(t.sent('copyForwarded').map(m => m.url), ['http://localhost:3000/app?x=1#top']);
    await a.click();
    assert.equal(t.sent('openLink').pop().url, 'http://localhost:3000/app?x=1#top', 'a click goes to the host (which forwards)');
    // This Mac's own messages: no forward words.
    await t.page.evaluate(() => yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', machine: 'This Mac', machineLocal: true, markHtml: ''}));
    await a.click({button: 'right'});
    assert.deepEqual(await t.page.$$eval('.lkm .r b', e => e.map(x => x.textContent)), ['Copy Link Address', 'Open Link']);
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

for (const width of [240, 120]) test(`a narrow pane (${width} px): the controls stay inside the box, the chips too; "+" and Send keep their size`, {skip}, async () => {
  const t = await setUp({width});
  try {
    await t.set({policy: POLICY, chips: [{id: 'a1', name: 'Screen Shot 2026-12-01 at 10.00.00.png', size: 4e6, sent: 1e6, state: 'uploading', thumb: PNG}]});
    await t.page.focus('#composer-input');
    await t.page.keyboard.insertText('Look');
    await t.frame();
    const m = await t.page.evaluate(() => {
      const box = document.getElementById('composer').getBoundingClientRect(), ctl = document.querySelector('#composer .mc-ctl').getBoundingClientRect();
      const add = document.getElementById('composer-add').getBoundingClientRect(), chip = document.querySelector('#composer .att-c').getBoundingClientRect();
      return {inside: ctl.left >= box.left - 0.5 && ctl.right <= box.right + 0.5 && chip.right <= box.right + 0.5, add: add.width};
    });
    assert.ok(m.inside, JSON.stringify(m));
    assert.ok(m.add >= 24, '+ keeps its size');
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});
