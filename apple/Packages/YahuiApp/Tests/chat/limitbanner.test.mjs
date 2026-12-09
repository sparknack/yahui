// node --test apple/Packages/YahuiApp/Tests/chat/limitbanner.test.mjs
// The usage-limit banner (`live.limit`) counts down to the time the limit
// ends and says whether the agent goes on by itself then, by
// `auto_continue`: scheduled "continues automatically" (counting down to
// `continues_at` when the agent names it); unknown the reset only, nothing
// said about continuing; cancelled or absent (the agent never goes on by
// itself) "won't continue automatically". No time: the source's message.
// The page decides by these fields only, never by the agent. The words
// alone: limitwords.test.mjs. CONSTRUCTED data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const live = limit => ({activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks: [], limit});

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the limit banner counts down and says whether the agent continues by itself`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 800, height: 700});
    try {
      const c = longConversation(2);
      const at = new Date(Date.now() + 2 * 3600e3).toISOString();
      const banner = async limit => {
        await load(t.page, Object.assign({}, c, {live: live(limit)}));
        await t.frame();
        return t.page.evaluate(() => {
          const b = document.querySelector('#dock-activity .tb.bad');
          const cd = b && b.querySelector('[data-until]');
          return b && {text: b.textContent, title: b.getAttribute('title'), cd: cd && cd.textContent, until: cd && cd.dataset.until};
        });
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
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
