// node --test apple/Packages/YahuiApp/Tests/chat/imagegone.test.mjs
// An image whose bytes are gone (the host answers the read with `gone`): where
// its thumbnail would be, a chip-sized notice, a red exclamation mark and
// "Image no longer available", right-aligned in the user's bubble like the
// thumbnail; never the thumbnail's coloured square, and nothing to open. The
// same in an answer's image block and an answer's Markdown image. An image
// that loads beside it is still a thumbnail. Constructed protocol data,
// Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=';
const ATT = '/h/.yahui/attachments/att_1/shot.png';
const text = s => [{type: 'text', body: {text: s}}];
const ref = id => ({id, version: 'g', size: 70, mime: 'image/png'});

function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    info: {cwd: '/work/app'},
    items: [
      at({id: 'u1', kind: 'user_message', blocks: [...text('Here are the screenshots from the run before the change'),
        {type: 'image', name: 'shot.png', size: 70, mime: 'image/png', path: ATT, attachment_id: 'att_1'},
        {type: 'image', name: 'old.png', mime: 'image/png', content: ref('cOld')},
        {type: 'image', name: 'ok.png', mime: 'image/png', content: ref('cOk')}]}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: [...text('Before:\n\n![before](out/before.png)'),
        {type: 'image', name: 'result.png', mime: 'image/png', content: ref('cRes')}]}),
    ],
    turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
  };
}

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: an image no longer available is a red exclamation and a line of text, not a coloured square`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900, height: 900});
    try {
      await load(t.page, conversation());
      const want = ['att:' + ATT, 'att:/work/app/out/before.png', 'cOld', 'cOk', 'cRes'];
      const reads = () => t.posted.filter(m => m.type === 'readContent');
      await t.page.waitForFunction(n => document.querySelectorAll('.yx-thumb').length === n, want.length);
      for (const id of want) assert.ok(reads().some(m => m.id === id), 'read ' + id);
      // The host: every image's bytes are gone but ok.png's.
      for (const id of want) {
        const m = reads().find(x => x.id === id);
        const r = id === 'cOk' ? {eof: true, size: 70, dataUrl: PNG} : {error: 'no longer available', gone: true};
        await t.page.evaluate(([req, r]) => yahuiChat.content(req, r), [m.req, r]);
      }
      await t.page.waitForFunction(() => document.querySelectorAll('.img-gone').length === 4);
      await t.frame();

      const got = await t.page.evaluate(() => {
        const danger = (() => { const s = document.createElement('span'); s.style.color = 'var(--danger)'; document.body.appendChild(s); const c = getComputedStyle(s).color; s.remove(); return c; })();
        const box = e => { const r = e.getBoundingClientRect(); return {w: r.width, h: r.height, right: r.right}; };
        const user = document.querySelector('.node-user');
        const notes = [...document.querySelectorAll('.img-gone')].map(n => {
          const ki = n.querySelector('.ki.g-warn');
          return {text: n.textContent, title: n.title, act: n.closest('[data-act]') ? n.closest('[data-act]').dataset.act : null,
            icon: !!ki, iconColor: ki && getComputedStyle(ki).backgroundColor, box: box(n), inUser: user.contains(n)};
        });
        const ub = user.getBoundingClientRect(), pad = parseFloat(getComputedStyle(user).paddingRight);
        return {danger, notes, userRight: ub.right - pad,
          squares: document.querySelectorAll('.img-a').length,
          userThumbs: [...user.querySelectorAll('.yx-thumb')].map(e => ({img: !!e.querySelector('img'), title: e.title}))};
      });

      assert.equal(got.notes.length, 4);
      assert.deepEqual(got.notes.map(n => n.title), ['shot.png', 'old.png', 'before', 'result.png']);
      for (const n of got.notes) {
        assert.equal(n.text, 'Image no longer available');
        assert.ok(n.icon, 'the exclamation mark');
        assert.equal(n.iconColor, got.danger, 'the mark is the danger colour');
        assert.equal(n.act, null, 'nothing to open');
        assert.ok(n.box.h <= 26, `chip-sized, not a thumbnail: ${n.box.h}px high`);
        assert.ok(n.box.w > n.box.h * 3, 'a line of text, not a square');
      }
      // In the user's bubble, right-aligned like the thumbnail.
      for (const n of got.notes.filter(n => n.inUser)) assert.ok(Math.abs(n.box.right - got.userRight) <= 1, `right-aligned: ${n.box.right} vs ${got.userRight}`);
      assert.equal(got.notes.filter(n => n.inUser).length, 2);
      // No stand-in square left; the image that loaded is a thumbnail.
      assert.equal(got.squares, 0, 'no coloured square');
      assert.deepEqual(got.userThumbs, [{img: true, title: 'ok.png'}]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
