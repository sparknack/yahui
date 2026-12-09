// node --test apple/Packages/YahuiApp/Tests/chat/usagemeter.test.mjs
// Provider rate limits are account level (design usagemeter: "not repeated per tab or pane, and
// they're not in the composer"): the app shell's sidebar footer draws them (ShellUI
// UsageMeterView, from the client library's usage book), the chat page never does. With
// `info.rate_limits` given, the composer has no meter: no bars, no percent, nothing that names a
// window. The context ring stays, and so does the banner of a usage limit the agent is blocked on
// (`live.limit`, LimitBanner). CONSTRUCTED data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const turn = {id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed'};
const item = {id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', created_at: '2026-01-01T10:00:00Z', blocks: [{type: 'text', body: {text: 'hi'}}]};
const RATE_LIMITS = [{window: '10080m', used_percent: 41, resets_at: '2030-01-05T16:00:00Z', observed_at: '2030-01-01T10:00:00Z'},
  {window: '300m', used_percent: 86, resets_at: '2030-01-01T16:00:00Z', observed_at: '2030-01-01T10:00:00Z'}];
const LIMIT = {window: '300m', resets_at: '2030-01-01T16:00:00Z', message: 'You have hit your usage limit.'};

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the composer draws no rate-limit meter; the context ring and the limit banner stay`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: [item], turns: [turn], info: {context: {used_tokens: 50000, window_tokens: 200000}, rate_limits: RATE_LIMITS},
        live: {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks: [], limit: LIMIT}});
      await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, canStop: false}));
      await t.frame();
      const seen = () => t.page.evaluate(() => {
        const box = document.getElementById('composer');
        const shown = e => e.checkVisibility({visibilityProperty: true}) && !e.closest('[hidden]');
        const words = [...box.querySelectorAll('*')].filter(shown)
          .flatMap(e => [e.getAttribute('title'), e.getAttribute('aria-label')]).filter(Boolean).join('\n');
        const ring = box.querySelector('.mc-ctx');
        const banner = document.querySelector('#dock-activity .tb.bad');
        return {meters: box.querySelectorAll('.um, .bars, .bar').length, text: box.textContent, words,
          ring: !!ring && shown(ring), banner: banner && banner.textContent};
      });
      const a = await seen();
      assert.equal(a.meters, 0, 'no meter, no bars');
      assert.doesNotMatch(a.text, /86|41/, 'no window\'s percent');
      assert.doesNotMatch(a.words, /5-hour|Weekly|Usage limits|86%|41%/, 'no window in a tooltip or label');
      assert.ok(a.ring, 'the context ring is drawn');
      assert.match(a.banner || '', /limit/, 'the limit banner is drawn');

      // A new reading changes nothing in the composer.
      await t.page.evaluate(rl => yahuiChat.apply({header: {info: {context: {used_tokens: 50000, window_tokens: 200000}, rate_limits: rl}}}),
        [{window: '300m', used_percent: 100, resets_at: '2030-01-01T16:00:00Z'}]);
      await t.frame();
      const b = await seen();
      assert.equal(b.meters, 0);
      assert.doesNotMatch(b.text, /100/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
