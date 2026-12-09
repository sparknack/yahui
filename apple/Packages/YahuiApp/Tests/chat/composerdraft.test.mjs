// node --test apple/Packages/YahuiApp/Tests/chat/composerdraft.test.mjs
// The composer's draft belongs to its conversation (00 decisions: a pane that
// changes conversation keeps the old one's draft local and never carries it
// over). The host resets the page for another conversation with that
// conversation's key and saved draft (`reset({draftKey, draft})`); the page
// saves every draft under the key it was typed for, a save still waiting
// included, and a reset without a key (the same conversation read again)
// keeps the draft. Held messages stay with their conversation too.
// Constructed data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
const SIGNED_OUT = {mode: 'send', canSend: false, sendReason: 'signed_out', canStop: false, stopReason: 'not_working'};

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: a draft stays with the conversation it was typed for`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 600, height: 700});
    try {
      const show = async (o, composer = SEND) => {
        await t.page.evaluate(([o, comp]) => {
          const c = window.__conv;
          yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''});
          yahuiChat.reset(o);
          yahuiChat.apply({header: {turns: c.turns, info: {}, live: null, capabilities: {available: ['prompt.submit'], unavailable: {}}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
          yahuiChat.setComposer(comp);
        }, [o, composer]);
        await t.frame();
      };
      await t.page.evaluate(c => { window.__conv = c; }, longConversation(1));
      const value = () => t.page.$eval('#composer-input', ta => ta.value);
      const drafts = () => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'draft');

      await show({draftKey: 'm/codex-1', draft: ''});
      await t.page.click('#composer-input');
      await t.page.keyboard.insertText('Which port does the server use?');
      // Another conversation in the same pane before the draft's save went out.
      await show({draftKey: 'm/pi-1', draft: ''});
      assert.equal(await value(), '', 'the other conversation has no draft');
      assert.deepEqual(drafts().at(-1), {type: 'draft', text: 'Which port does the server use?', key: 'm/codex-1'}, 'saved under its own conversation');
      await t.page.click('#composer-input');
      await t.page.keyboard.insertText('Also cover an empty notes list');
      await t.page.waitForTimeout(400);
      assert.deepEqual(drafts().at(-1), {type: 'draft', text: 'Also cover an empty notes list', key: 'm/pi-1'});
      assert.ok(!drafts().some(d => d.key === 'm/pi-1' && /port/.test(d.text)), 'the first draft never saved as the second conversation\'s');

      // Back: the host gives the saved draft; the same conversation read again keeps it.
      await show({draftKey: 'm/codex-1', draft: 'Which port does the server use?'});
      assert.equal(await value(), 'Which port does the server use?');
      await show({});
      assert.equal(await value(), 'Which port does the server use?', 'a reset without a key keeps the draft');

      // A held message (signed out) is part of its conversation's saved draft and stays there.
      await show({}, SIGNED_OUT);
      await t.page.fill('#composer-input', 'Held text');
      await t.page.press('#composer-input', 'Enter');
      await t.frame();
      assert.equal(await t.page.locator('#tray .yx-qi.held').count(), 1);
      assert.deepEqual(drafts().at(-1), {type: 'draft', text: 'Held text', key: 'm/codex-1'});
      await show({draftKey: 'm/pi-1', draft: 'Also cover an empty notes list'});
      assert.equal(await t.page.locator('#tray .yx-qi.held').count(), 0, 'not shown for the other conversation');
      assert.equal(await value(), 'Also cover an empty notes list');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
