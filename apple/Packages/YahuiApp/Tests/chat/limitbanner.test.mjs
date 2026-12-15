// node --test apple/Packages/YahuiApp/Tests/chat/limitbanner.test.mjs
// The usage-limit banner (`live.limit`) counts down to the time the limit
// ends and says whether the agent goes on by itself then, by
// `auto_continue`: scheduled "continues automatically" (counting down to
// `continues_at` when the agent names it), "about to continue" from the
// moment that time passes, drawn again by the page's own clock with nothing
// new from the source (and the countdown again when the device's clock goes
// back before that time); awaiting_user: the limit has reset and the agent
// waits for the user, whose message the composer sends; unknown (or a word
// the page does not know) the reset only, nothing said about continuing;
// cancelled or absent (the agent never goes on by itself) "won't continue
// automatically". No time: the source's message. The window by the name the
// host gives it (the usage meter's), else as it is. The page decides by these
// fields only, never by the agent. The words alone: limitwords.test.mjs.
// CONSTRUCTED data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const live = limit => ({activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks: [], limit});
// The banner as drawn: its text, its hover, its countdown and the time that counts down to.
const read = page => page.evaluate(() => {
  const b = document.querySelector('#dock-activity .tb.bad');
  const cd = b && b.querySelector('[data-until]');
  return b && {text: b.textContent, title: b.getAttribute('title'), cd: cd && cd.textContent, until: cd && cd.dataset.until};
});

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the limit banner counts down and says whether the agent continues by itself`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 800, height: 700});
    try {
      const c = longConversation(2);
      const at = new Date(Date.now() + 2 * 3600e3).toISOString();
      const banner = async limit => {
        await load(t.page, Object.assign({}, c, {live: live(limit)}));
        await t.frame();
        return read(t.page);
      };
      const message = 'Invented limit words · back later';

      // It goes on by itself at that time.
      let b = await banner({auto_continue: 'scheduled', continues_at: at, resets_at: at, message});
      assert.ok(b, 'the banner is drawn');
      assert.match(b.text, /Usage limit/);
      assert.match(b.text, /continues automatically in/);
      assert.doesNotMatch(b.text, /won’t continue/);
      assert.equal(b.until, at, 'counts down to continues_at');
      assert.match(b.cd, /^1:59:\d\d$/, `a countdown (${b.cd})`);
      assert.equal(b.title, message, 'the source’s words on hover');

      // It goes on by itself, at a time it does not name: the reset, and that it continues.
      b = await banner({auto_continue: 'scheduled', resets_at: at, message});
      assert.match(b.text, /resets in .* · continues automatically · /);
      assert.doesNotMatch(b.text, /won’t continue/);
      assert.equal(b.until, at, 'counts down to resets_at');

      // Not known whether it goes on by itself: the reset only.
      b = await banner({auto_continue: 'unknown', resets_at: at, message});
      assert.match(b.text, /resets in/);
      assert.doesNotMatch(b.text, /continue/, `nothing about continuing (${b.text})`);
      assert.equal(b.until, at, 'counts down to resets_at');
      assert.equal(b.title, message, 'the source’s words on hover');

      // The agent said it will no longer go on by itself.
      b = await banner({auto_continue: 'cancelled', resets_at: at, message});
      assert.match(b.text, /resets in .* · won’t continue automatically · /);
      assert.equal(b.until, at);

      // It never goes on by itself (no auto_continue): the user sends the next message once it resets.
      b = await banner({window: '300m', resets_at: at, message});
      assert.match(b.text, /300m limit/);
      assert.match(b.text, /resets in/);
      assert.match(b.text, /won’t continue automatically/);
      assert.equal(b.until, at, 'counts down to resets_at');
      assert.match(b.cd, /^1:59:\d\d$/);

      // No time known: the source's message, no countdown.
      b = await banner({message});
      assert.match(b.text, /Invented limit words/);
      assert.doesNotMatch(b.text, /continue/);
      assert.equal(b.cd, null);
      b = await banner({auto_continue: 'unknown', message});
      assert.match(b.text, /Invented limit words/);
      assert.doesNotMatch(b.text, /continue/);
      b = await banner({auto_continue: 'scheduled', message});
      assert.match(b.text, /Invented limit words · back later · continues automatically/);

      // A value this page does not know reads as unknown: the reset only.
      b = await banner({auto_continue: 'later', continues_at: at, resets_at: at, message});
      assert.match(b.text, /resets in/);
      assert.doesNotMatch(b.text, /continue/, `nothing about continuing (${b.text})`);
      assert.equal(b.until, at);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: once continues_at has passed the banner says it is about to continue, without a new message; the clock set back, the countdown again`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 800, height: 700});
    try {
      const message = 'Invented limit words · back later';
      // The page's clock, held: only the date is faked; the page's own interval runs on real time.
      const now = new Date('2030-01-01T10:00:00Z');
      await t.page.clock.setFixedTime(now);
      const at = new Date(now.getTime() + 60e3).toISOString();
      await load(t.page, Object.assign({}, longConversation(2), {live: live({auto_continue: 'scheduled', continues_at: at, resets_at: at, message})}));
      await t.frame();
      let b = await read(t.page);
      assert.match(b.text, /continues automatically in/);
      assert.equal(b.cd, '1:00');
      // The clock ticks while the time has not come: still the countdown.
      await t.page.waitForTimeout(1200);
      b = await read(t.page);
      assert.match(b.text, /continues automatically in/, `still counting down (${b.text})`);

      // continues_at passes; the source says nothing new: the banner changes by itself.
      await t.page.clock.setFixedTime(new Date(now.getTime() + 61e3));
      await t.page.waitForFunction(() => /about to continue/.test((document.querySelector('#dock-activity .tb.bad') || {}).textContent || ''), null, {timeout: 4000});
      b = await read(t.page);
      assert.match(b.text, /^Usage limit\s*about to continue$/, b.text);
      assert.equal(b.cd, null, 'no countdown');
      assert.equal(b.title, message, 'the source’s words on hover');

      // The device's clock goes back before continues_at; the source says nothing new: the countdown comes back by
      // itself, and about to continue again once the time passes.
      await t.page.clock.setFixedTime(new Date(now.getTime() + 30e3));
      await t.page.waitForFunction(() => /continues automatically in/.test((document.querySelector('#dock-activity .tb.bad') || {}).textContent || ''), null, {timeout: 4000});
      b = await read(t.page);
      assert.equal(b.until, at, 'counts down to continues_at again');
      assert.equal(b.cd, '0:30');
      await t.page.clock.setFixedTime(new Date(now.getTime() + 62e3));
      await t.page.waitForFunction(() => /about to continue/.test((document.querySelector('#dock-activity .tb.bad') || {}).textContent || ''), null, {timeout: 4000});

      // Drawn after the time: about to continue at once.
      await load(t.page, Object.assign({}, longConversation(2), {live: live({window: '300m', auto_continue: 'scheduled', continues_at: new Date(now.getTime() - 5e3).toISOString(), message})}));
      await t.frame();
      b = await read(t.page);
      assert.match(b.text, /^300m limit\s*about to continue$/, b.text);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // The window as the sidebar's usage meter names it: the host gives the names (the header's `window_names`, one
  // rule for both); a window it does not name, as it is.
  test(`${engine}: the limit's window by the name the host gives it, else as it is`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 800, height: 700});
    try {
      const at = new Date(Date.now() + 2 * 3600e3).toISOString();
      await load(t.page, longConversation(2));
      // As the host sends it: the live state and the names in one header.
      const show = (limit, names) => t.page.evaluate(([l, n]) => yahuiChat.apply({header: {live: l, window_names: n}}), [live(limit), names]);
      await show({window: 'five_hour', resets_at: at, message: 'Invented limit words'}, {five_hour: '5-hour'});
      await t.frame();
      let b = await read(t.page);
      assert.match(b.text, /^5-hour limit\s*resets in/, b.text);
      assert.doesNotMatch(b.text, /five_hour/);
      await show({window: 'seven_day', auto_continue: 'scheduled', resets_at: at}, {seven_day: 'Weekly'});
      await t.frame();
      assert.match((await read(t.page)).text, /^Weekly limit\s*resets in/);
      // Not named: the word as it is.
      await show({window: 'premium_requests', resets_at: at}, {});
      await t.frame();
      assert.match((await read(t.page)).text, /^premium_requests limit/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: awaiting_user: the limit has reset, the agent waits for the user, and the composer sends`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 800, height: 700});
    try {
      const message = 'Invented limit words · back later';
      const past = new Date(Date.now() - 60e3).toISOString();
      await load(t.page, Object.assign({}, longConversation(2), {live: live({auto_continue: 'awaiting_user', resets_at: past, message}),
        capabilities: {available: ['prompt.submit'], unavailable: {'agent.interrupt': 'not_working'}}}));
      await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, sendReason: null}));
      await t.frame();
      const b = await read(t.page);
      assert.match(b.text, /^Usage limit\s*has reset · waiting for you to continue$/, b.text);
      assert.equal(b.cd, null, 'no countdown');
      assert.equal(b.title, message, 'the source’s words on hover');

      // Sending is how the user continues: the limit state does not hold the composer.
      const d = await t.dbg();
      assert.equal(d.composer.inputDisabled, false);
      await t.page.fill('#composer-input', 'Please go on.');
      await t.page.press('#composer-input', 'Enter');
      await t.frame();
      const sent = t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'send').map(m => m.text);
      assert.deepEqual(sent, ['Please go on.']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
