// node --test apple/Packages/YahuiApp/Tests/chat/composerhide.test.mjs
// Show or Hide Composer (the host's `yahuiChat.setComposerHidden`): hidden, the composer is gone and the
// messages take its space, while the queued rows (the tray) and the live-work bar (the dock's work strip) stay;
// with nothing else in the dock the list reaches the pane's bottom. Shown again, the composer is back and
// has the keyboard. Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: true, stopReason: null};
const TEXT = 'Please also list the largest file.';
// A running task: the work strip (the live-work bar).
const TASKS = [{id: 's1', kind: 'subagent', state: 'running', title: 'helper', launched_by: 't:x'}];
const live = queue => ({activity: {state: 'working'}, requests: [], queue, schedules: [], settings: [], tasks: TASKS});

async function setUp(engine, {held}) {
  const t = await openPage({engine, width: 900, height: 800});
  const c = longConversation(6);
  // The agent holds the page's own send (the same text): the outbox row says Queued in the tray.
  c.live = live(held ? [{id: 'screen:0', text: {text: TEXT}, delivery: 'queued'}] : []);
  c.capabilities = {available: ['prompt.submit', 'agent.interrupt'], unavailable: {}};
  if (!held) c.live = null;
  await load(t.page, c);
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  if (held) {
    await t.page.evaluate(o => yahuiChat.setOutbox(o),
      [{commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'delivered', resolved: false, unseen: false}]);
  }
  await t.frame();
  await t.frame();
  // The dock's layout as the list sees it (set a frame after the dock resized), and what is shown.
  t.state = async () => {
    await t.frame();
    await t.frame();
    return t.page.evaluate(() => {
      const h = s => { const e = document.querySelector(s); return e ? e.getBoundingClientRect().height : 0; };
      const root = getComputedStyle(document.documentElement);
      return {
        composer: h('#composer'), tray: h('#tray'), activity: h('#dock-activity'),
        listBottom: parseFloat(root.getPropertyValue('--list-bottom')) || 0,
        dockH: parseFloat(root.getPropertyValue('--dock-h')) || 0,
        focused: document.activeElement && document.activeElement.id,
      };
    });
  };
  return t;
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: hidden, the composer's space goes to the messages and the queued rows and live bar stay; shown, it has the keyboard`, opts, async () => {
    const t = await setUp(engine, {held: true});
    try {
      await t.page.evaluate(() => yahuiChat.focusComposer());
      const before = await t.state();
      assert.ok(before.composer > 20, `a composer: ${before.composer}px`);
      assert.ok(before.tray > 0, 'a queued row in the tray');
      assert.ok(before.activity > 0, 'the live-work bar');
      assert.match(await t.page.$eval('#tray', e => e.innerText), /Queued/);
      assert.ok(await t.page.$('#dock-activity [data-strip="work"]'), 'the work strip');
      assert.equal(before.focused, 'composer-input');

      await t.page.evaluate(() => yahuiChat.setComposerHidden(true));
      const hidden = await t.state();
      assert.equal(hidden.composer, 0, 'no composer');
      assert.ok(hidden.tray > 0, 'the queued row stays');
      assert.ok(hidden.activity > 0, 'the live-work bar stays');
      assert.match(await t.page.$eval('#tray', e => e.innerText), /Queued/);
      assert.ok(await t.page.$('#dock-activity [data-strip="work"]'), 'the work strip stays');
      assert.ok(before.dockH - hidden.dockH >= before.composer - 1, `the dock lost the composer's height: ${before.dockH} → ${hidden.dockH}`);
      assert.ok(before.listBottom - hidden.listBottom >= before.composer - 1,
        `the list reaches down by the composer's height: ${before.listBottom} → ${hidden.listBottom}`);
      assert.notEqual(hidden.focused, 'composer-input', 'a hidden composer has no keyboard');

      const shownAndFocused = await t.page.evaluate(() => yahuiChat.setComposerHidden(false));
      assert.equal(shownAndFocused, true);
      const shown = await t.state();
      assert.ok(Math.abs(shown.composer - before.composer) <= 1, `the composer is back: ${shown.composer}px`);
      assert.equal(shown.focused, 'composer-input', 'the composer has the keyboard');
      assert.ok(Math.abs(shown.listBottom - before.listBottom) <= 1, 'the list ends where it did');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: hidden with nothing else in the dock, the list reaches the pane's bottom`, opts, async () => {
    const t = await setUp(engine, {held: false});
    try {
      const before = await t.state();
      assert.ok(before.composer > 20 && before.tray === 0 && before.activity === 0, JSON.stringify(before));
      assert.ok(before.listBottom >= before.composer, `the list ends at the composer: ${before.listBottom}`);

      await t.page.evaluate(() => yahuiChat.setComposerHidden(true));
      const hidden = await t.state();
      assert.equal(hidden.composer, 0);
      assert.equal(hidden.listBottom, 0, 'the list ends at the pane\'s bottom');

      await t.page.evaluate(() => yahuiChat.setComposerHidden(false));
      const shown = await t.state();
      assert.equal(shown.focused, 'composer-input');
      assert.ok(Math.abs(shown.listBottom - before.listBottom) <= 1, `${before.listBottom} → ${shown.listBottom}`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
