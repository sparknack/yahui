// node --test apple/Packages/YahuiApp/Tests/chat/contextring.test.mjs
// The context ring (`info.context`) among the composer's controls: a button (without the agent's
// breakdown nothing happens on a click and nothing on hover says it can be clicked; with one:
// contextbreakdown.test.mjs) with the page's own tooltip instead of the system's slow one: "Context 50k / 200k · 25%" about 150 ms
// after the pointer comes over it, gone when it leaves; the same when the ring takes the keyboard,
// gone when it loses it or on Esc. The same words are its label. CONSTRUCTED data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const turn = {id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed'};
const item = {id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', created_at: '2026-01-01T10:00:00Z', blocks: [{type: 'text', body: {text: 'hi'}}]};
const TEXT = 'Context 50k / 200k · 25%';

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the context ring's own tooltip: on hover after ~150 ms, on keyboard focus, gone on leave, blur and Esc`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: [item], turns: [turn], info: {context: {used_tokens: 50000, window_tokens: 200000}}});
      await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, canStop: false}));
      await t.frame();
      const tip = () => t.page.evaluate(() => {
        const ring = document.querySelector('#composer .mc-ctx'), el = document.querySelector('[role="tooltip"]');
        if (!el || !el.checkVisibility()) return null;
        const r = el.getBoundingClientRect(), b = ring.getBoundingClientRect();
        return {text: el.textContent, above: r.bottom <= b.top + 1, inWindow: r.left >= 0 && r.right <= innerWidth && r.top >= 0,
          described: ring.getAttribute('aria-describedby') === el.id};
      });
      const ring = await t.page.evaluate(() => {
        const r = document.querySelector('#composer .mc-ctx');
        return {tag: r.tagName, type: r.type, title: r.title, label: r.getAttribute('aria-label'), cursor: getComputedStyle(r).cursor, hidden: r.hidden};
      });
      assert.deepEqual(ring, {tag: 'BUTTON', type: 'button', title: '', label: TEXT, cursor: 'default', hidden: false},
        'a button, labelled, no system tooltip, no pointer cursor');

      // The pointer over it: nothing at once, the tooltip a moment later, above the ring; gone when it leaves.
      await t.page.hover('#composer .mc-ctx');
      assert.equal(await tip(), null, 'not at once');
      await t.page.waitForTimeout(350);
      const a = await tip();
      assert.ok(a, 'shown after the delay');
      assert.equal(a.text, TEXT);
      assert.ok(a.above && a.inWindow, JSON.stringify(a));
      assert.equal(await t.page.evaluate(() => getComputedStyle(document.querySelector('#composer .mc-ctx')).cursor), 'default', 'no clickable look on hover');
      await t.page.mouse.move(5, 5);
      await t.frame();
      assert.equal(await tip(), null, 'gone when the pointer leaves');

      // The keyboard: focus shows it (the same words), blur and Esc hide it.
      await t.page.focus('#composer .mc-ctx');
      await t.page.waitForTimeout(350);
      const k = await tip();
      assert.ok(k && k.text === TEXT && k.described, JSON.stringify(k));
      await t.page.keyboard.press('Escape');
      await t.frame();
      assert.equal(await tip(), null, 'Esc hides it');
      await t.page.evaluate(() => document.querySelector('#composer .mc-ctx').blur());
      await t.page.focus('#composer .mc-ctx');
      await t.page.waitForTimeout(350);
      assert.ok(await tip(), 'shown again on focus');
      await t.page.focus('#composer-input');
      await t.frame();
      assert.equal(await tip(), null, 'gone on blur');

      // A click does nothing (no breakdown): the message box keeps the keyboard.
      await t.page.click('#composer .mc-ctx');
      await t.frame();
      assert.equal(await t.page.evaluate(() => document.activeElement.id), 'composer-input', 'the message box keeps the keyboard');

      // A changed reading while it shows: the tooltip follows; an estimated window says so.
      await t.page.hover('#composer .mc-ctx');
      await t.page.waitForTimeout(350);
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {context: {used_tokens: 50000, window_tokens: 200000, window_estimated: true}}}}));
      await t.frame();
      assert.equal((await tip()).text, 'Context 50k / ~200k · ~25% · window estimated');
      // No context any more: the ring and its tooltip go.
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {}}}));
      await t.frame();
      assert.equal(await tip(), null);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
