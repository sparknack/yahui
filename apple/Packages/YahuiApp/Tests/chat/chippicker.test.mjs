// node --test apple/Packages/YahuiApp/Tests/chat/chippicker.test.mjs
// A chip's menu (the composer's model and effort pickers) is a popup over the
// list: opening it, filtering it, switching to the other chip's menu and closing
// it move neither the list, its reading position nor the composer, at the bottom
// and in the middle of the history; it hangs from its chip above the composer.
// A long list (ten options or more) takes a filter: the keyboard goes into it
// when the menu opens, typing narrows the rows (the draft is untouched), the
// arrows and Enter work on what it keeps, Esc closes, and the keyboard goes back
// to the composer. A short list has none: the keys work from the composer as
// before. `scope: default` is said in a line of its own, in the attention colour,
// by the filter and the footer. Built from constructed protocol data only.
// Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

// Forty models: four names, five routes, ten numbers; `luna` keeps ten, `luna 3` keeps one.
const NAMES = ['luna', 'terra', 'sol', 'nova'];
const MODELS = Array.from({length: 40}, (_, i) => ({value: `gateway/route-${'abcde'[i % 5]}/${NAMES[i % 4]}-${Math.floor(i / 4)}`}));
const CURRENT = MODELS[21].value;
const LUNA = MODELS.filter(o => o.value.includes('/luna-')).map(o => o.value);
const commands = (scope = 'default', models = MODELS) => ({
  agent: 'x', table_version: '1', commands: [],
  settings: [
    {category: 'model', options: models, switch: 'command', scope, source: 'its model listing'},
    {category: 'effort', options: [{value: 'low'}, {value: 'medium'}, {value: 'high'}], switch: 'command'},
  ],
});

