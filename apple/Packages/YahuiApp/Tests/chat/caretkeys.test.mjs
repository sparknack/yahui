// node --test apple/Packages/YahuiApp/Tests/chat/caretkeys.test.mjs
// macOS text keys work in the composer (⌘↓ did not go to the
// end of the last line): ⌘↓ / ⌘↑ move the caret to the end / start of the
// text, ⇧⌘↓ / ⇧⌘↑ select to there. ⌘↓ jumps the conversation to its latest
// message only when the composer is empty or the caret is already at its end.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
const TEXT = 'first line\nsecond line\nthird line';

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: ⌘↓ / ⌘↑ in the composer move the caret; ⌘↓ at the end jumps to the latest`,
    {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
      const t = await openPage({width: 900, height: 700, engine});
      try {
        await load(t.page, longConversation(40));
        await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
        await t.frame();
        const ta = t.page.locator('#composer-input');
        await ta.click();
        await t.page.keyboard.insertText(TEXT);
        const caret = () => ta.evaluate(el => [el.selectionStart, el.selectionEnd]);
        // A page whose key handler swallows the key leaves the caret where it was:
        // put it in the middle of the first line first.
        await ta.evaluate(el => el.setSelectionRange(3, 3));
        // The ⌘-arrow caret moves are the web view's native text bindings (not run by
        // a synthetic key): the check is that the page leaves the key to the text
        // field (not prevented) and moves no caret itself.
        const prevented = key => t.page.evaluate(k => {
          const el = document.getElementById('composer-input');
          const ev = new KeyboardEvent('keydown', {key: k.key, metaKey: true, shiftKey: !!k.shift, bubbles: true, cancelable: true});
          el.dispatchEvent(ev);
          return ev.defaultPrevented;
        }, key);
        assert.equal(await prevented({key: 'ArrowDown'}), false, '⌘↓ with the caret mid-text is the text field\'s');
        assert.equal(await prevented({key: 'ArrowDown', shift: true}), false, '⇧⌘↓ selects (the text field\'s)');
        assert.equal(await prevented({key: 'ArrowUp'}), false);
        assert.equal(await prevented({key: 'ArrowUp', shift: true}), false);
        assert.deepEqual(await caret(), [3, 3], 'no handler moved the caret by itself');
        // The caret at the end: ⌘↓ is the conversation's (jump to the latest).
        await ta.evaluate(el => el.setSelectionRange(el.value.length, el.value.length));
        assert.equal(await prevented({key: 'ArrowDown'}), true, '⌘↓ at the end jumps to the latest');
        assert.equal(await prevented({key: 'ArrowDown', shift: true}), false, '⇧⌘↓ never jumps');
        // An empty composer: ⌘↓ jumps too.
        await ta.fill('');
        assert.equal(await prevented({key: 'ArrowDown'}), true);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
}
