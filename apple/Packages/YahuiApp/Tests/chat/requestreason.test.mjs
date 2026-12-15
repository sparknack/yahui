// node --test apple/Packages/YahuiApp/Tests/chat/requestreason.test.mjs
// A permission's reason (Request.message, 03.03 §6): why the agent asks
// ("Quoted text in this command can't be checked before it runs"), a blank
// line, then its question. The card draws it between the command and the
// buttons, its lines kept. A message without a reason is its question alone.
// Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, firstMessage, skip, skipWebKit} from './pagekit.mjs';

const caps = {available: ['request.answer'], unavailable: {'prompt.submit': 'request_pending'}};
const live = (...requests) => ({activity: {state: 'idle'}, requests, queue: [], schedules: [], settings: [], tasks: []});
const permission = message => ({
  id: 'rq_p', kind: 'permission', title: 'Bash command', subject: {command: "printf '%s\\n' x > out.txt"},
  ...(message ? {message: {text: message}} : {}),
  options: [{id: 'o1', label: 'Yes', kind: 'allow_once'}, {id: 'o2', label: 'No', kind: 'reject_once'}],
});

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: a permission's reason sits between its command and its buttons, its lines kept`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {...firstMessage(), live: live(permission("Quoted text in this command can't be checked\nbefore it runs\n\nDo you want to proceed?")), capabilities: caps});
      await t.frame();
      const card = t.page.locator('#dock-activity .yx-card.req');
      const msg = card.locator('.rq-msg');
      assert.equal(await msg.count(), 1);
      assert.equal(await msg.evaluate(el => el.innerText), "Quoted text in this command can't be checked\nbefore it runs\n\nDo you want to proceed?");
      const box = l => l.evaluate(el => { const r = el.getBoundingClientRect(); return {top: r.top, bottom: r.bottom}; });
      const cmd = await box(card.locator('.yx-cmd').first());
      const m = await box(msg);
      const btn = await box(card.locator('[data-act="answer"]').first());
      assert.ok(cmd.bottom <= m.top, `under the command: ${JSON.stringify([cmd, m])}`);
      assert.ok(m.bottom <= btn.top, `above the buttons: ${JSON.stringify([m, btn])}`);

      // Only the question: one line.
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(permission('Do you want to proceed?')));
      await t.frame();
      assert.equal(await card.locator('.rq-msg').evaluate(el => el.innerText), 'Do you want to proceed?');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
