// node --test apple/Packages/YahuiApp/Tests/chat/listbottom.test.mjs
// The message list ends at the composer's top edge (text showed behind and below the
// composer when scrolled up). Scrolled up: no part of the list is under the composer or below it.
// At the bottom, with a strip floating above the composer (the work strip): the last message is fully
// above the strip. The composer growing keeps the view at the bottom when it was following.
// Mac and phone layouts, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
const live = {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [],
  tasks: [{id: 's1', kind: 'subagent', state: 'running', title: 'helper', launched_by: 't:x'}]};

for (const engine of ['chromium', 'webkit']) {
  for (const phone of [false, true]) {
    test(`${engine}${phone ? ' phone' : ''}: the list ends at the composer; at the bottom the last message clears the strips`,
      {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
        const t = await openPage(phone ? {engine, width: 390, height: 800, touch: engine === 'chromium'} : {engine, width: 900, height: 700});
        try {
          if (phone) {
            await t.page.evaluate(() => new Promise(r => {
              document.getElementById('pane').classList.add('v-body', 'phone');
              document.documentElement.dataset.platform = 'phone';
              const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
            }));
          }
          await load(t.page, Object.assign(longConversation(20), {live}));
          await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
          for (let i = 0; i < 4; i++) await t.frame();
          // Scrolled up into the history.
          await t.page.evaluate(() => yahuiChat.reveal('p10'));
          for (let i = 0; i < 3; i++) await t.frame();
          const under = await t.page.evaluate(() => {
            const c = document.getElementById('composer').getBoundingClientRect(), sc = document.getElementById('scroller').getBoundingClientRect();
            // Whatever is drawn at points behind and below the composer: none of it is the list.
            const hits = [];
            for (const y of [c.top + 2, (c.top + c.bottom) / 2, c.bottom - 2, c.bottom + 4]) {
              for (const x of [c.left + 20, (c.left + c.right) / 2, c.right - 20]) {
                for (const e of document.elementsFromPoint(x, y)) if (e.closest('#rows')) hits.push(e.className || e.tagName);
              }
            }
            return {hits, scBottom: sc.bottom, cTop: c.top};
          });
          assert.ok(under.scBottom <= under.cTop + 0.5, `the list ends at the composer's top (${under.scBottom} vs ${under.cTop})`);
          assert.deepEqual(under.hits, [], 'nothing of the list behind or below the composer');
          // At the bottom: the last message above the strip that floats above the composer.
          await t.page.evaluate(() => yahuiChat.jumpToLatest());
          for (let i = 0; i < 4; i++) await t.frame();
          const end = await t.page.evaluate(() => {
            const rows = [...document.querySelectorAll('#rows > .row')];
            const last = rows[rows.length - 1].getBoundingClientRect();
            const strip = document.getElementById('dock-activity').getBoundingClientRect();
            return {last: last.bottom - 8, strip: strip.height ? strip.top : document.getElementById('composer').getBoundingClientRect().top};
          });
          assert.ok(end.last <= end.strip + 0.5, `last message clears the strip (${end.last} vs ${end.strip})`);
          // The list fades out above the strip (never a line cut by its edge), and the fade ends above
          // the last message's text: at the bottom nothing of it is faded.
          const fade = await t.page.evaluate(() => {
            const sc = document.getElementById('scroller'), cs = getComputedStyle(sc);
            const mask = cs.maskImage || cs.webkitMaskImage, m = /calc\(100% - ([\d.]+)px\)/.exec(mask);
            const rows = [...document.querySelectorAll('#rows > .row')];
            return {mask, fadeTop: sc.getBoundingClientRect().bottom - (m ? parseFloat(m[1]) : 0),
              strip: document.getElementById('dock-activity').getBoundingClientRect().top, last: rows[rows.length - 1].getBoundingClientRect().bottom - 8};
          });
          if (phone) {
            // iOS WebKit keeps a scrolling element's mask at the content's top: scrolled to the end the
            // whole list was transparent (seen on the iPhone). No mask on the phone (or the iPad).
            assert.ok(!fade.mask || fade.mask === 'none', `no mask on the phone's list ${JSON.stringify(fade)}`);
          } else {
            assert.match(fade.mask, /linear-gradient/, JSON.stringify(fade));
            assert.ok(fade.last <= fade.fadeTop + 2.5, `the last message is above the fade ${JSON.stringify(fade)}`);
            assert.ok(fade.fadeTop <= fade.strip, `the fade is above the strip ${JSON.stringify(fade)}`);
          }
          // The composer grows (three lines): still at the bottom, still clear.
          await t.page.fill('#composer-input', 'one\ntwo\nthree');
          for (let i = 0; i < 5; i++) await t.frame();
          const d = await t.dbg();
          assert.ok(d.following && d.scrollHeight - d.scrollTop - d.clientHeight < 2, 'still at the bottom');
          assert.deepEqual(t.errors, []);
        } finally { await t.browser.close(); }
      });
  }
}

