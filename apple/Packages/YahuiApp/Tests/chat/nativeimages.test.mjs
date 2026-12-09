// node --test apple/Packages/YahuiApp/Tests/chat/nativeimages.test.mjs
// A host that draws the image viewer itself (iPhone, iPad: the page marked
// `data-image-viewer="native"`): a tapped image sends the host the pane's
// images in the order the pane draws them (a prompt's image, a tool
// result's images, an answer's Markdown image between its image blocks)
// with the tapped one's index, and the page opens no viewer of its own. The
// same image drawn twice opens at the one tapped. Without the mark, the
// page's own viewer walks the same order. Constructed protocol data,
// Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=';
const ATT = '/h/.yahui/attachments/att_1/mine.png';
const text = s => ({type: 'text', body: {text: s}});
const ref = id => ({id, version: 'g', size: 70, mime: 'image/png'});

function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    info: {cwd: '/work/app'},
    items: [
      at({id: 'u1', kind: 'user_message', blocks: [text('Fix the header'), {type: 'image', name: 'mine.png', size: 70, mime: 'image/png', path: ATT, attachment_id: 'att_1'}]}),
      at({id: 'c1', kind: 'tool_call', name: 'Read', tool_kind: 'read', state: 'succeeded', call_id: 'k1', locations: [], duration_ms: 30,
        display: {type: 'read', path: '/work/app/docs/header.png', media: 'image'}, images: [{content: ref('cR'), mime: 'image/png'}]}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: [
        {type: 'image', name: 'before.png', mime: 'image/png', content: ref('cB')},
        text('The new one: ![after](out/after.png)\n\nYours again: ![yours](' + ATT + ')'),
        {type: 'image', name: 'diff.png', mime: 'image/png', content: ref('cD')},
      ]}),
    ],
    turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
  };
}

const ORDER = [
  {id: 'att:' + ATT, version: 'a', name: 'mine.png', path: ATT},
  {id: 'cR', version: 'g', name: 'header.png', path: null},
  {id: 'cB', version: 'g', name: 'before.png', path: null},
  {id: 'att:/work/app/out/after.png', version: 'a', name: 'after', path: '/work/app/out/after.png'},
  {id: 'att:' + ATT, version: 'a', name: 'yours', path: ATT},
  {id: 'cD', version: 'g', name: 'diff.png', path: null},
];

async function opened(engine, native) {
  const t = await openPage({engine, width: 820, height: 1400});
  if (native) await t.page.evaluate(() => { document.documentElement.dataset.imageViewer = 'native'; });
  await load(t.page, conversation());
  await t.page.waitForFunction(() => document.querySelectorAll('.yx-thumb[data-act="img"]').length >= 5);
  for (const m of t.posted.filter(m => m.type === 'readContent')) await t.page.evaluate(([req, u]) => yahuiChat.content(req, {eof: true, size: 70, dataUrl: u}), [m.req, PNG]);
  await t.frame();
  return t;
}
const sent = t => t.posted.filter(m => m.type === 'openImages');
/** The page's messages arrive through a binding: waits until `n` openImages came. */
async function sentN(t, n) {
  for (let i = 0; i < 100 && sent(t).length < n; i++) await new Promise(r => setTimeout(r, 20));
  assert.equal(sent(t).length, n, `${n} openImages`);
  return sent(t)[n - 1];
}

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: a tap sends the host the pane's images in drawn order and the tapped index`, {skip: sk}, async () => {
    const t = await opened(engine, true);
    try {
      await t.page.click('.ans .yx-thumb[data-path="/work/app/out/after.png"]');
      const m = await sentN(t, 1);
      assert.deepEqual(m.images.map(x => ({id: x.id, version: x.version, name: x.name, path: x.path})), ORDER);
      assert.equal(m.index, 3, 'the Markdown image between the answer\'s image blocks');
      assert.equal(m.child, false);
      assert.equal(m.images[2].mime, 'image/png');
      assert.equal(m.images[2].size, 70);
      assert.equal(JSON.parse(await t.page.evaluate(() => yahuiChat.imageViewer())).open, false, 'no page viewer');
      assert.equal(await t.page.locator('#imgview:not([hidden])').count(), 0);

      // The first and the last.
      await t.page.click('.node-user .yx-thumb[data-act="img"]');
      assert.equal((await sentN(t, 2)).index, 0);
      await t.page.click('.ans .yx-thumb[data-target="cD@g"]');
      assert.equal((await sentN(t, 3)).index, 5);
      // The prompt's attachment drawn again by the answer: opens at the answer's.
      await t.page.click(`.ans .yx-thumb[data-path="${ATT}"]`);
      assert.equal((await sentN(t, 4)).index, 4);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: one image: a list of one`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 600, height: 700});
    try {
      await t.page.evaluate(() => { document.documentElement.dataset.imageViewer = 'native'; });
      await load(t.page, {items: [{id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', created_at: '2026-01-01T10:00:00Z',
        blocks: [text('Look'), {type: 'image', name: 'one.png', size: 70, mime: 'image/png', content: ref('c1')}]}],
        turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}]});
      await t.page.waitForSelector('.yx-thumb[data-act="img"]');
      await t.page.click('.yx-thumb[data-act="img"]');
      const m = await sentN(t, 1);
      assert.deepEqual([m.images.map(x => x.id), m.index], [['c1'], 0]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: without a native viewer the page's own viewer walks the same order`, {skip: sk}, async () => {
    const t = await opened(engine, false);
    try {
      await t.page.click('.ans .yx-thumb[data-path="/work/app/out/after.png"]');
      await t.page.waitForSelector('#imgview:not([hidden])');
      assert.equal(sent(t).length, 0, 'nothing sent to the host');
      const v = JSON.parse(await t.page.evaluate(() => yahuiChat.imageViewer()));
      assert.deepEqual([v.i, v.n], [3, 6]);
      assert.equal((await t.page.textContent('#imgview .imgv-n')).trim(), 'after · 4 of 6');
      await t.page.click('#imgview [data-iv="next"]');
      assert.equal((await t.page.textContent('#imgview .imgv-n')).trim(), 'yours · 5 of 6');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
