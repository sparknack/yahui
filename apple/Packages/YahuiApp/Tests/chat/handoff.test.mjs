// node --test apple/Packages/YahuiApp/Tests/chat/handoff.test.mjs
// The keyboard handoff: a pane that switched from its terminal to this chat while the
// terminal had the keyboard gives it to the composer (yahuiChat.focusComposer); characters typed while
// nothing in the page is focused go into the composer, nothing is lost; keys with a modifier and keys
// while another element has the focus are left alone.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};

test('focusComposer puts the caret in the composer; typing with nothing focused goes there', {skip}, async () => {
  const t = await openPage();
  try {
    await load(t.page, longConversation(3));
    await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
    await t.frame();
    const ta = t.page.locator('#composer-input');
    assert.equal(await t.page.evaluate(() => yahuiChat.focusComposer()), true);
    assert.equal(await ta.evaluate(e => document.activeElement === e), true);
    // Nothing focused (the moment between the terminal leaving and the composer's focus): no key is lost.
    await t.page.evaluate(() => document.activeElement.blur());
    await t.page.keyboard.type('hi there');
    assert.equal(await ta.inputValue(), 'hi there');
    // A key with a modifier, with nothing focused: not taken into the composer.
    await t.page.evaluate(() => { const e = document.getElementById('composer-input'); e.value = ''; e.blur(); });
    await t.page.keyboard.press('Control+k');
    assert.equal(await ta.inputValue(), '');
    assert.equal(await ta.evaluate(e => document.activeElement === e), false);
    // Another element has the focus (a button of the page): its keys stay there.
    await t.page.evaluate(() => { const b = document.createElement('button'); b.id = 'x'; document.body.appendChild(b); b.focus(); });
    await t.page.keyboard.type('a');
    assert.equal(await ta.inputValue(), '');
    // Read only (not "send"): nothing is typed into it.
    await t.page.evaluate(() => { document.getElementById('x').remove(); document.activeElement.blur(); });
    await t.page.evaluate(() => yahuiChat.setComposer({mode: 'readonly', canSend: false, sendReason: 'not_bound', canStop: false}));
    await t.frame();
    await t.page.keyboard.type('z');
    assert.notEqual(await ta.count() ? await ta.inputValue().catch(() => '') : '', 'z');
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});
