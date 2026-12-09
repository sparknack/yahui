// node Tests/chat/states-shot.mjs <out-dir> [light|dark] [provider]
// Screenshots of every status mark the chat draws (states.fixture.mjs), to
// compare by eye with the design's renditions. Not a test.
import {openPage, load} from './pagekit.mjs';
import {statesConversation} from './states.fixture.mjs';
const [out, theme = 'light', provider = 'claude'] = process.argv.slice(2);
const {browser, page, frame} = await openPage({width: 900, height: 1300, scale: 2});
const c = statesConversation();
c.provider = provider; c.agentName = provider;
await load(page, c);
await page.evaluate(t => yahuiChat.setTheme(t), theme);
await page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, canStop: true}));
await frame();
// Open the running fold.
await page.evaluate(() => { const k = JSON.parse(yahuiChat.rowKeys('fold')).find(k => k.includes('tool-preparing')); yahuiChat.act('fold', k); });
await frame();
await page.waitForTimeout(300);
await page.screenshot({path: `${out}/states-${theme}-${provider}.png`});
await page.evaluate(() => yahuiChat.act('strip', 'work'));
await frame();
await page.waitForTimeout(300);
await page.screenshot({path: `${out}/states-${theme}-${provider}-tasks.png`});
await browser.close();
