// node --test apple/Packages/YahuiApp/Tests/chat/position.test.mjs
// Every chat pane keeps its reading position when it is hidden and shown
// again (another pane, tab or workspace in front) or its page is made
// again for the same conversation (the host gives back the position the
// page reported): it opens where the user was, never at the bottom unless
// the user was following the bottom, in which case it still follows it.
// Chromium and WebKit, with a mouse and with touch.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

/** The row at the top of the view and how far down it is drawn. */
const reading = page => page.evaluate(() => {
  const sc = document.getElementById('scroller'), top = sc.getBoundingClientRect().top;
  const row = [...document.querySelectorAll('#rows > .row')].find(r => r.getBoundingClientRect().bottom > top + 1);
  return {key: row.dataset.key, y: Math.round(row.getBoundingClientRect().top - top)};
});
const hide = page => page.evaluate(() => { document.getElementById('pane').style.display = 'none'; });
const show = page => page.evaluate(() => { document.getElementById('pane').style.display = ''; });
const atBottom = d => d.scrollHeight - d.scrollTop - d.clientHeight < 2;
const posted = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'position').map(m => m.position);

for (const engine of ['chromium', 'webkit']) {
  for (const touch of [false, true]) {
    const name = `${engine}${touch ? ' touch' : ''}`;
    test(`${name}: hidden and shown again, the view stays where the user was reading; at the bottom it keeps following`,
      {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
        const t = await openPage({engine, touch});
        try {
          await load(t.page, longConversation(30));
          await t.frame(); await t.frame();
          // Read in the middle: moved there by the user (a touch drag, else the wheel).
          if (touch && engine === 'chromium') {
            const cdp = await t.page.context().newCDPSession(t.page);
            for (let k = 0; k < 6; k++) {
              let y = 120;
              await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x: 400, y}]});
              for (let i = 0; i < 20; i++) { y += 20; await cdp.send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: [{x: 400, y}]}); }
              await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
              await t.frame();
            }
          } else {
            await t.page.mouse.move(400, 300);
            for (let i = 0; i < 12; i++) { await t.page.mouse.wheel(0, -200); await t.frame(); }
          }
          await t.page.waitForTimeout(300);
          let d = await t.dbg();
          assert.equal(d.following, false);
          assert.ok(!atBottom(d), 'moved up');
          const before = await reading(t.page);
          await hide(t.page);
          for (let i = 0; i < 4; i++) await t.frame();
          // Rows arrive while hidden (the conversation goes on).
          await t.page.evaluate(() => yahuiChat.apply({upserts: [JSON.stringify({id: 'n1', kind: 'notice', text: 'later', position: '9999999', revision: '1'})]}));
          for (let i = 0; i < 4; i++) await t.frame();
          await show(t.page);
          for (let i = 0; i < 4; i++) await t.frame();
          const after = await reading(t.page);
          assert.equal(after.key, before.key, 'the same row at the top');
          assert.ok(Math.abs(after.y - before.y) <= 2, `moved ${after.y - before.y}px`);
          d = await t.dbg();
          assert.equal(d.following, false);
          // At the bottom: hidden, grown, shown: still following, at the new bottom.
          await t.page.evaluate(() => yahuiChat.jumpToLatest());
          for (let i = 0; i < 3; i++) await t.frame();
          await hide(t.page);
          await t.frame();
          await t.page.evaluate(() => yahuiChat.apply({upserts: [JSON.stringify({id: 'n2', kind: 'notice', text: 'later still', position: '99999999', revision: '1'})]}));
          await t.frame();
          await show(t.page);
          for (let i = 0; i < 4; i++) await t.frame();
          d = await t.dbg();
          assert.equal(d.following, true);
          assert.ok(atBottom(d), 'at the bottom');
          assert.deepEqual(t.errors, []);
        } finally { await t.browser.close(); }
      });
  }

  test(`${engine}: a page made again for the same conversation opens at the position the host gives back`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      const c = longConversation(30);
      await load(t.page, c);
      await t.frame();
      await t.page.evaluate(() => yahuiChat.reveal('p12'));
      for (let i = 0; i < 3; i++) await t.frame();
      await t.page.waitForTimeout(400);
      const before = await reading(t.page);
      const reported = posted(t).at(-1);
      assert.equal(reported.following, false);
      assert.ok(reported.anchor && reported.anchor.key, JSON.stringify(reported));
      // A new page (the host's reset with the position, then the items again).
      const again = async position => {
        await t.page.evaluate(([c, position]) => {
          yahuiChat.reset({position});
          yahuiChat.apply({header: {turns: c.turns, info: {}, live: null, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
        }, [c, position]);
        for (let i = 0; i < 4; i++) await t.frame();
      };
      await again(reported);
      const after = await reading(t.page);
      assert.equal(after.key, before.key);
      assert.ok(Math.abs(after.y - before.y) <= 2, `moved ${after.y - before.y}px`);
      assert.equal((await t.dbg()).following, false);
      // Following the bottom: at the bottom again.
      await again({following: true});
      let d = await t.dbg();
      assert.ok(d.following && atBottom(d));
      // A row no longer there: the bottom, following.
      await again({following: false, anchor: {key: 'gone', off: 0}});
      d = await t.dbg();
      assert.ok(d.following && atBottom(d));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
