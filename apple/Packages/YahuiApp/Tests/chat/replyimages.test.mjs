// node --test apple/Packages/YahuiApp/Tests/chat/replyimages.test.mjs
// An image block in an answer (text → image → text, the agent's own image):
// drawn in place, between the two texts, as soon as the host answers its
// read, with no click on the viewer; the answer's other blocks keep their
// DOM. An image block of unknown size (a file) is read with the thumbnail
// cap. Constructed protocol data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=';
const MB = 1024 * 1024;
const text = s => ({type: 'text', body: {text: s}});

function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    info: {cwd: '/work/app'},
    items: [
      at({id: 'u1', kind: 'user_message', blocks: [text('Draw the logo')]}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: [
        text('Here is the logo:'),
        {type: 'image', name: 'logo.png', mime: 'image/png', content: {id: 'cLogo', version: 'g', size: 70, mime: 'image/png'}},
        text('And the saved copy:'),
        {type: 'image', name: 'copy.png', mime: 'image/png', path: '/work/app/out/copy.png'},
        text('Both are 2×2.'),
      ]}),
    ],
    turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
  };
}

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: an answer's image block paints in place between its texts when its bytes arrive`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900, height: 900});
    try {
      await load(t.page, conversation());
      await t.page.waitForFunction(() => document.querySelectorAll('.ans .yx-thumb').length === 2);
      const reads = () => t.posted.filter(m => m.type === 'readContent');
      const logo = reads().find(m => m.id === 'cLogo');
      const copy = reads().find(m => m.id === 'att:/work/app/out/copy.png');
      assert.ok(logo && copy, 'both images are read for their thumbnails');
      assert.equal(logo.cap, undefined, 'a known size under the cap: read whole');
      assert.equal(copy.cap, 4 * MB, 'a file of unknown size: the thumbnail cap');
      // The first text block's element, to see it is kept when the image arrives.
      await t.page.evaluate(() => { window.__first = document.querySelector('.ans [data-assistant-block]'); });

      for (const m of [logo, copy]) await t.page.evaluate(([req, r]) => yahuiChat.content(req, r), [m.req, {eof: true, size: 70, dataUrl: PNG}]);
      await t.page.waitForFunction(() => document.querySelectorAll('.ans .yx-thumb img').length === 2);

      const got = await t.page.evaluate(() => {
        const blocks = [...document.querySelectorAll('.ans [data-assistant-block]')];
        return {
          order: blocks.map(b => b.querySelector('img') ? 'img:' + b.querySelector('img').alt : b.textContent.trim()),
          src: [...document.querySelectorAll('.ans .yx-thumb img')].map(i => i.getAttribute('src').slice(0, 22)),
          squares: document.querySelectorAll('.ans .img-a').length,
          kept: blocks[0] === window.__first,
          viewer: JSON.parse(yahuiChat.imageViewer()).open,
        };
      });
      assert.deepEqual(got.order, ['Here is the logo:', 'img:logo.png', 'And the saved copy:', 'img:copy.png', 'Both are 2×2.']);
      assert.deepEqual(got.src, ['data:image/png;base64,', 'data:image/png;base64,']);
      assert.equal(got.squares, 0, 'no stand-in left');
      assert.ok(got.kept, 'the unchanged text block keeps its DOM');
      assert.ok(!got.viewer, 'drawn without opening the viewer');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
