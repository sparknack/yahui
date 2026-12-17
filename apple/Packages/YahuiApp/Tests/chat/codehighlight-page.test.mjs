import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';
for (const engine of ['chromium', 'webkit']) test(`explicit code highlighting and unchanged copy (${engine})`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
  const {browser, page, errors, posted, frame} = await openPage({engine});
  try {
    const code = 'const message = "<script>safe</script>";';
    const md = '```js\n' + code + '\n```\n\n```\n' + code + '\n```\n\n```text\n' + code + '\n```';
    await load(page, {turns: [{id:'t1', position:'256', revision:'1', state:'ended', outcome:'completed'}],
      items: [{id:'a1', position:'512', revision:'1', turn_id:'t1', kind:'assistant_message', phase:'answer', final:true, blocks:[{type:'text', body:{text:md}}]}]});
    await frame();
    const blocks = page.locator('.cb code');
    assert.equal(await blocks.count(), 3);
    assert.equal(await blocks.nth(0).textContent(), code);
    assert.ok(await blocks.nth(0).locator('.hljs-keyword').count());
    assert.equal(await blocks.nth(1).locator('span').count(), 0);
    assert.equal(await blocks.nth(2).locator('span').count(), 0);
    assert.equal(await blocks.nth(0).locator('script').count(), 0);
    for (const theme of ['light', 'dark']) {
      await page.evaluate(theme => document.documentElement.dataset.theme = theme, theme);
      const colors = await blocks.nth(0).evaluate(el => [getComputedStyle(el).color, getComputedStyle(el.querySelector('.hljs-keyword')).color]);
      assert.notEqual(colors[0], colors[1]);
    }
    await page.locator('.cb').first().hover();
    await page.locator('[data-copy-code]').first().click();
    await frame();
    assert.ok(posted.some(p => p.type === 'copy' && p.text === code));
    assert.deepEqual(errors, []);
  } finally { await browser.close(); }
});
