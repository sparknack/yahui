// node --test apple/Packages/YahuiApp/Tests/chat/schedules.test.mjs
// Wakeups and schedules (`live.schedules`) as pins above the dock (design
// `schedulechip`, minimal form): "Next: <time> · <label>", soonest first, the
// raw schedule in the tooltip; a schedule whose next time is unknown says
// "Scheduled"; none left draws nothing. Constructed protocol data only.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

const todayAt = (h, m) => { const d = new Date(); d.setHours(h, m, 0, 0); return d.toISOString(); };
const tomorrowAt = (h, m) => { const d = new Date(); d.setDate(d.getDate() + 1); d.setHours(h, m, 0, 0); return d.toISOString(); };
const wake = {id: 'toolu_w1', kind: 'wakeup', label: 'check the build', next_at: todayAt(14, 30), recurring: false};
const cron = {id: 'cron-1', kind: 'cron', label: 'Every day at 03:00', next_at: tomorrowAt(3, 0), recurring: true, expression: '0 3 * * *'};
const early = {id: 'cron-2', kind: 'cron', label: 'Hourly report', next_at: todayAt(9, 5), recurring: true, expression: '5 * * * *'};
const unknown = {id: 'cron-3', kind: 'cron', recurring: true, expression: '0 9 * * 1'};
const live = schedules => ({activity: {state: 'idle'}, requests: [], queue: [], schedules, settings: [], tasks: []});

test('projection: the dock carries the schedules, soonest first, one without a time last', () => {
  const d = P.project({items: [], turns: {}, live: live([unknown, cron, wake, early])}).dock;
  assert.deepEqual(d.schedules.map(s => s.id), ['cron-2', 'toolu_w1', 'cron-1', 'cron-3']);
  assert.deepEqual(P.project({items: [], turns: {}, live: live([])}).dock.schedules, []);
});

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: schedule pins say the next time and the label; gone when the agent drops them`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: [], turns: [], live: live([cron, wake])});
      await t.frame();
      const pins = () => t.page.evaluate(() => [...document.querySelectorAll('#dock-activity .pin.sched')].map(p => ({
        id: p.dataset.schedule, kind: p.dataset.kind, text: p.innerText.replace(/\s+/g, ' ').trim(),
        aria: p.getAttribute('aria-label'), title: p.getAttribute('title'), clock: !!p.querySelector('.pi-ic.clock'),
        height: p.getBoundingClientRect().height,
      })));
      const set = async s => { await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(s)); await t.frame(); return pins(); };

      const two = await pins();
      assert.equal(two.length, 2, 'one pin per schedule');
      assert.deepEqual(two.map(p => p.id), ['toolu_w1', 'cron-1'], 'soonest first');
      assert.equal(two[0].text, 'Next: 14:30 · check the build');
      assert.equal(two[0].aria, 'Next: 14:30 · check the build');
      assert.equal(two[0].kind, 'wakeup');
      assert.ok(two[0].clock, 'the clock mark');
      assert.ok(two[0].height > 0, 'drawn');
      // Not today: the date comes with the time; the raw schedule is in the tooltip.
      assert.match(two[1].text, /^Next: .+, 03:00 · Every day at 03:00$/);
      assert.match(two[1].title, /^0 3 \* \* \* · recurring · /);

      const three = await set([cron, wake, unknown]);
      assert.equal(three[2].text, 'Scheduled · 0 9 * * 1', 'no next time: said so, the expression as its label');

      // A fired wakeup leaves the list: its pin goes.
      const one = await set([cron]);
      assert.deepEqual(one.map(p => p.id), ['cron-1']);
      assert.deepEqual(await set([]), [], 'none left: no pins');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
