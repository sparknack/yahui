// node --test apple/Packages/YahuiApp/Tests/chat/contextbreakdown.test.mjs
// The context breakdown (`info.context.breakdown`, 03.03 §7.2.1). Without one the
// context ring is not clickable (no pointer, no hover fill, a press opens nothing). With one: the
// pointer and a hover fill; a press (a click, a tap, Enter or Space) opens a popover above the
// composer at the ring and only then reads the content (`readContent`, once per version): "N% used"
// and used / window, one bar, the categories (counted, then free space and the buffer, then the
// deferred ones apart with "—"), the detail lists folded, "As of" at the foot. Stale (the reading
// moved since the report): dimmed, "Run /context to update". Loading and read failures inline.
// Closes on Esc, a press outside, the ring pressed again and a ring without a breakdown. Colours by
// `kind`. The phone: the screen's width, 44 pt targets. CONSTRUCTED data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const turn = {id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed'};
const item = {id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', created_at: '2026-01-01T10:00:00Z', blocks: [{type: 'text', body: {text: 'hi'}}]};
const ago = mins => new Date(Date.now() - mins * 60000).toISOString();
const BD = {used_tokens: 98400, window_tokens: 200000, estimated: true, categories: [
  {kind: 'system_prompt', label: 'System prompt', tokens: 3100, percent: 1.6},
  {kind: 'system_tools', label: 'System tools', tokens: 17200, percent: 8.6},
  {kind: 'system_tools', label: 'System tools (deferred)', tokens: 4400, percent: 2.2, deferred: true},
  {kind: 'agents', label: 'Custom agents', tokens: 600, percent: 0.3},
  {kind: 'memory', label: 'Memory files', tokens: 1200, percent: 0.6},
  {kind: 'skills', label: 'Skills', tokens: 2400},
  {kind: 'messages', label: 'Messages', tokens: 73900, percent: 37},
  {kind: 'free', label: 'Free space', tokens: 69200, percent: 34.6},
  {kind: 'autocompact_buffer', label: 'Autocompact buffer', tokens: 32400, percent: 16.2},
], memory_files: [{name: '/h/.claude/CLAUDE.md', source: 'User', tokens: 476}, {name: '/w/demo/CLAUDE.md', source: 'Project', tokens: 724}],
  skills: [{name: 'release-notes', source: 'User', tokens: 480}, {name: 'changelog', source: 'Built-in', tokens: 390}, {name: 'and 5 more', tokens: 1530}],
  agents: [{name: 'note-checker', source: 'Flag', tokens: 600}],
  mcp_servers: [{name: 'demo-docs', count: 30, tokens: 9600}, {name: 'demo-notes', count: 4, tokens: 900}]};
const TEXT = JSON.stringify(BD);
const ref = (version = '1', size = TEXT.length) => ({id: 'ctx:s1', version, size, mime: 'application/json'});
const breakdown = (over = {}) => ({observed_at: ago(5), at_used_tokens: 98400, content: ref(), ...over});
const context = (over = {}) => ({used_tokens: 98400, window_tokens: 200000, breakdown: breakdown(), ...over});

async function setUp(engine, {ctx = context(), width = 800, height = 700, phone = false, provider} = {}) {
  const t = await openPage({engine, width, height, touch: phone});
  if (phone) await t.page.evaluate(() => new Promise(r => {
    document.getElementById('pane').classList.add('v-body', 'phone');
    document.documentElement.dataset.platform = 'phone';
    const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
  }));
  await load(t.page, {items: [item], turns: [turn], provider, info: {cwd: '/w/demo', settings: [{category: 'model', value: 'opus'}], context: ctx}});
  await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, canStop: false}));
  await t.frame();
  return t;
}
const reads = t => t.posted.filter(m => m.type === 'readContent');
async function answer(t, read, r) {
  await t.page.evaluate(([req, x]) => yahuiChat.content(req, x), [read.req, typeof r === 'string' ? {text: r, nextOffset: r.length, eof: true, size: r.length} : r]);
  await t.frame();
}
const ring = t => t.page.evaluate(() => {
  const r = document.querySelector('#composer .mc-ctx');
  return {haspopup: r.getAttribute('aria-haspopup'), expanded: r.getAttribute('aria-expanded'), cursor: getComputedStyle(r).cursor, shadow: getComputedStyle(r).boxShadow};
});
/** The popover as drawn, or null. */
const pop = t => t.page.evaluate(() => {
  const el = document.querySelector('.cbd');
  if (!el || !el.checkVisibility()) return null;
  const r = el.getBoundingClientRect(), rg = document.querySelector('#composer .mc-ctx').getBoundingClientRect(), box = document.querySelector('#composer').getBoundingClientRect();
  const one = s => { const x = el.querySelector(s); return x ? x.textContent : null; };
  const bar = [...el.querySelectorAll('.cbd-bar i')];
  return {
    role: el.getAttribute('role'), label: el.getAttribute('aria-label'), stale: el.classList.contains('cbd-stale'),
    opacity: +getComputedStyle(el.querySelector('.cbd-body')).opacity, footOpacity: +getComputedStyle(el.querySelector('.cbd-ft')).opacity,
    head: one('.cbd-h b'), total: one('.cbd-h span'),
    bar: bar.map(i => i.dataset.k || 'rest'), barW: Object.fromEntries(bar.map(i => [i.dataset.k || 'rest', i.getBoundingClientRect().width])),
    cats: [...el.querySelectorAll('.cbd-cats')].map(u => [u.className.replace('cbd-cats', '').trim() || 'counted',
      [...u.children].map(li => [li.dataset.k, li.querySelector('.l').textContent, li.querySelector('.n').textContent, li.querySelector('.p').textContent])]),
    groups: [...el.querySelectorAll('.cbd-gh')].map(b => [b.dataset.bdGroup, b.querySelector('.l').textContent, b.querySelector('.c').textContent, b.getAttribute('aria-expanded')]),
    rows: [...el.querySelectorAll('.cbd-gl li')].map(li => [li.querySelector('.nm').textContent, li.querySelector('.src').textContent, li.querySelector('.n').textContent]),
    status: one('.cbd-st'), retry: !!el.querySelector('.cbd-retry'), busy: el.getAttribute('aria-busy'), foot: one('.cbd-ft'),
    box: {left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width}, ring: {left: rg.left, right: rg.right, top: rg.top}, composerTop: box.top,
    inWindow: r.left >= 0 && r.right <= innerWidth + 0.5 && r.top >= 0 && r.bottom <= innerHeight,
  };
});
const active = t => t.page.evaluate(() => { const a = document.activeElement; return a.id || a.className || a.tagName; });

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: without a breakdown the ring is not clickable: no pointer, no hover fill, a press opens nothing`, {skip: sk}, async () => {
    const t = await setUp(engine, {ctx: {used_tokens: 50000, window_tokens: 200000}});
    try {
      assert.deepEqual(await ring(t), {haspopup: null, expanded: null, cursor: 'default', shadow: 'none'});
      await t.page.hover('#composer .mc-ctx');
      await t.page.waitForTimeout(350);
      assert.equal((await ring(t)).shadow, 'none', 'no hover fill');
      await t.page.click('#composer .mc-ctx');
      await t.page.focus('#composer .mc-ctx');
      await t.page.keyboard.press('Enter');
      await t.frame();
      assert.equal(await pop(t), null);
      assert.deepEqual(reads(t), [], 'nothing read');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: with a breakdown: pointer and hover fill; a click opens it above the ring and reads it then; categories, bar, deferred, details, as of`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      const r0 = await ring(t);
      assert.deepEqual([r0.haspopup, r0.expanded, r0.cursor, r0.shadow], ['dialog', 'false', 'pointer', 'none']);
      assert.deepEqual(reads(t), [], 'never read before it is opened');
      await t.page.hover('#composer .mc-ctx');
      await t.page.waitForTimeout(350);
      assert.notEqual((await ring(t)).shadow, 'none', 'a hover fill says it can be clicked');

      // A click: the popover with its loading state, one read of the content as text; the message box keeps the keyboard.
      await t.page.focus('#composer-input');
      await t.page.click('#composer .mc-ctx');
      await t.frame();
      const loading = await pop(t);
      assert.ok(loading, 'open');
      assert.deepEqual([loading.role, loading.label, loading.busy], ['dialog', 'Context', 'true']);
      assert.equal(loading.status, 'Loading…');
      assert.equal((await ring(t)).expanded, 'true');
      assert.equal(await t.page.evaluate(() => !!document.querySelector('[role="tooltip"]')), false, 'no tooltip while it is open');
      assert.equal(await active(t), 'composer-input');
      const rs = reads(t);
      assert.equal(rs.length, 1);
      assert.deepEqual([rs[0].id, rs[0].version, rs[0].offset, rs[0].as], ['ctx:s1', '1', 0, 'text']);

      await answer(t, rs[0], TEXT);
      const p = await pop(t);
      assert.equal(p.busy, 'false');
      assert.deepEqual([p.head, p.total], ['49% used', '98.4k / 200k']);
      // The bar: the counted categories in order, then the room; nothing deferred.
      assert.deepEqual(p.bar, ['system_prompt', 'system_tools', 'agents', 'memory', 'skills', 'messages', 'free', 'autocompact_buffer']);
      assert.ok(p.barW.messages > p.barW.system_tools * 3 && p.barW.system_tools > p.barW.system_prompt * 3, JSON.stringify(p.barW));
      assert.ok(Math.abs(p.barW.free / p.barW.messages - 69200 / 73900) < 0.08, JSON.stringify(p.barW));
      assert.deepEqual(p.cats, [
        ['counted', [['system_prompt', 'System prompt', '3.1k', '1.6%'], ['system_tools', 'System tools', '17.2k', '8.6%'], ['agents', 'Custom agents', '600', '0.3%'],
          ['memory', 'Memory files', '1.2k', '0.6%'], ['skills', 'Skills', '2.4k', '1.2%'], ['messages', 'Messages', '73.9k', '37%']]],
        ['room', [['free', 'Free space', '69.2k', '34.6%'], ['autocompact_buffer', 'Autocompact buffer', '32.4k', '16.2%']]],
        ['def', [['system_tools', 'System tools (deferred)', '4.4k', '—']]],
      ], 'a percent the report leaves out is the share of the window');
      // Details: only the lists there are, folded, with how many things their rows stand for.
      assert.deepEqual(p.groups, [['memory_files', 'Memory files', '2', 'false'], ['skills', 'Skills', '3', 'false'], ['agents', 'Custom agents', '1', 'false'],
        ['mcp_servers', 'Deferred MCP tools', '34', 'false']]);
      assert.deepEqual(p.rows, []);
      assert.equal(p.foot, 'Estimated as of 5 min ago');
      assert.equal(p.stale, false);
      assert.equal(p.opacity, 1);
      // Above the composer, at the ring, in the window.
      assert.ok(p.inWindow && p.box.bottom <= p.composerTop + 0.5 && p.box.right >= p.ring.right && p.box.left <= p.ring.left, JSON.stringify(p));

      // A group opens and closes; memory files read from the session's folder and home.
      await t.page.click('[data-bd-group="memory_files"]');
      await t.page.click('[data-bd-group="mcp_servers"]');
      await t.frame();
      const g = await pop(t);
      assert.deepEqual(g.groups.map(x => x[3]), ['true', 'false', 'false', 'true']);
      assert.deepEqual(g.rows, [['~/.claude/CLAUDE.md', 'User', '476'], ['CLAUDE.md', 'Project', '724'], ['demo-docs', '30 tools', '9.6k'], ['demo-notes', '4 tools', '900']]);
      await t.page.click('[data-bd-group="memory_files"]');
      await t.frame();
      assert.deepEqual((await pop(t)).rows.map(x => x[0]), ['demo-docs', 'demo-notes']);

      // Esc closes it; opened again it is not read again.
      await t.page.keyboard.press('Escape');
      await t.frame();
      assert.equal(await pop(t), null);
      assert.equal((await ring(t)).expanded, 'false');
      await t.page.click('#composer .mc-ctx');
      await t.frame();
      assert.ok((await pop(t)).head, 'drawn at once');
      assert.equal(reads(t).length, 1, 'read once');
      // The ring pressed again closes it; so does a press outside.
      await t.page.click('#composer .mc-ctx');
      await t.frame();
      assert.equal(await pop(t), null);
      await t.page.click('#composer .mc-ctx');
      await t.frame();
      assert.ok(await pop(t));
      await t.page.mouse.click(30, 40);
      await t.frame();
      assert.equal(await pop(t), null);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: stale once the reading moves on: dimmed, "Run /context to update"; current again when it is back`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await t.page.click('#composer .mc-ctx');
      await answer(t, reads(t)[0], TEXT);
      assert.equal((await pop(t)).stale, false);
      const apply = c => t.page.evaluate(c => yahuiChat.apply({header: {info: {cwd: '/w/demo', context: c}}}), c);
      await apply(context({used_tokens: 112300}));
      await t.page.waitForTimeout(300);
      const s = await pop(t);
      assert.equal(s.stale, true);
      assert.ok(s.opacity < 0.7 && s.footOpacity === 1, JSON.stringify([s.opacity, s.footOpacity]));
      assert.equal(s.foot, 'Estimated as of 5 min ago · Run /context to update');
      assert.equal(s.head, '49% used', 'the report\'s own numbers, not the live ones');
      assert.equal(reads(t).length, 1, 'the same report is not read again');
      await apply(context());
      await t.frame();
      assert.equal((await pop(t)).stale, false);
      // A report written before there was any reading: stale once there is one.
      await apply(context({breakdown: breakdown({at_used_tokens: undefined})}));
      await t.frame();
      assert.equal((await pop(t)).stale, true);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a failed read says so inline and Try Again reads again; content that is not a breakdown fails too; gone is said without retry`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await t.page.click('#composer .mc-ctx');
      await answer(t, reads(t)[0], {error: 'connection lost'});
      const f = await pop(t);
      assert.equal(f.status, "Couldn't load itTry Again");
      assert.equal(f.retry, true);
      assert.equal(f.head, null);
      assert.equal(f.foot, 'As of 5 min ago');
      await t.page.click('.cbd-retry');
      await t.frame();
      assert.equal((await pop(t)).status, 'Loading…');
      assert.equal(reads(t).length, 2);
      await answer(t, reads(t)[1], '{"not": "a breakdown"}');
      assert.equal((await pop(t)).retry, true, 'unreadable content is a failure');
      await t.page.click('.cbd-retry');
      await t.frame();
      await answer(t, reads(t)[2], TEXT);
      assert.equal((await pop(t)).head, '49% used');
      // A new report (another version) while open: read and drawn; a version no longer there says so.
      await t.page.evaluate(c => yahuiChat.apply({header: {info: {cwd: '/w/demo', context: c}}}), context({breakdown: breakdown({content: ref('2')})}));
      await t.frame();
      assert.equal(reads(t).length, 4);
      assert.equal(reads(t)[3].version, '2');
      await answer(t, reads(t)[3], {error: 'no longer available', gone: true});
      const gone = await pop(t);
      assert.deepEqual([gone.status, gone.retry], ['No longer available', false]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a long breakdown is read in parts; it closes when the ring is drawn without one`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await t.page.click('#composer .mc-ctx');
      const r0 = reads(t)[0], cut = 100;
      await answer(t, r0, {text: TEXT.slice(0, cut), nextOffset: cut, eof: false, size: TEXT.length});
      const r1 = reads(t)[1];
      assert.ok(r1 && r1.offset === cut, JSON.stringify(r1));
      assert.equal((await pop(t)).status, 'Loading…');
      await answer(t, r1, {text: TEXT.slice(cut), nextOffset: TEXT.length, eof: true, size: TEXT.length});
      assert.equal((await pop(t)).head, '49% used');
      // A compaction removes the breakdown: the popover goes, the ring is not clickable any more.
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {cwd: '/w/demo', context: {used_tokens: 30000, window_tokens: 200000}}}}));
      await t.frame();
      assert.equal(await pop(t), null);
      assert.deepEqual(await ring(t), {haspopup: null, expanded: null, cursor: 'default', shadow: 'none'});
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: keyboard: Enter on the ring moves into it, Tab reaches a list, Space opens it, Esc goes back to the ring`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await t.page.focus('#composer .mc-ctx');
      await t.page.keyboard.press('Enter');
      await t.frame();
      await answer(t, reads(t)[0], TEXT);
      assert.ok(await pop(t));
      assert.equal(await active(t), 'ctx-bd', 'the keyboard is in the popover');
      // (WebKit's Tab skips buttons unless the system says otherwise: focus the first list's header as Tab would.)
      if (engine === 'webkit') await t.page.focus('[data-bd-group="memory_files"]'); else await t.page.keyboard.press('Tab');
      assert.equal(await t.page.evaluate(() => document.activeElement.dataset.bdGroup), 'memory_files');
      await t.page.keyboard.press('Space');
      await t.frame();
      const p = await pop(t);
      assert.equal(p.groups[0][3], 'true');
      assert.equal(await t.page.evaluate(() => document.activeElement.dataset.bdGroup), 'memory_files', 'the keyboard stays on the list it opened');
      await t.page.keyboard.press('Escape');
      await t.frame();
      assert.equal(await pop(t), null);
      assert.equal(await t.page.evaluate(() => document.activeElement.classList.contains('mc-ctx')), true, 'back on the ring');
      // Space on the ring opens it too.
      await t.page.keyboard.press('Space');
      await t.frame();
      assert.ok(await pop(t));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: colours come from the kind: the token palette, light and dark; an unknown kind is "other"; the agent does not matter`, {skip: sk}, async () => {
    const data = JSON.stringify({categories: [{kind: 'messages', label: 'Messages', tokens: 500}, {kind: 'new_kind', label: 'Something new', tokens: 300},
      {kind: 'free', label: 'Free space', tokens: 200}]});
    const colours = async provider => {
      const t = await setUp(engine, {provider, ctx: context({breakdown: breakdown({content: ref('1', data.length)})})});
      try {
        await t.page.click('#composer .mc-ctx');
        await answer(t, reads(t)[0], data);
        const read = () => t.page.evaluate(() => {
          const probe = v => { const d = document.createElement('i'); d.style.color = `var(${v})`; document.body.appendChild(d); const c = getComputedStyle(d).color; d.remove(); return c; };
          const seg = k => getComputedStyle(document.querySelector(`.cbd-bar i[data-k="${k}"]`)).backgroundColor;
          return {messages: seg('messages'), other: seg('other'), free: seg('free'), ansi05: probe('--ansi-05'), muted: probe('--neutral-muted'), hover: probe('--neutral-hover'),
            row: getComputedStyle(document.querySelector('.cbd-cats li[data-k="messages"] .sw')).backgroundColor,
            kinds: [...document.querySelectorAll('.cbd-cats li')].map(li => li.dataset.k)};
        });
        const light = await read();
        await t.page.evaluate(() => yahuiChat.setTheme('dark'));
        await t.frame();
        const dark = await read();
        assert.deepEqual(t.errors, []);
        return {light, dark};
      } finally { await t.browser.close(); }
    };
    const a = await colours('claude'), b = await colours('codex');
    assert.deepEqual(a.light.kinds, ['messages', 'other', 'free']);
    for (const m of [a.light, a.dark]) {
      assert.equal(m.messages, m.ansi05);
      assert.equal(m.row, m.messages, 'the row\'s square is its segment\'s colour');
      assert.equal(m.other, m.muted);
      assert.equal(m.free, m.hover);
    }
    assert.notEqual(a.light.messages, a.dark.messages, 'a dark value in dark mode');
    assert.deepEqual(a, b, 'the same for any agent');
  });

  test(`${engine}: phone: a tap opens it across the screen's width above the composer; the ring and the lists are 44 pt targets`, {skip: sk}, async () => {
    const t = await setUp(engine, {phone: true, width: 390, height: 760});
    try {
      const target = await t.page.evaluate(() => {
        const r = document.querySelector('#composer .mc-ctx'), s = getComputedStyle(r, '::before');
        return {w: parseFloat(s.width), h: parseFloat(s.height)};
      });
      assert.ok(target.w >= 44 && target.h >= 44, JSON.stringify(target));
      // The press area covers no neighbouring control.
      const clear = await t.page.evaluate(() => {
        const r = document.querySelector('#composer .mc-ctx').getBoundingClientRect(), cx = (r.left + r.right) / 2, cy = (r.top + r.bottom) / 2;
        const others = [...document.querySelectorAll('#composer button:not(.mc-ctx), #composer [data-chip]')].filter(b => b.checkVisibility());
        return others.every(o => { const b = o.getBoundingClientRect(); return b.right <= cx - 22 + 0.5 || b.left >= cx + 22 - 0.5 || b.bottom <= cy - 22 + 0.5 || b.top >= cy + 22 - 0.5; });
      });
      assert.ok(clear, 'the 44 pt area covers no other control');
      await t.page.tap('#composer .mc-ctx');
      await t.frame();
      await answer(t, reads(t)[0], TEXT);
      const p = await pop(t);
      assert.ok(p, 'a tap opens it');
      assert.ok(Math.abs(p.box.left - 8) < 1 && Math.abs(p.box.right - 382) < 1, JSON.stringify(p.box));
      assert.ok(p.box.bottom <= p.composerTop + 0.5 && p.inWindow, JSON.stringify(p));
      const heights = await t.page.evaluate(() => [...document.querySelectorAll('.cbd-gh')].map(b => b.getBoundingClientRect().height));
      assert.ok(heights.length && heights.every(h => h >= 44), JSON.stringify(heights));
      await t.page.tap('[data-bd-group="skills"]');
      await t.frame();
      assert.deepEqual((await pop(t)).rows.map(r => r[0]), ['release-notes', 'changelog', 'and 5 more']);
      // A tap outside (the message box) closes it.
      await t.page.tap('#composer-input');
      await t.frame();
      assert.equal(await pop(t), null);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
