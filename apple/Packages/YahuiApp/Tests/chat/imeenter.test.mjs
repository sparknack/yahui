// node --test apple/Packages/YahuiApp/Tests/chat/imeenter.test.mjs
// The Enter that ends an input method's composition (pinyin committed as
// letters, or a candidate chosen) belongs to the input method: the text it
// commits stays in the composer and nothing is sent. WebKit sends that Enter
// with keyCode 229 and isComposing false, sometimes after compositionend; a
// test that checked only isComposing sent the message. A separate Enter
// afterwards sends as before. The same holds for the command menu: the
// composing Enter does not pick a command. Synthetic composition events:
// this does not prove the macOS input method's real event order (real typing
// does).
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};

async function setUp(engine) {
  const t = await openPage({engine, width: 900, height: 800});
  const c = longConversation(2);
  c.capabilities = {available: ['prompt.submit'], unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  /** One composition in the composer that commits `data`, ended by Enter in `order`:
   *  'webkit' compositionend, then keydown Enter with keyCode 229 and isComposing false;
   *  'after' compositionend, then keydown Enter with keyCode 13 and isComposing false (the same keypress);
   *  'chromium' keydown Enter with isComposing true, then compositionend. */
  const compose = (data, order) => t.page.evaluate(([data, order]) => {
    const ta = document.querySelector('#composer-input');
    ta.focus();
    const before = ta.value;
    const key = (code, composing) => {
      const ev = new KeyboardEvent('keydown', {key: 'Enter', code: 'Enter', bubbles: true, cancelable: true, isComposing: composing});
      Object.defineProperty(ev, 'keyCode', {get: () => code});
      ta.dispatchEvent(ev);
    };
    const end = () => {
      ta.value = before + data;
      ta.dispatchEvent(new InputEvent('input', {bubbles: true, isComposing: true, data, inputType: 'insertCompositionText'}));
      ta.dispatchEvent(new CompositionEvent('compositionend', {bubbles: true, data}));
    };
    ta.dispatchEvent(new CompositionEvent('compositionstart', {bubbles: true, data: ''}));
    ta.dispatchEvent(new InputEvent('input', {bubbles: true, isComposing: true, data: 'shen', inputType: 'insertCompositionText'}));
    if (order === 'chromium') { key(229, true); end(); }
    else if (order === 'webkit') { end(); key(229, false); }
    else { end(); key(13, false); }
  }, [data, order]);
  const value = () => t.page.$eval('#composer-input', e => e.value);
  return Object.assign(t, {posts, compose, value});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  for (const order of ['webkit', 'after', 'chromium']) {
    test(`${engine}: the Enter that ends a composition (${order} order) commits the text and sends nothing; a separate Enter sends`, opts, async () => {
      const t = await setUp(engine);
      try {
        await t.page.fill('#composer-input', '这是');
        await t.compose('shenmezi', order);
        await t.frame();
        assert.deepEqual(t.posts('send'), [], 'raw pinyin committed: not sent');
        assert.equal(await t.value(), '这是shenmezi');
        await t.compose('什么字', order);
        await t.frame();
        assert.deepEqual(t.posts('send'), [], 'a candidate chosen: not sent');
        assert.equal(await t.value(), '这是shenmezi什么字');
        // A separate Enter, after the input method is done: sent as before.
        await t.page.waitForTimeout(120);
        await t.page.press('#composer-input', 'Enter');
        await t.frame();
        assert.deepEqual(t.posts('send').map(m => m.text), ['这是shenmezi什么字']);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  for (const order of ['webkit', 'after']) {
    test(`${engine}: with the command menu open, the Enter that ends a composition (${order} order) does not pick a command`, opts, async () => {
      const t = await setUp(engine);
      try {
        await t.page.evaluate(() => yahuiChat.commands({commands: [{text: '/compact', origin: 'builtin', description: 'Compact the context'},
          {text: '/clear', origin: 'builtin', description: 'Start a new conversation'}], settings: [], notes: []}));
        await t.page.fill('#composer-input', '/c');
        await t.frame();
        assert.ok(await t.page.locator('#cmdmenu').isVisible(), 'the menu is open');
        await t.compose('o', order);
        await t.frame();
        assert.equal(await t.value(), '/co', 'only the committed text was added');
        assert.deepEqual(t.posts('send'), []);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}
