// node --test apple/Packages/YahuiApp/Tests/chat/mdimages.test.mjs
// A Markdown image in an answer (`![alt](…)`): a local path is a thumbnail
// read through the host's controlled read (`att:<path>`, as an attachment
// image, with the thumbnail cap of image blocks) that opens the image viewer,
// wherever it lies (the host reads it under the permission of a click on its
// link); one outside the session's folder whose read fails stays a file link;
// an SVG is drawn through `<img>` only, its script never run; a remote URL is
// never fetched by the page: a link chip "Image: <host>" opened only on a
// click. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=';
const ATT = '/h/.yahui/attachments/att_1/one.png';
const text = s => [{type: 'text', body: {text: s}}];

function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    info: {cwd: '/work/app'},
    items: [
      at({id: 'u1', kind: 'user_message', blocks: [{type: 'text', body: {text: 'Plot it'}}, {type: 'image', name: 'one.png', size: 70, mime: 'image/png', path: ATT, attachment_id: 'att_1'}]}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text(
        'The chart:\n\n![chart](out/chart.png)\n\nYour screenshot: ![shot](' + ATT + ')\n\n' +
        'Big: ![big](./out/big.png)\n\nOutside: ![pw](/etc/secret.png)\n\nLogo: ![logo](https://img.example.com/logo.png)')}),
    ],
    turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
  };
}

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: Markdown images: local ones are thumbnails through the host, remote ones a chip loaded only on a click`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900, height: 900});
    try {
      const requests = [];
      await t.page.route('**/*', r => { const u = r.request().url(); if (/^https?:/.test(u)) requests.push(u); r.continue(); });
      await load(t.page, conversation());
      await t.page.waitForFunction(() => document.querySelectorAll('.ans .mdimg-l .yx-thumb[data-act="img"]').length === 4);
      const reads = () => t.posted.filter(m => m.type === 'readContent' && m.id.startsWith('att:'));
      const ids = [...new Set(reads().map(m => m.id))].sort();
      // The answer's images (the user's attachment is read for its own block too), the one
      // outside the session's folder too: the host reads it as a click on its link would.
      assert.deepEqual(ids, ['att:' + ATT, 'att:/etc/secret.png', 'att:/work/app/out/big.png', 'att:/work/app/out/chart.png'].sort());
      for (const m of reads()) assert.equal(m.as, 'dataurl');
      const chart = reads().find(m => m.id === 'att:/work/app/out/chart.png');
      assert.equal(chart.cap, 4 * 1024 * 1024, 'the thumbnail cap of image blocks');
      // Outside the folder and refused (a read-only device): the file link it was written as.
      const pw = reads().find(m => m.id === 'att:/etc/secret.png');
      await t.page.evaluate(([req]) => yahuiChat.content(req, {error: 'not in the workspace', gone: false}), [pw.req]);
      await t.page.waitForFunction(() => !!document.querySelector('.ans a.lk-local[data-path="/etc/secret.png"]'));
      assert.equal(await t.page.locator('.ans a.lk-local[data-path="/etc/secret.png"]').textContent(), 'pw');
      // Remote: a chip, no image element, nothing fetched.
      const chip = t.page.locator('.ans a.mdimg-r');
      assert.equal(await chip.textContent(), 'Image: img.example.com');
      assert.equal(await t.page.locator('.ans img[src^="http"]').count(), 0);
      // The host answers: thumbnails; one over the cap stays a placeholder.
      for (const m of reads().filter(m => m.id !== 'att:/etc/secret.png')) {
        const r = m.id.endsWith('big.png') ? {error: 'too large', tooLarge: true} : {eof: true, size: 70, dataUrl: PNG};
        await t.page.evaluate(([req, r]) => yahuiChat.content(req, r), [m.req, r]);
      }
      // big.png is answered last: a frame can draw the two thumbnails before its redraw.
      await t.page.waitForFunction(() => document.querySelectorAll('.ans .mdimg-l img').length === 2 && /too large/.test(document.querySelector('.ans .yx-thumb[data-path="/work/app/out/big.png"]').title));
      assert.match(await t.page.getAttribute('.ans .yx-thumb[data-path="/work/app/out/big.png"]', 'title'), /too large for a preview/);
      // A click opens the image viewer on that image.
      await t.page.click('.ans .yx-thumb[data-path="/work/app/out/chart.png"]');
      await t.page.waitForFunction(() => JSON.parse(yahuiChat.imageViewer()).natural);
      const v = JSON.parse(await t.page.evaluate(() => yahuiChat.imageViewer()));
      assert.equal(v.open, true);
      assert.match(await t.page.textContent('#imgview .imgv-n'), /^chart · /);
      await t.page.keyboard.press('Escape');
      // The remote chip: opened only by a click, through the app.
      await chip.click();
      assert.deepEqual(t.posted.filter(m => m.type === 'openLink').map(m => m.url), ['https://img.example.com/logo.png']);
      assert.deepEqual(requests, [], 'the page fetched nothing remote');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: Markdown images outside the session's folder: a PNG and an SVG are thumbnails, a missing or too large one stays a link, an SVG's script never runs`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900, height: 900});
    try {
      const requests = [];
      await t.page.route('**/*', r => { const u = r.request().url(); if (/^https?:/.test(u)) requests.push(u); r.continue(); });
      let p = 0;
      const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
      await load(t.page, {
        info: {cwd: '/work/app'},
        items: [
          at({id: 'u1', kind: 'user_message', blocks: text('Plot it')}),
          at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text(
            'Plot: ![plot](/private/tmp/run/plot.png)\n\nChart: ![chart](/private/tmp/run/chart.svg)\n\n' +
            'Same plot: ![url](file:///tmp/run/plot2.png)\n\nUp: ![up](../shared/up.png)\n\n' +
            'Gone: ![gone](/private/tmp/run/none.png)\n\nHuge: ![huge](/private/tmp/run/huge.png)')}),
        ],
        turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
      });
      const want = ['/private/tmp/run/plot.png', '/private/tmp/run/chart.svg', '/tmp/run/plot2.png', '/work/shared/up.png', '/private/tmp/run/none.png', '/private/tmp/run/huge.png'];
      await t.page.waitForFunction(n => document.querySelectorAll('.ans .mdimg-l .yx-thumb').length === n, want.length);
      const reads = () => t.posted.filter(m => m.type === 'readContent' && m.id.startsWith('att:'));
      assert.deepEqual([...new Set(reads().map(m => m.id))].sort(), want.map(x => 'att:' + x).sort());
      const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><script>try { top.__svgRan = 1 } catch (e) {} window.__svgRan = 1</script>' +
        '<rect width="40" height="20" fill="#c33"/><image href="https://img.example.com/x.png" width="10" height="10"/></svg>';
      const SVG = 'data:image/svg+xml;base64,' + Buffer.from(svg).toString('base64');
      const answer = id => id.endsWith('none.png') ? {error: 'no longer available', gone: true}
        : id.endsWith('huge.png') ? {error: 'too large', tooLarge: true}
        : id.endsWith('.svg') ? {eof: true, size: svg.length, dataUrl: SVG} : {eof: true, size: 70, dataUrl: PNG};
      for (const m of reads()) await t.page.evaluate(([req, r]) => yahuiChat.content(req, r), [m.req, answer(m.id)]);
      await t.page.waitForFunction(() => document.querySelectorAll('.ans .mdimg-l img').length === 4 && document.querySelectorAll('.ans a.lk-local').length === 2);
      await t.page.waitForFunction(() => [...document.querySelectorAll('.ans .mdimg-l img')].every(i => i.complete && i.naturalWidth > 0));
      const got = await t.page.evaluate(() => ({
        thumbs: [...document.querySelectorAll('.ans .mdimg-l .yx-thumb')].map(e => e.dataset.path),
        links: [...document.querySelectorAll('.ans a.lk-local')].map(a => [a.dataset.path, a.textContent]),
        svg: (() => { const i = document.querySelector('.ans .yx-thumb[data-path$="chart.svg"] img'); return {w: i.naturalWidth, h: i.naturalHeight, src: i.getAttribute('src').slice(0, 26)}; })(),
        ran: window.__svgRan, gone: document.querySelectorAll('.img-gone').length,
      }));
      assert.deepEqual(got.thumbs, ['/private/tmp/run/plot.png', '/private/tmp/run/chart.svg', '/tmp/run/plot2.png', '/work/shared/up.png']);
      // Missing and too large: the links as written, no "no longer available" notice.
      assert.deepEqual(got.links, [['/private/tmp/run/none.png', 'gone'], ['/private/tmp/run/huge.png', 'huge']]);
      assert.equal(got.gone, 0);
      // The SVG is drawn, as an <img> from a data: URL; its script did not run, its remote image was not fetched.
      assert.deepEqual(got.svg, {w: 40, h: 20, src: 'data:image/svg+xml;base64,'});
      assert.equal(got.ran, undefined, 'the SVG script never ran');
      // The viewer opens on the SVG and steps through the drawn images only.
      await t.page.click('.ans .yx-thumb[data-path="/private/tmp/run/chart.svg"]');
      await t.page.waitForFunction(() => JSON.parse(yahuiChat.imageViewer()).natural);
      assert.match(await t.page.textContent('#imgview .imgv-n'), /^chart · 2 of 4$/);
      assert.equal(await t.page.evaluate(() => window.__svgRan), undefined);
      assert.deepEqual(requests, [], 'the page fetched nothing remote');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
