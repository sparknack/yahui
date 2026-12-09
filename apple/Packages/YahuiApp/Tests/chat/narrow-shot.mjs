// node apple/Packages/YahuiApp/Tests/chat/narrow-shot.mjs OUTDIR
// The composer with attachment chips at narrow pane widths (the window's minimum size with the
// right panel and two panes): screenshots for a look, and overlap numbers.
import {openPage, load, longConversation} from './pagekit.mjs';

const out = process.argv[2] || '.';
const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=';
for (const width of [240, 300, 420]) {
  const t = await openPage({width, height: 520});
  const c = longConversation(2);
  c.info = {settings: [{category: 'model', value: 'claude-opus-5-5'}, {category: 'effort', value: 'high'}], context: {used_tokens: 50000, window_tokens: 200000}};
  c.capabilities = {available: ['prompt.submit', 'setting.set'], unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'}));
  await t.page.evaluate(p => yahuiChat.setAttachments({policy: {maxBytes: 2e7, maxCount: 10}, chips: [
    {id: 'a1', name: 'Screen Shot 2026-12-01 at 10.00.00.png', size: 4e6, sent: 1e6, state: 'uploading', thumb: p},
    {id: 'a2', name: 'notes.md', size: 2048, sent: 2048, state: 'ready'},
    {id: 'a3', name: 'big.bin', size: 3000, sent: 0, state: 'failed', error: "The machine can't be reached. Retry when it's back.", retry: true}]}), PNG);
  await t.page.focus('#composer-input');
  await t.page.keyboard.insertText('Look at these');
  await t.frame();
  const m = await t.page.evaluate(() => {
    const box = document.getElementById('composer').getBoundingClientRect();
    const chips = [...document.querySelectorAll('#composer .att-c')].map(e => e.getBoundingClientRect());
    const ctl = document.querySelector('#composer .mc-ctl').getBoundingClientRect();
    const ta = document.getElementById('composer-input').getBoundingClientRect();
    return {box: [box.left, box.right], chipsOut: chips.filter(r => r.right > box.right + 0.5 || r.left < box.left - 0.5).length,
      ctlOverText: ctl.top < ta.bottom - 1 && ctl.left < ta.right && !document.getElementById('composer').classList.contains('below') ? 'beside' : 'below',
      ctlOut: ctl.left < box.left || ctl.right > box.right + 0.5, rows: new Set(chips.map(r => Math.round(r.top))).size};
  });
  console.log(width, JSON.stringify(m));
  await t.page.screenshot({path: `${out}/composer-${width}.png`});
  await t.browser.close();
}
