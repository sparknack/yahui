// node --test apple/Packages/YahuiApp/Tests/chat/terminalanswer.test.mjs
// A command the agent answers only in its terminal (`behavior:
// terminal_answer`, e.g. `/btw`): the composer says "<agent> answers /btw in
// its terminal" with Open terminal, with or without arguments; once
// delivered, the user message it is in the transcript says it
// is answered in the terminal, with Open terminal; nothing in the tray.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const commands = {
  agent: 'example', table_version: '1.0.0',
  commands: [
    {text: '/btw', argument_hint: '[question]', description: 'Ask a side question', behavior: 'terminal_answer', origin: 'builtin', provenance: 't'},
    {text: '/model', argument_hint: '[model]', description: 'Switch the model', behavior: 'picker', origin: 'builtin', provenance: 't'},
  ],
};
const TEXT = '/btw why is this slow?';
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'delivered', resolved: false, unseen: false}, x);

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: a terminal-answer command says where it is answered, before and after sending`, opts, async () => {
    const t = await openPage({engine, width: 900, height: 800});
    try {
      const c = longConversation(2);
      c.agentName = 'Example Agent';
      c.capabilities = {available: ['prompt.submit', 'agent.interrupt'], unavailable: {}};
      await load(t.page, c);
      await t.page.evaluate(cmds => { yahuiChat.setComposer({mode: 'send', canSend: true, canStop: true}); yahuiChat.commands(cmds); }, commands);
      await t.frame();
      const warn = async () => {
        const el = await t.page.$('#cmdmenu .cmdwarn');
        return el ? { text: (await el.innerText()).replace(/\s+/g, ' ').trim(), kind: await el.getAttribute('data-kind'), term: await el.$('[data-act="open-terminal"]') != null } : null;
      };
      // Bare and with a question: the same words, and the terminal offered.
      for (const draft of ['/btw', TEXT]) {
        await t.page.fill('#composer-input', '');
        await t.page.type('#composer-input', draft);
        await t.page.keyboard.press('Escape');
        await t.frame();
        const w = await warn();
        assert.ok(w, `a hint for ${draft}`);
        assert.equal(w.kind, 'terminal_answer');
        assert.match(w.text, /^Example Agent answers \/btw in its terminal/);
        assert.doesNotMatch(w.text, /picker/);
        assert.ok(w.term, 'Open terminal');
      }
      // A picker with arguments still says nothing (its direct form).
      await t.page.fill('#composer-input', '');
      await t.page.type('#composer-input', '/model x');
      await t.frame();
      assert.equal(await warn(), null);

      // Delivered: answered in the terminal, said under the message.
      const tray = () => t.page.$eval('#tray', e => e.innerText.replace(/\s+/g, ' ').trim());
      const row = key => t.page.locator(`#rows .row[data-key="${key}"]`);
      await t.page.evaluate(o => yahuiChat.setOutbox(o), [entry({})]);
      await t.frame();
      assert.equal(await tray(), '');
      assert.match((await row('sent:c1').innerText()).replace(/\s+/g, ' '), /^\/btw why is this slow\? Sent · Example Agent answers it in its terminal Open terminal$/);
      assert.equal(await row('sent:c1').locator('.unkb [data-act="open-terminal"]').count(), 1);
      // A plain message delivered is the user message alone (waiting for the record).
      await t.page.evaluate(o => yahuiChat.setOutbox(o), [entry({commandId: 'c2', text: 'hello'})]);
      await t.frame();
      assert.equal(await tray(), '');
      assert.equal((await row('sent:c2').innerText()).trim(), 'hello');
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });
}