// The phone layout under the page's CSS zoom (Dynamic Type: 0.85 at the smallest text sizes, up to
// 1.5): the list has its height, ends at the composer, carries no mask, and the last message is drawn
// inside it, on screen (on the iPhone only the composer showed).
for (const engine of ['chromium', 'webkit']) {
  for (const zoom of [0.85, 1, 1.3]) {
    test(`${engine} phone, zoom ${zoom}: the messages are in the list, on screen`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
      const t = await openPage({engine, width: 390, height: 800, touch: engine === 'chromium'});
      try {
        await t.page.evaluate(z => new Promise(r => {
          document.getElementById('pane').classList.add('v-body', 'phone');
          document.documentElement.dataset.platform = 'phone';
          document.documentElement.style.zoom = String(z);
          const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
        }), zoom);
        await load(t.page, longConversation(20));
        await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
        for (let i = 0; i < 5; i++) await t.frame();
        const g = await t.page.evaluate(() => {
          const sc = document.getElementById('scroller'), cs = getComputedStyle(sc), c = document.getElementById('composer').getBoundingClientRect();
          const rows = [...document.querySelectorAll('#rows > .row')], last = rows[rows.length - 1].getBoundingClientRect(), s = sc.getBoundingClientRect();
          return {mask: cs.maskImage || cs.webkitMaskImage, opacity: cs.opacity, sc: [s.top, s.bottom], cTop: c.top, last: [last.top, last.bottom],
            vh: innerHeight, listBottom: document.documentElement.style.getPropertyValue('--list-bottom')};
        });
        const d = JSON.stringify(g);
        assert.ok(g.sc[1] - g.sc[0] > 200, `the list has its height ${d}`);
        assert.ok(!g.mask || g.mask === 'none', `no mask ${d}`);
        assert.equal(g.opacity, '1', d);
        assert.ok(g.last[1] > g.sc[0] && g.last[0] < g.sc[1], `the last message is inside the list ${d}`);
        assert.ok(g.cTop > g.sc[0] + 200, `the composer is below the list ${d}`);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}

// The phone under zoom: the work strip's own button (44 pt to hit) opens and closes its list at
// once (the state toggled but nothing changed on screen until the keyboard resized the page).
for (const zoom of [0.85, 1.2]) {
  test(`chromium phone, zoom ${zoom}: the strip's button opens and closes the work at once`, {skip}, async () => {
    const t = await openPage({engine: 'chromium', width: 390, height: 800, touch: true});
    try {
      await t.page.evaluate(z => new Promise(r => {
        document.getElementById('pane').classList.add('v-body', 'phone');
        document.documentElement.dataset.platform = 'phone';
        document.documentElement.style.zoom = String(z);
        const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
      }), zoom);
      await load(t.page, Object.assign(longConversation(20), {live}));
      await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
      for (let i = 0; i < 4; i++) await t.frame();
      const geo = () => t.page.evaluate(() => {
        const b = document.querySelector('#dock-activity .strip-x');
        return {dock: document.getElementById('dock-activity').getBoundingClientRect().height, rows: document.querySelectorAll('#dock-activity .sarow').length,
          label: b && b.getAttribute('aria-label')};
      });
      const closed = await geo();
      assert.equal(closed.label, 'Show work', JSON.stringify(closed));
      await t.page.tap('#dock-activity .strip-x');
      for (let i = 0; i < 2; i++) await t.frame();
      const open = await geo();
      assert.equal(open.rows, 1, `the sub-agent's row shows at once ${JSON.stringify(open)}`);
      assert.ok(open.dock > closed.dock + 10, `the strip grew ${JSON.stringify({closed, open})}`);
      assert.equal(open.label, 'Hide work');
      await t.page.tap('#dock-activity .strip-x');
      for (let i = 0; i < 2; i++) await t.frame();
      const again = await geo();
      assert.equal(again.rows, 0);
      assert.ok(Math.abs(again.dock - closed.dock) < 1, JSON.stringify({closed, again}));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// The user's bubble on the iPhone (it was invisible in dark mode on an OLED black ground):
// at least 1.25:1 against the ground in both themes, its text at least 7:1 against the bubble.
for (const dark of [false, true]) {
  test(`chromium phone ${dark ? 'dark' : 'light'}: the user's bubble stands out from the ground`, {skip}, async () => {
    const t = await openPage({engine: 'chromium', width: 390, height: 800, touch: true});
    try {
      await t.page.evaluate(d => new Promise(r => {
        document.getElementById('pane').classList.add('v-body', 'phone');
        document.documentElement.dataset.platform = 'phone';
        document.documentElement.dataset.theme = d ? 'dark' : 'light';
        const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
      }), dark);
      await load(t.page, longConversation(4));
      for (let i = 0; i < 3; i++) await t.frame();
      const c = await t.page.evaluate(d => {
        const parse = s => { const m = s.match(/[\d.]+/g).map(Number); return {r: m[0], g: m[1], b: m[2], a: m.length > 3 ? m[3] : 1}; };
        const ground = d ? {r: 0, g: 0, b: 0, a: 1} : {r: 255, g: 255, b: 255, a: 1};
        const over = (f, g) => ({r: f.r * f.a + g.r * (1 - f.a), g: f.g * f.a + g.g * (1 - f.a), b: f.b * f.a + g.b * (1 - f.a), a: 1});
        const lum = x => { const ch = v => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }; return 0.2126 * ch(x.r) + 0.7152 * ch(x.g) + 0.0722 * ch(x.b); };
        const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
        const el = document.querySelector('.node-user'), cs = getComputedStyle(el);
        const bubble = over(parse(cs.backgroundColor), ground);
        const text = parse(getComputedStyle(el).color);
        return {bg: cs.backgroundColor, color: getComputedStyle(el).color, ground: ratio(bubble, ground), text: ratio(over(text, bubble), bubble)};
      }, dark);
      assert.ok(c.ground >= 1.25, `bubble vs ground ${JSON.stringify(c)}`);
      assert.ok(c.text >= 7, `text vs bubble ${JSON.stringify(c)}`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
