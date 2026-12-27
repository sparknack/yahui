import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

for (const engine of ['chromium', 'webkit']) test('Markdown palette updates existing answers and preserves selection in ' + engine,
  {skip: engine === 'webkit' ? skipWebKit : skip}, async t => {
    const {browser, page, frame, errors} = await openPage({engine, width: 790, height: 770});
    t.after(() => browser.close());
    const text = '## Summary\n\n**First** and *second* with `code` and [docs](https://example.com).\n\n- List\n\n> Quote\n\n**Last**\n\n```js\nconst x = 2;\n```';
    await load(page, {turns:[{id:'t',position:'0',revision:'1',state:'ended',outcome:'completed'}],
      items:[{id:'m',kind:'assistant_message',turn_id:'t',position:'1',revision:'1',final:true,blocks:[{type:'text',body:{text}}]}]});
    await frame();
    const colors = {h2:[0x644ac9,0xbd93f9], strong:[0xa34d14,0xffb86c], em:[0x846e15,0xf1fa8c],
      code:[0x14710a,0x50fa7b], link:[0x036a96,0x8be9fd], marker:[0x036a96,0x8be9fd], quote:[0x036a96,0x8be9fd]};
    const read = () => page.evaluate(() => {
      const box = document.querySelector('.ans');
      const color = (sel, pseudo) => getComputedStyle(box.querySelector(sel),pseudo).color;
      return {bold:[...box.querySelectorAll('strong')].map(n => getComputedStyle(n).color),
        heading:color('h2'), em:color('em'), code:color('p code'), link:color('a'), marker:color('li','::marker'),
        quote:getComputedStyle(box.querySelector('blockquote')).borderLeftColor,
        syntax:color('pre code'), copy:yahuiChat.selectionText('markdown')};
    });
    await page.evaluate(() => {
      yahuiChat.setTheme('dark');
      const r = document.createRange();
      r.selectNodeContents(document.querySelector('.ans strong'));
      getSelection().removeAllRanges();
      getSelection().addRange(r);
    });
    const before = await read();
    assert.equal(before.copy, '**First**');
    await page.evaluate(markdownColors => yahuiChat.setMeta({markdownColors}), colors);
    await frame();
    const dark = await read();
    assert.deepEqual(dark.bold, ['rgb(255, 184, 108)', 'rgb(255, 184, 108)']);
    assert.equal(dark.heading, 'rgb(189, 147, 249)');
    assert.equal(dark.code, 'rgb(80, 250, 123)');
    assert.equal(dark.em, 'rgb(241, 250, 140)');
    for (const k of ['marker','quote','link']) assert.equal(dark[k], 'rgb(139, 233, 253)');
    assert.equal(dark.syntax, before.syntax);
    assert.equal(dark.copy, before.copy);
    await page.evaluate(() => yahuiChat.setTheme('light'));
    assert.deepEqual((await read()).bold, ['rgb(163, 77, 20)', 'rgb(163, 77, 20)']);
    await page.evaluate(() => { yahuiChat.setMeta({markdownColors:{}}); yahuiChat.setTheme('dark'); });
    await frame();
    assert.deepEqual(await read(), before);
    assert.deepEqual(errors, []);
  });
