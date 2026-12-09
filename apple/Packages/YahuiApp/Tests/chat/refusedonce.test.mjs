// node --test apple/Packages/YahuiApp/Tests/chat/refusedonce.test.mjs
// A refused send reaches the page twice: as the send's receipt (sendResult)
// and as the outbox entry for the same command (setOutbox). The composer
// says it once ("Not sent", its text editable again), the
// outbox's entry is let go at once (dismissed, drawn nowhere), and one
// Dismiss clears the line. Either order of arrival. Constructed protocol data only.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: true, stopReason: null};
const REFUSED = {commandId: 'c1', kind: 'prompt.submit', text: 'confirm test one', receipt: 'refused', reason: 'binding_changed', message: 'the binding changed', resolved: false, unseen: false};
const RECEIPT = {receipt: 'refused', reason: 'binding_changed', message: 'the binding changed', commandId: 'c1'};

for (const engine of ['chromium', 'webkit']) {
  for (const order of ['receipt first', 'outbox first']) {
    test(`${engine}: a refused send (${order}) is said once, in the composer; one Dismiss clears it`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
      const t = await openPage({engine, width: 900, height: 800});
      try {
        const c = longConversation(2);
        c.capabilities = {available: ['prompt.submit', 'agent.interrupt'], unavailable: {}};
        await load(t.page, c);
        await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
        const tray = async () => { await t.frame(); return t.page.$eval('#tray', e => e.innerText.replace(/\s+/g, ' ').trim()); };
        const said = () => t.page.$$eval('#composer-st:not([hidden]), #rows .unkb, #tray .unkb', es => es.map(e => e.innerText.replace(/\s+/g, ' ').trim()));
        await t.page.fill('#composer-input', REFUSED.text);
        await t.page.press('#composer-input', 'Enter');
        await t.page.evaluate(([r, o, first]) => {
          if (first) { yahuiChat.sendResult(r); yahuiChat.setOutbox([o]); } else { yahuiChat.setOutbox([o]); yahuiChat.sendResult(r); }
        }, [RECEIPT, REFUSED, order === 'receipt first']);
        assert.equal(await tray(), '');
        assert.deepEqual(await said(), ['Not sent · The agent or its session changed Dismiss']);
        assert.equal(await t.page.$eval('#composer-input', ta => ta.readOnly ? 'read-only' : ta.value), REFUSED.text);
        const dismissed = t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'dismiss').map(m => m.commandId);
        assert.deepEqual(dismissed, ['c1'], 'the entry is let go');
        await t.page.click('#composer-st [data-act="dismiss-receipt"]');
        // The host drops the entry.
        await t.page.evaluate(() => yahuiChat.setOutbox([]));
        assert.equal(await tray(), '');
        assert.deepEqual(await said(), [], 'nothing comes back for the same send');
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}