async function setUp(engine, {scope, width = 800, models = MODELS, current = CURRENT} = {}) {
  const t = await openPage({engine, width, height: 700});
  const c = longConversation(12);
  c.info = {settings: [{category: 'model', value: current}, {category: 'effort', value: 'low'}]};
  c.capabilities = {available: ['prompt.submit', 'setting.set'], unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(cmds => { yahuiChat.setComposer({mode: 'send', canSend: true}); yahuiChat.commands(cmds); }, commands(scope, models));
  await t.frame();
  const settle = async () => { await t.frame(); await t.page.waitForTimeout(120); await t.frame(); };
  const menu = async () => (await t.dbg()).menu;
  const focus = async () => (await t.dbg()).focus;
  const draft = () => t.page.inputValue('#composer-input');
  const openChip = async cat => { await t.page.click(`#composer [data-chip="${cat}"]`); await settle(); assert.equal((await menu()).chipMenu, cat, `the ${cat} chip opens its menu`); };
  const sets = () => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'setSetting').map(m => [m.category, m.value]);
  const confirm = async (category, value) => { await t.page.evaluate(([category, value]) => yahuiChat.settingResult({category, value, receipt: 'delivered', result: {confirmed: true, observed: value}}), [category, value]); await settle(); };
  /** What must not move while a chip's menu opens, changes and closes: the list's box and scroll, the composer, the dock. */
  const layout = () => t.page.evaluate(() => {
    const r = s => { const b = document.querySelector(s).getBoundingClientRect(); return [b.left, b.top, b.width, b.height].map(v => Math.round(v * 10) / 10); };
    const sc = document.querySelector('#scroller'), st = document.documentElement.style;
    return {scroller: r('#scroller'), scrollTop: Math.round(sc.scrollTop), composer: r('#composer'), dock: r('#dock'),
      dockH: st.getPropertyValue('--dock-h'), listBottom: st.getPropertyValue('--list-bottom')};
  });
  /** Where the open menu is: against its chip, the composer, the list and the pane. */
  const geo = cat => t.page.evaluate(cat => {
    const m = document.querySelector('#chipmenu .chipm');
    if (!m) return null;
    const b = m.getBoundingClientRect(), chip = document.querySelector(`#composer [data-chip="${cat}"]`).getBoundingClientRect();
    const comp = document.querySelector('#composer').getBoundingClientRect(), sc = document.querySelector('#scroller').getBoundingClientRect();
    const f = m.querySelector('.chipf'), fb = f && f.getBoundingClientRect();
    return {top: b.top, bottom: b.bottom, left: b.left, right: b.right, chipRight: chip.right, composerTop: comp.top, listTop: sc.top, listBottom: sc.bottom,
      filter: fb ? [fb.left, fb.top, fb.width, fb.height].map(v => Math.round(v * 10) / 10) : null, vh: innerHeight, vw: innerWidth};
  }, cat);
  return Object.assign(t, {settle, menu, focus, draft, openChip, sets, confirm, layout, geo});
}

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  for (const where of ['at the bottom', 'in the middle of the history']) {
    test(`${engine}: ${where}: a chip's menu floats over the list; opening, filtering, switching and closing it move neither the list, its reading position nor the composer`, {skip: sk}, async () => {
      const t = await setUp(engine);
      try {
        if (where !== 'at the bottom') {
          await t.page.evaluate(() => { const sc = document.querySelector('#scroller'); yahuiChat.scrollBy(-Math.round((sc.scrollHeight - sc.clientHeight) / 2)); });
          await t.settle();
          assert.equal((await t.dbg()).following, false, 'reading earlier messages');
        } else assert.equal((await t.dbg()).following, true);
        const before = await t.layout();
        const say = x => `${JSON.stringify(before)} → ${JSON.stringify(x)}`;
        await t.openChip('model');
        let now = await t.layout();
        assert.deepEqual(now, before, `opened: ${say(now)}`);
        const g = await t.geo('model');
        assert.ok(g.bottom <= g.composerTop + 0.5 && g.bottom >= g.composerTop - 10, `above the composer: ${JSON.stringify(g)}`);
        assert.ok(Math.abs(g.right - g.chipRight) <= 1, `its right edge at its chip's: ${JSON.stringify(g)}`);
        assert.ok(g.top >= 0 && g.left >= 0 && g.right <= g.vw, `inside the pane: ${JSON.stringify(g)}`);
        assert.ok(g.top < g.listBottom - 40, `over the list: ${JSON.stringify(g)}`);
        // The filter narrows the rows: the menu shrinks from its top, the filter stays where it is.
        await t.page.keyboard.type('terra-1');
        await t.settle();
        assert.deepEqual((await t.menu()).chipRows, ['gateway/route-a/terra-1']);
        now = await t.layout();
        assert.deepEqual(now, before, `filtered: ${say(now)}`);
        const g2 = await t.geo('model');
        assert.deepEqual(g2.filter, g.filter, 'the filter stays put');
        assert.ok(Math.abs(g2.bottom - g.bottom) <= 0.5 && g2.top > g.top, `shorter from the top: ${JSON.stringify([g, g2])}`);
        // The other chip's menu, then Esc.
        await t.openChip('effort');
        now = await t.layout();
        assert.deepEqual(now, before, `switched: ${say(now)}`);
        await t.page.keyboard.press('Escape');
        await t.settle();
        assert.equal((await t.menu()).chipMenu, null);
        now = await t.layout();
        assert.deepEqual(now, before, `closed: ${say(now)}`);
        assert.equal((await t.dbg()).following, where === 'at the bottom');
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  test(`${engine}: in a narrow pane the menu stays over the composer's width; a model's name gives way at its start, the rows never scroll sideways, the footer keeps one line`, {skip: sk}, async () => {
    // Values longer than the narrow column: they differ only at their ends.
    const long = MODELS.map(o => ({value: o.value.replace('gateway/', 'gateway/a-long-provider-prefix-for-every-model/')}));
    const t = await setUp(engine, {width: 340, models: long, current: long[21].value});
    try {
      await t.openChip('model');
      const f = await t.page.evaluate(() => {
        const m = document.querySelector('#chipmenu .chipm'), b = m.getBoundingClientRect(), comp = document.querySelector('#composer').getBoundingClientRect();
        const l = m.querySelector('.chipm-l'), on = m.querySelector('.r.on b'), box = on.getBoundingClientRect();
        const els = [on, ...on.querySelectorAll('*')];
        for (const el of els) el.style.textOverflow = 'clip';
        const w = document.createTreeWalker(on, NodeFilter.SHOW_TEXT), tn = w.nextNode(), r = document.createRange();
        const at = i => { r.setStart(tn, i); r.setEnd(tn, i + 1); const c = r.getBoundingClientRect(); return c.left >= box.left - 0.5 && c.right <= box.right + 0.5; };
        const ends = {first: at(0), last: at(tn.length - 1)};
        for (const el of els) el.style.textOverflow = '';
        return {inside: b.left >= comp.left - 0.5 && b.right <= comp.right + 0.5, sideways: l.scrollWidth > l.clientWidth + 1, text: tn.data, ends,
          footer: [...m.querySelectorAll('.ft > span')].map(x => Math.round(x.getBoundingClientRect().height)), filter: m.querySelector('.chipf').getBoundingClientRect().height};
      });
      const say = JSON.stringify(f);
      assert.ok(f.inside, `over the composer's width: ${say}`);
      assert.equal(f.sideways, false, `no sideways scroll: ${say}`);
      assert.equal(f.text, long[21].value);
      assert.deepEqual(f.ends, {first: false, last: true}, `its start cut, its end shown: ${say}`);
      assert.ok(f.footer.every(h => h <= 18), `the footer on one line: ${say}`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a long list takes a filter: the keyboard goes into it, typing narrows the rows, the keys and Enter work on what it keeps, Esc closes; the keyboard goes back to the composer, the draft untouched`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await t.page.fill('#composer-input', 'hello');
      await t.page.focus('#composer-input');
      await t.openChip('model');
      let m = await t.menu();
      assert.equal(await t.focus(), 'chipmenu-filter', 'the keyboard in the filter');
      assert.equal(m.chipRows.length, 40);
      assert.equal(m.chipSel, 21, 'the current value highlighted');
      const inView = () => t.page.evaluate(() => {
        const l = document.querySelector('#chipmenu .chipm-l').getBoundingClientRect(), r = document.querySelector('#chipmenu .r.on').getBoundingClientRect();
        return r.top >= l.top - 0.5 && r.bottom <= l.bottom + 0.5;
      });
      assert.equal(await inView(), true, 'the current value scrolled into view');
      // Typing narrows the rows; the draft is untouched; the first row kept is highlighted.
      await t.page.keyboard.type('luna');
      m = await t.menu();
      assert.equal(m.chipMenu, 'model', 'typing keeps the menu open');
      assert.equal(m.chipFilter, 'luna');
      assert.deepEqual(m.chipRows, LUNA);
      assert.equal(m.chipSel, 0);
      assert.equal(await t.draft(), 'hello', 'nothing typed into the draft');
      // The arrows move within the rows kept, wrapping.
      await t.page.keyboard.press('ArrowDown');
      await t.page.keyboard.press('ArrowDown');
      assert.equal((await t.menu()).chipSel, 2);
      for (let i = 0; i < 3; i++) await t.page.keyboard.press('ArrowUp');
      assert.equal((await t.menu()).chipSel, 9, 'up from the first wraps to the last');
      assert.equal(await inView(), true, 'the highlighted row kept in view');
      // Every word: one row.
      await t.page.keyboard.type(' 3');
      assert.deepEqual((await t.menu()).chipRows, ['gateway/route-c/luna-3']);
      await t.page.keyboard.press('Backspace');
      await t.page.keyboard.press('Backspace');
      assert.deepEqual((await t.menu()).chipRows, LUNA);
      await t.page.keyboard.press('ArrowDown');
      // Enter chooses the highlighted row of those kept; the keyboard back in the composer.
      await t.page.keyboard.press('Enter');
      await t.settle();
      assert.deepEqual(t.sets(), [['model', LUNA[1]]]);
      assert.equal((await t.menu()).chipMenu, null);
      assert.equal(await t.focus(), 'composer-input', 'the keyboard back in the composer');
      assert.equal(await t.draft(), 'hello');
      await t.confirm('model', LUNA[1]);
      // Opened again: an empty filter. Nothing kept: the rows say so and Enter chooses nothing.
      await t.openChip('model');
      m = await t.menu();
      assert.deepEqual([m.chipFilter, m.chipRows.length], ['', 40]);
      await t.page.keyboard.type('zzz');
      assert.deepEqual((await t.menu()).chipRows, []);
      assert.equal((await t.page.textContent('#chipmenu .chipm-l')).trim(), 'No model matches "zzz"');
      await t.page.keyboard.press('Enter');
      await t.settle();
      assert.equal(t.sets().length, 1, 'nothing chosen');
      assert.equal((await t.menu()).chipMenu, 'model');
      // Esc: closed, the keyboard back in the composer, where typing goes on.
      await t.page.keyboard.press('Escape');
      await t.settle();
      assert.equal((await t.menu()).chipMenu, null);
      assert.equal(await t.focus(), 'composer-input');
      await t.page.keyboard.type('!');
      assert.equal(await t.draft(), 'hello!');
      // The pointer: a row of those kept chooses that row.
      await t.openChip('model');
      await t.page.keyboard.type('terra');
      const second = (await t.menu()).chipRows[1];
      await t.page.click('#chipmenu [data-setting]:nth-of-type(2)');
      await t.settle();
      assert.deepEqual(t.sets()[1], ['model', second]);
      assert.equal(await t.focus(), 'composer-input');
      assert.equal(await t.draft(), 'hello!');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a short list has no filter: the keys work from the composer as before, the keyboard never leaves it`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await t.page.fill('#composer-input', 'hi');
      await t.page.focus('#composer-input');
      await t.openChip('effort');
      assert.equal(await t.page.locator('#chipmenu-filter').count(), 0, 'no filter');
      assert.equal(await t.focus(), 'composer-input');
      assert.equal((await t.menu()).chipSel, 0);
      await t.page.keyboard.press('ArrowDown');
      assert.equal((await t.menu()).chipSel, 1);
      await t.page.keyboard.press('Enter');
      await t.settle();
      assert.deepEqual(t.sets(), [['effort', 'medium']]);
      assert.equal((await t.menu()).chipMenu, null);
      assert.equal(await t.focus(), 'composer-input');
      assert.equal(await t.draft(), 'hi');
      await t.confirm('effort', 'medium');
      await t.openChip('effort');
      await t.page.keyboard.press('Escape');
      await t.settle();
      assert.equal((await t.menu()).chipMenu, null);
      assert.equal(await t.focus(), 'composer-input');
      // Typing goes into the draft (and closes the menu): a short list is not filtered.
      await t.openChip('effort');
      await t.page.keyboard.type('x');
      await t.settle();
      assert.equal((await t.menu()).chipMenu, null);
      assert.equal(await t.draft(), 'hix');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: scope default: a line of its own, in the attention colour, by the filter and the footer, says the choice also becomes the default`, {skip: sk}, async () => {
    for (const scope of ['default', 'session']) {
      const t = await setUp(engine, {scope});
      try {
        await t.openChip('model');
        const d = await t.page.evaluate(() => {
          const m = document.querySelector('#chipmenu .chipm'), d = m.querySelector('.dflt');
          const probe = document.createElement('span');
          probe.style.color = 'var(--attention)';
          document.body.appendChild(probe);
          const want = getComputedStyle(probe).color;
          probe.remove();
          if (!d || d.hidden) return {head: m.querySelector('h6').textContent, text: null};
          const cs = getComputedStyle(d), b = d.getBoundingClientRect(), mb = m.getBoundingClientRect();
          const l = m.querySelector('.chipm-l').getBoundingClientRect(), f = m.querySelector('.chipf').getBoundingClientRect(), ft = m.querySelector('.ft').getBoundingClientRect();
          return {head: m.querySelector('h6').textContent, text: d.textContent, attention: cs.color === want, transform: cs.textTransform, size: parseFloat(cs.fontSize),
            order: l.bottom <= f.top + 0.5 && f.bottom <= b.top + 0.5 && b.bottom <= ft.top + 0.5, inside: b.top >= mb.top && b.bottom <= mb.bottom && b.height > 0};
        });
        if (scope === 'default') {
          assert.deepEqual(d, {head: 'Model', text: 'Also becomes the default for new sessions', attention: true, transform: 'none', size: d.size, order: true, inside: true});
          assert.ok(d.size >= 12, `readable: ${d.size}`);
        } else assert.deepEqual(d, {head: 'Model for this session', text: null});
        await t.openChip('effort');
        assert.equal(await t.page.locator('#chipmenu .dflt:not([hidden])').count(), 0, 'the effort choices have no scope');
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    }
  });
}

test('chromium: on touch the filter takes the keyboard only when it is tapped', {skip}, async () => {
  const t = await setUp('chromium');
  try {
    await t.page.evaluate(() => { document.documentElement.dataset.input = 'touch'; });
    await t.page.focus('#composer-input');
    await t.openChip('model');
    assert.notEqual(await t.focus(), 'chipmenu-filter', 'no keyboard brought up by opening it');
    await t.page.click('#chipmenu-filter');
    assert.equal(await t.focus(), 'chipmenu-filter');
    await t.page.keyboard.type('luna');
    assert.deepEqual((await t.menu()).chipRows, LUNA);
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});
