// node --test apple/Packages/YahuiApp/Tests/chat/nativecomposer.test.mjs
// The iPhone's native composer (meta.nativeComposer). The page draws no `#composer`;
// it keeps the composer's state and rules and posts them as `composerState` ({json}), and the box
// calls `yahuiChat.composer.*`. Checked: nothing of the web composer is drawn, the tray and the `/`
// menu stay in the page; the send flow (sendflow.test.mjs) as the box sees it (sending, delivered, refused,
// result unknown, couldn't confirm, Stop); a dialog open; read-only; model and effort with their
// options (a description only where the source gives one) and `setting.set`; the `/` menu's row
// putting its command in the box; the context ring's popover (drawn by the box: the reading, and the breakdown read when it opens);
// "+" and a chip's upload; the conversation's tasks (the work strip) as the box's button and sheet, no strip
// drawn, while a Mac pane keeps its strip. Constructed protocol data only. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null};
const TEXT = 'Please also list the largest file.';
const META = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', nativeComposer: true};
const live = (state, extra) => Object.assign({activity: {state}, requests: [], queue: [], schedules: [], settings: [], tasks: []}, extra || {});
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'pending', resolved: false, unseen: false}, x);
const LIST = {commands: [{text: '/model', behavior: 'picker', origin: 'builtin', description: 'Choose the model'}, {text: '/compact', origin: 'builtin', description: 'Compact the context'}],
  settings: [
    {category: 'model', options: [{value: 'big', label: 'Big', description: 'For the hardest work'}, {value: 'small', label: 'Small'}], switch: 'command', terminal_command: '/model'},
    {category: 'effort', options: [{value: 'low', label: 'Low'}, {value: 'medium', label: 'Medium'}, {value: 'high', label: 'High'}], switch: 'command'},
  ], notes: []};
const ref = {id: 'ctx:s1', version: '1', size: 40, mime: 'application/json'};

// Stop is listed only while the agent works (03.03 §7.3), as a source lists it.
async function setUp(engine, {working = false, caps = ['prompt.submit', 'setting.set'].concat(working ? ['agent.interrupt'] : []), info, composer = SEND} = {}) {
  const t = await openPage({engine, width: 390, height: 700, touch: true});
  await t.page.evaluate(() => new Promise(r => {
    document.documentElement.dataset.input = 'touch';
    r();
  }));
  const c = longConversation(2);
  c.live = live(working ? 'working' : 'idle');
  c.capabilities = {available: caps, unavailable: {}};
  c.info = info || {settings: [{category: 'model', value: 'big'}, {category: 'effort', value: 'medium'}]};
  await load(t.page, c);
  await t.page.evaluate(m => yahuiChat.setMeta(m), META);
  await t.page.evaluate(c => yahuiChat.setComposer(c), composer);
  await t.page.evaluate(l => yahuiChat.commands(l), LIST);
  await t.frame();
  await t.page.evaluate(() => {
    window.__tray = [];
    const tray = document.querySelector('#tray');
    new MutationObserver(() => { const s = tray.innerText.replace(/\s+/g, ' ').trim(); if (s) window.__tray.push(s); })
      .observe(tray, {childList: true, subtree: true, characterData: true});
  });
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  /** The last state the page posted (and that it is what the page holds now). */
  const state = async () => {
    await t.frame();
    const all = posts('composerState');
    assert.ok(all.length, 'the page posted its state');
    return JSON.parse(all.at(-1).json);
  };
  const call = async (fn, ...args) => { await t.page.evaluate(([fn, args]) => yahuiChat.composer[fn](...args), [fn, args]); await t.frame(); };
  const set = async o => { await t.page.evaluate(o => yahuiChat.setOutbox(o), o); await t.frame(); };
  const result = async r => { await t.page.evaluate(r => yahuiChat.sendResult(r), r); await t.frame(); };
  const users = () => t.page.evaluate(() => [...document.querySelectorAll('#rows .row')].filter(r => r.querySelector('.node-user'))
    .map(r => [r.dataset.key, r.querySelector('.node-user').innerText.trim(), (r.querySelector('[data-sent]') || {dataset: {}}).dataset.sent || null]));
  const trayLog = () => t.page.evaluate(() => window.__tray);
  return Object.assign(t, {posts, state, call, set, result, users, trayLog});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: no web composer is drawn; the box is told what to draw; the list runs to the page's bottom`, opts, async () => {
    const t = await setUp(engine);
    try {
      const dom = await t.page.evaluate(() => {
        const box = document.querySelector('#composer');
        return {hidden: box.hidden, display: getComputedStyle(box).display, children: box.children.length,
          listBottom: getComputedStyle(document.documentElement).getPropertyValue('--list-bottom').trim()};
      });
      assert.deepEqual(dom, {hidden: true, display: 'none', children: 0, listBottom: '0px'});
      const s = await t.state();
      assert.equal(s.mode, 'send');
      assert.equal(s.placeholder, 'Message Codex');
      assert.equal(s.text, '');
      assert.equal(s.editable, true);
      assert.equal(s.locked, false);
      assert.deepEqual(s.send, {kind: 'send', busy: false, halting: false, uploading: false, progress: 0, enabled: false, label: 'Send', why: null}, 'nothing to send yet');
      assert.equal(s.status, null);
      assert.deepEqual(s.chips.map(c => [c.cat, c.label, c.action, c.current]), [['model', 'Big', 'menu', 'big'], ['effort', 'Medium', 'menu', 'medium']]);
      // The options as the source gives them: a description only where it has one.
      assert.deepEqual(s.chips[0].options, [{value: 'big', label: 'Big', description: 'For the hardest work'}, {value: 'small', label: 'Small', description: null}]);
      assert.deepEqual(t.posts('commands').length, 1, 'the commands are asked for once');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: sending from the box: read-only while on its way, cleared when delivered, the message in the transcript, no tray`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.call('input', TEXT);
      let s = await t.state();
      assert.equal(s.text, TEXT);
      const rev = s.textRev;
      assert.equal(s.send.enabled, true);
      await t.call('send');
      assert.deepEqual(t.posts('send').map(m => m.text), [TEXT]);
      s = await t.state();
      assert.deepEqual([s.locked, s.send.busy, s.send.enabled, s.send.label, s.text], [true, true, false, 'Sending', TEXT]);
      // Typing while it is on its way: the page's text is told again.
      await t.call('input', TEXT + 'x');
      s = await t.state();
      assert.equal(s.text, TEXT);
      assert.ok(s.textRev > rev, 'the box takes the page\'s text again');
      await t.set([entry({})]);
      await t.result({receipt: 'pending', commandId: 'c1'});
      s = await t.state();
      assert.deepEqual([s.locked, s.send.busy], [true, true]);
      assert.equal((await t.users()).filter(x => x[1] === TEXT).length, 0, 'not drawn anywhere else');
      const before = s.textRev;
      await t.set([entry({receipt: 'delivered'})]);
      s = await t.state();
      assert.deepEqual([s.text, s.locked, s.send.busy, s.status], ['', false, false, null]);
      assert.ok(s.textRev > before, 'cleared by the page: a new revision');
      assert.deepEqual((await t.users()).at(-1), ['sent:c1', TEXT, 'delivered']);
      assert.deepEqual(await t.trayLog(), [], 'the tray never showed anything');
      assert.equal(t.posts('draft').at(-1).text, '', 'the saved draft is cleared');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: refused: editable again with "Not sent"; result unknown: Check status and Unblock; couldn't confirm: Retry`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.call('input', TEXT);
      await t.call('send');
      await t.result({receipt: 'refused', reason: 'draft_present'});
      let s = await t.state();
      assert.deepEqual([s.text, s.locked, s.editable], [TEXT, false, true]);
      assert.equal(s.status.bad, true);
      assert.equal(s.status.head, 'Not sent');
      assert.deepEqual(s.status.acts.map(a => a.act), ['open-terminal', 'dismiss-receipt']);
      await t.call('act', 'dismiss-receipt');
      assert.equal((await t.state()).status, null);

      // Result unknown.
      await t.call('send');
      await t.set([entry({commandId: 'c2'})]);
      await t.result({receipt: 'unknown', commandId: 'c2'});
      await t.set([entry({commandId: 'c2', receipt: 'unknown'})]);
      s = await t.state();
      assert.deepEqual([s.locked, s.send.busy, s.send.enabled, s.text], [true, false, false, TEXT]);
      assert.deepEqual([s.status.head, s.status.words, s.status.acts.map(a => a.act)], ['Result unknown', 'may or may not have reached Codex', ['check', 'resolve']]);
      await t.call('act', 'check');
      assert.deepEqual(t.posts('check').map(m => m.commandId), ['c2']);
      await t.call('act', 'resolve');
      assert.deepEqual(t.posts('resolve').map(m => m.commandId), ['c2']);
      await t.set([]);
      s = await t.state();
      assert.deepEqual([s.locked, s.text, s.status], [false, TEXT, null], 'Unblock: the text is the user\'s again, not sent again');
      assert.equal(t.posts('send').length, 2);

      // Couldn't confirm delivery: Retry follows the new command; delivered clears the box.
      await t.call('send');
      await t.set([entry({commandId: 'c3'})]);
      await t.result({receipt: 'pending', commandId: 'c3'});
      await t.set([entry({commandId: 'c3', unconfirmed: 'source_lost'})]);
      s = await t.state();
      assert.deepEqual([s.status.head, s.status.acts.map(a => a.act)], ["Couldn't confirm delivery", ['retry', 'dismiss']]);
      await t.call('act', 'retry');
      assert.deepEqual(t.posts('retry').map(m => m.commandId), ['c3']);
      s = await t.state();
      assert.deepEqual([s.locked, s.send.busy], [true, true]);
      await t.result({receipt: 'delivered', commandId: 'c4', retry: true});
      s = await t.state();
      assert.deepEqual([s.locked, s.text], [false, '']);
      assert.deepEqual(await t.trayLog(), [], 'nothing in the tray');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: Stop while the agent works and the box is empty; a stop on its way dims it`, opts, async () => {
    const t = await setUp(engine, {working: true});
    try {
      let s = await t.state();
      assert.deepEqual([s.send.kind, s.send.enabled, s.send.label], ['stop', true, 'Stop response']);
      await t.call('send');
      assert.equal(t.posts('stop').length, 1);
      await t.set([{commandId: 's1', kind: 'agent.interrupt', receipt: 'pending', resolved: false, unseen: false}]);
      s = await t.state();
      assert.equal(s.send.halting, true);
      await t.call('input', 'more');
      s = await t.state();
      assert.deepEqual([s.send.kind, s.send.enabled], ['send', true], 'text: Send again');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a dialog open: no typing, no ⌥⌘↓ in the placeholder; read-only: the reason and nothing else`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.evaluate(() => yahuiChat.apply({header: {capabilities: {available: [], unavailable: {'prompt.submit': 'request_pending', 'agent.interrupt': 'at_terminal_prompt'}}}}));
      await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: false, sendReason: 'request_pending'}));
      let s = await t.state();
      assert.deepEqual([s.asking, s.editable, s.send.enabled], [true, false, false]);
      assert.equal(s.placeholder, 'Answer the request above first');
      await t.page.evaluate(() => yahuiChat.setComposer({mode: 'readonly', reason: 'View only on this device', canSend: false}));
      s = await t.state();
      assert.deepEqual([s.mode, s.reason, s.editable, s.chips, s.context, s.links, s.status], ['readonly', 'View only on this device', false, [], null, [], null]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: model and effort from the box's sheet go as setting.set; the capsule says it is waiting, then follows the agent`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.call('setting', 'effort', 'nonsense');
      assert.equal(t.posts('setSetting').length, 0, 'only a value the source offers');
      await t.call('setting', 'effort', 'high');
      assert.deepEqual(t.posts('setSetting').map(m => [m.category, m.value]), [['effort', 'high']]);
      let s = await t.state();
      assert.deepEqual(s.chips.map(c => [c.cat, c.label, c.busy]), [['model', 'Big', false], ['effort', 'High', true]]);
      await t.page.evaluate(() => yahuiChat.settingResult({category: 'effort', value: 'high', receipt: 'delivered', result: {confirmed: true}}));
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {settings: [{category: 'model', value: 'big'}, {category: 'effort', value: 'high'}]}}}));
      s = await t.state();
      assert.deepEqual(s.chips.map(c => [c.cat, c.label, c.busy, c.current]), [['model', 'Big', false, 'big'], ['effort', 'High', false, 'high']]);
      // Without setting.set the chips are shown but offer nothing.
      await t.page.evaluate(() => yahuiChat.apply({header: {capabilities: {available: ['prompt.submit'], unavailable: {}}}}));
      s = await t.state();
      assert.deepEqual(s.chips.map(c => [c.cat, c.action]), [['model', 'none'], ['effort', 'none']]);
      await t.call('setting', 'effort', 'low');
      assert.equal(t.posts('setSetting').length, 1, 'nothing sent');
      // An agent whose model is chosen in its own picker: the row types the command in the terminal.
      await t.page.evaluate(l => yahuiChat.commands(l), {...LIST, settings: [{category: 'model', options: [], switch: 'terminal', terminal_command: '/model'}, LIST.settings[1]]});
      s = await t.state();
      assert.deepEqual(s.chips.map(c => [c.cat, c.action, c.command]), [['model', 'terminal', '/model'], ['effort', 'none', null]]);
      await t.call('picker', 'effort');
      assert.equal(t.posts('pickerInTerminal').length, 0, 'only a terminal row');
      await t.call('picker', 'model');
      assert.deepEqual(t.posts('pickerInTerminal').map(m => m.text), ['/model']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the box's sheet gets only the efforts of the model now, and the note when a choice also becomes the default`, opts, async () => {
    const t = await setUp(engine);
    try {
      let s = await t.state();
      assert.deepEqual(s.chips.map(c => [c.cat, c.note]), [['model', null], ['effort', null]], 'no scope: no note');
      const list = {...LIST, settings: [
        {...LIST.settings[0], scope: 'default', options: [{value: 'big', label: 'Big', efforts: ['medium', 'high']}, {value: 'small', label: 'Small', efforts: []}]},
        LIST.settings[1]]};
      await t.page.evaluate(l => yahuiChat.commands(l), list);
      s = await t.state();
      assert.deepEqual(s.chips.map(c => [c.cat, c.note]), [['model', 'Also becomes the default for new sessions'], ['effort', null]]);
      assert.deepEqual(s.chips[1].options.map(o => o.value), ['medium', 'high'], "big's efforts");
      await t.call('setting', 'effort', 'low');
      assert.equal(t.posts('setSetting').length, 0, 'an effort the model does not take is not sent');
      // A model whose effort cannot be changed: the effort offers nothing.
      await t.call('setting', 'model', 'small');
      await t.page.evaluate(() => yahuiChat.settingResult({category: 'model', value: 'small', receipt: 'delivered', result: {confirmed: true, observed: 'small'}}));
      s = await t.state();
      assert.deepEqual(s.chips.map(c => [c.cat, c.label, c.action]), [['model', 'Small', 'menu'], ['effort', 'Medium', 'none']]);
      assert.deepEqual(t.posts('setSetting').map(m => [m.category, m.value]), [['model', 'small']]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the / menu stays in the page over the box; its row puts the command in the box and asks it to keep the keyboard`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.call('input', '/comp');
      const rows = await t.page.$$eval('#cmdmenu [data-cmd]', rs => rs.map(r => r.textContent));
      assert.equal(rows.length, 1, JSON.stringify(rows));
      const before = await t.state();
      const menu = await t.page.locator('#cmdmenu .cmdm').boundingBox();
      assert.ok(menu.y + menu.height <= 700 + 0.5, 'above the page\'s bottom: ' + JSON.stringify(menu));
      await t.page.dispatchEvent('#cmdmenu [data-cmd="0"]', 'mousedown');
      const s = await t.state();
      assert.equal(s.text, '/compact');
      assert.ok(s.textRev > before.textRev && s.focusRev > before.focusRev, 'the box takes the text and the keyboard');
      assert.equal(await t.page.locator('#cmdmenu .cmdm').count(), 0, 'the menu closed for a complete command');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // The box draws the ring's popover itself, anchored at the ring; the page only supplies what it shows.
  test(`${engine}: the ring's popover is the box's: the reading always, the agent's breakdown read when it opens`, opts, async () => {
    const BD = {used_tokens: 50000, window_tokens: 200000, categories: [
      {kind: 'messages', label: 'Messages', tokens: 30000, percent: 15}, {kind: 'free', label: 'Free space', tokens: 150000},
      {kind: 'mcp_tools', label: 'MCP tools (deferred)', tokens: 900, deferred: true}],
      mcp_servers: [{name: 'demo-docs', count: 30, tokens: 9600}]};
    const text = JSON.stringify(BD), bref = {...ref, size: text.length};
    const info = {cwd: '/w', settings: [{category: 'model', value: 'big'}], context: {used_tokens: 50000, window_tokens: 200000, breakdown: {observed_at: new Date().toISOString(), at_used_tokens: 50000, content: bref}}};
    const t = await setUp(engine, {info});
    const answer = async r => { const q = t.posts('readContent').at(-1); await t.page.evaluate(([req, x]) => yahuiChat.content(req, x), [q.req, r]); await t.frame(); };
    try {
      let s = await t.state();
      assert.deepEqual(s.context, {percent: 25, label: 'Context 50k / 200k · 25%', breakdown: true, open: false,
        top: {head: '25% used', amount: '50k / 200k'}, detail: null});
      assert.equal(t.posts('readContent').length, 0, 'not read before it opens');
      await t.call('context', true);
      assert.equal(await t.page.locator('.cbd').count(), 0, 'the page draws no popover of its own');
      assert.equal(t.posts('readContent').length, 1, 'read when it opens');
      s = await t.state();
      assert.equal(s.context.open, true);
      assert.equal(s.context.detail.state, 'loading');
      await answer({text, nextOffset: text.length, eof: true, size: text.length});
      const d = (await t.state()).context.detail;
      assert.equal(d.state, 'ready');
      assert.equal(d.stale, false);
      assert.equal(d.foot, 'As of just now');
      assert.deepEqual(d.rows.map(r => [r.part, r.label, r.tokens, r.percent]),
        [['counted', 'Messages', '30k', '15%'], ['room', 'Free space', '150k', '75%'], ['deferred', 'MCP tools (deferred)', '900', '—']]);
      assert.deepEqual(d.bar, {segs: [{kind: 'messages', tokens: 30000}, {kind: 'free', tokens: 150000}], rest: 20000});
      assert.deepEqual(d.groups, [{key: 'mcp_servers', head: 'Deferred MCP tools', count: 30, rows: [{name: 'demo-docs', source: '30 tools', tokens: '9.6k'}]}]);
      // The reading moves on: stale, and how to update it.
      await t.page.evaluate(b => yahuiChat.apply({header: {info: {cwd: '/w', context: {used_tokens: 60000, window_tokens: 200000, breakdown: b}}}}), info.context.breakdown);
      s = await t.state();
      assert.equal(s.context.detail.stale, true);
      assert.equal(s.context.detail.update, 'Run /context to update');
      await t.call('context', false);
      s = await t.state();
      assert.deepEqual([s.context.open, s.context.detail], [false, null]);
      assert.equal(t.posts('readContent').length, 1, 'read once per version');
      // Without a breakdown the ring still opens: the reading alone.
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {cwd: '/w', context: {used_tokens: 50000, window_tokens: 200000, window_estimated: true}}}}));
      await t.call('context', true);
      s = await t.state();
      assert.deepEqual(s.context, {percent: 25, label: 'Context 50k / ~200k · ~25% · window estimated', breakdown: false, open: true,
        top: {head: '25% used', amount: '50k / ~200k'}, detail: null});
      assert.equal(await t.page.locator('.cbd').count(), 0);
      // No reading any more: closed.
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {cwd: '/w'}}}));
      assert.equal((await t.state()).context, null);
      await t.page.evaluate(i => yahuiChat.apply({header: {info: i}}), info);
      assert.equal((await t.state()).context.open, false, 'a reading again: the popover stays closed');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a failed read of the breakdown says so in the box's popover; opened again, it is read again`, opts, async () => {
    const info = {cwd: '/w', context: {used_tokens: 50000, window_tokens: 200000, breakdown: {observed_at: new Date().toISOString(), at_used_tokens: 50000, content: ref}}};
    const t = await setUp(engine, {info});
    try {
      await t.call('context', true);
      const q = t.posts('readContent').at(-1);
      await t.page.evaluate(req => yahuiChat.content(req, {error: 'unavailable'}), q.req);
      await t.frame();
      const d = (await t.state()).context.detail;
      assert.deepEqual([d.state, d.message], ['failed', 'Couldn\'t load it']);
      await t.call('context', true);
      assert.equal(t.posts('readContent').length, 2, 'Try Again reads it again');
      assert.equal((await t.state()).context.detail.state, 'loading');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // The session's own rate limits (`info.rate_limits`) are account level: the page draws none, and passes them to
  // the box as the protocol has them, quota groups and periods included, whose context popover shows them under
  // Account Usage as this session's, a section per group, the period mark on each bar.
  test(`${engine}: the session's own rate limits go to the box with their groups and periods; none: an empty list; the page draws none`, opts, async () => {
    // Two quota groups, each with its two windows; a window not started yet has no reset time.
    const RL = [
      {window: 'seven_day', group: 'fast', group_name: 'Fast models', period_s: 604800, used_percent: 15, resets_at: '2030-01-03T16:00:00Z', observed_at: '2030-01-01T10:00:00Z'},
      {window: 'five_hour', group: 'fast', group_name: 'Fast models', period_s: 18000, used_percent: 0, observed_at: '2030-01-01T10:00:00Z'},
      {window: 'seven_day', group: 'deep', group_name: 'Deep models', period_s: 604800, used_percent: 41, resets_at: '2030-01-05T16:00:00Z', observed_at: '2030-01-01T10:00:00Z'},
      {window: 'five_hour', group: 'deep', group_name: 'Deep models', period_s: 18000, used_percent: 62, resets_at: '2030-01-01T12:20:00Z', observed_at: '2030-01-01T10:00:00Z'}];
    const ctx = {used_tokens: 50000, window_tokens: 200000};
    const t = await setUp(engine, {info: {cwd: '/w', settings: [{category: 'model', value: 'big'}], context: ctx, rate_limits: RL}});
    try {
      let s = await t.state();
      assert.deepEqual(s.rateLimits, [
        {window: 'seven_day', group: 'fast', group_name: 'Fast models', used_percent: 15, resets_at: '2030-01-03T16:00:00Z', period_s: 604800, observed_at: '2030-01-01T10:00:00Z'},
        {window: 'five_hour', group: 'fast', group_name: 'Fast models', used_percent: 0, resets_at: null, period_s: 18000, observed_at: '2030-01-01T10:00:00Z'},
        {window: 'seven_day', group: 'deep', group_name: 'Deep models', used_percent: 41, resets_at: '2030-01-05T16:00:00Z', period_s: 604800, observed_at: '2030-01-01T10:00:00Z'},
        {window: 'five_hour', group: 'deep', group_name: 'Deep models', used_percent: 62, resets_at: '2030-01-01T12:20:00Z', period_s: 18000, observed_at: '2030-01-01T10:00:00Z'}]);
      const page = () => t.page.evaluate(() => document.body.innerText);
      assert.doesNotMatch(await page(), /15%|41%|62%|5-hour|Weekly|Fast models|Deep models/, 'no meter in the page');
      // A new reading follows; a window without a group or a period: nulls.
      await t.page.evaluate(i => yahuiChat.apply({header: {info: i}}),
        {cwd: '/w', context: ctx, rate_limits: [{window: 'five_hour', used_percent: 100, resets_at: '2030-01-01T16:00:00Z'}]});
      s = await t.state();
      assert.deepEqual(s.rateLimits, [{window: 'five_hour', group: null, group_name: null, used_percent: 100, resets_at: '2030-01-01T16:00:00Z', period_s: null, observed_at: null}]);
      // None: an empty list (the box shows no This Session).
      await t.page.evaluate(i => yahuiChat.apply({header: {info: i}}), {cwd: '/w', context: ctx});
      s = await t.state();
      assert.deepEqual(s.rateLimits, []);
      assert.doesNotMatch(await page(), /100%/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: "+" asks the host's pickers; an upload shows on Send; a chip's × waits while its message is on its way`, opts, async () => {
    const t = await setUp(engine);
    try {
      assert.equal((await t.state()).attach.can, false, 'no policy: no "+"');
      await t.page.evaluate(() => yahuiChat.setAttachments({chips: [], policy: {maxBytes: 1000000, maxCount: 4}}));
      assert.equal((await t.state()).attach.can, true);
      await t.call('attach', 'photos');
      assert.deepEqual(t.posts('attachPick').map(m => m.source), ['photos']);
      await t.page.evaluate(() => yahuiChat.setAttachments({chips: [{id: 'a1', name: 'shot.png', size: 1000, sent: 500, state: 'uploading'}], policy: {maxBytes: 1000000, maxCount: 4}}));
      let s = await t.state();
      assert.deepEqual([s.send.uploading, s.send.progress, s.send.enabled], [true, 50, true]);
      await t.call('send');
      s = await t.state();
      assert.equal(s.attach.queued, true, 'waits for the upload');
      await t.call('cancelQueued');
      assert.equal((await t.state()).attach.queued, false);
      await t.page.evaluate(() => yahuiChat.setAttachments({chips: [{id: 'a1', name: 'shot.png', size: 1000, sent: 1000, state: 'ready'}], policy: {maxBytes: 1000000, maxCount: 4}}));
      await t.call('send');
      assert.deepEqual(t.posts('send').map(m => m.attachments), [['a1']]);
      await t.call('file', 'remove', 'a1');
      assert.equal(t.posts('attachRemove').length, 0, 'not while it is on its way');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the draft: the conversation's saved draft reaches the box; typing is saved for the conversation`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.evaluate(() => yahuiChat.reset({draftKey: 'm/c9', draft: 'kept from before'}));
      let s = await t.state();
      assert.equal(s.text, 'kept from before');
      const rev = s.textRev;
      await t.call('input', 'kept from before, and more');
      s = await t.state();
      assert.equal(s.textRev, rev, 'the box\'s own typing is not told back');
      await new Promise(r => setTimeout(r, 400));
      assert.deepEqual(t.posts('draft').at(-1), {type: 'draft', text: 'kept from before, and more', key: 'm/c9'});
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// Uthe work strip's tasks (`live.tasks`) go to the native box (its tasks button and sheet); the page draws
// no strip for them. A Mac pane (no nativeComposer) keeps its strip.
const TASKS = [
  {id: 'bg-1', kind: 'background_shell', state: 'running', title: 'npm run dev', started_at: '2026-01-01T10:00:01Z'},
  {id: 'sa-1', kind: 'subagent', state: 'running', title: 'explore the repo', started_at: '2026-01-01T10:00:02Z', child_conversation: 'conv-sa-1'},
  {id: 'sa-0', kind: 'subagent', state: 'completed', title: 'read the docs', duration_ms: 125000, child_conversation: 'conv-sa-0'},
  {id: 'bg-0', kind: 'background_shell', state: 'failed', title: 'make', duration_ms: 40000},
];
async function withTasks(engine, nativeComposer, tasks = TASKS) {
  const t = await openPage({engine, width: 390, height: 760, touch: true});
  await t.page.evaluate(() => new Promise(r => {
    document.documentElement.dataset.input = 'touch';
    r();
  }));
  const c = longConversation(2);
  c.live = live('idle', {tasks});
  c.capabilities = {available: ['prompt.submit'], unavailable: {}};
  c.meta = nativeComposer ? {nativeComposer: true} : {};
  await load(t.page, c);
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame(); await t.frame();
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  return Object.assign(t, {posts, state: () => JSON.parse(posts('composerState').at(-1).json)});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: native box: the tasks go to the box with how many run; no work strip is drawn`, opts, async () => {
    const t = await withTasks(engine, true);
    try {
      assert.equal(await t.page.locator('#dock-activity .tb.work').count(), 0, 'no work strip');
      assert.equal(await t.page.locator('#dock-activity .dockc[data-strip="work"]').count(), 0, 'no work card');
      const s = t.state();
      assert.equal(s.tasks.running, 2, 'the finished ones are not counted');
      assert.deepEqual(s.tasks.rows.map(r => [r.id, r.name, r.kind, r.kindLabel, r.state, r.group, r.since, r.duration, r.child]), [
        ['bg-1', 'npm run dev', 'background_shell', 'Background shell', 'running', 'running', '2026-01-01T10:00:01Z', null, null],
        ['sa-1', 'explore the repo', 'subagent', 'Sub-agent', 'running', 'running', '2026-01-01T10:00:02Z', null, 'conv-sa-1'],
        ['sa-0', 'read the docs', 'subagent', 'Sub-agent', 'completed', 'done', null, '2m 05s', 'conv-sa-0'],
        ['bg-0', 'make', 'background_shell', 'Background shell', 'failed', 'done', null, '40s', null],
      ]);
      // A sub-agent row: the app is asked to show its conversation in a sheet; a shell row asks nothing.
      await t.page.evaluate(() => { yahuiChat.composer.task('sa-1'); yahuiChat.composer.task('bg-1'); yahuiChat.composer.task('nope'); });
      await t.frame();
      assert.deepEqual(t.posts('openChild').map(m => [m.conversationId, m.title, m.sheet, m.state]), [['conv-sa-1', 'explore the repo', true, 'running']]);
      // A task ends: the count follows; dismissed ones leave the list as they left the strip.
      await t.page.evaluate(ts => yahuiChat.apply({header: {live: {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [],
        tasks: ts.map(x => x.id === 'bg-1' ? Object.assign({}, x, {state: 'completed', duration_ms: 3000}) : x)}}}), TASKS);
      await t.frame(); await t.frame();
      assert.equal(t.state().tasks.running, 1);
      await t.page.evaluate(() => yahuiChat.setMeta({provider: 'codex', dismissedTasks: ['bg-0']}));
      await t.frame(); await t.frame();
      // In the strip's order: the running one, then the finished ones (bg-1 has finished).
      assert.deepEqual(t.state().tasks.rows.map(r => r.id), ['sa-1', 'bg-1', 'sa-0']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: native box: no task at all, no tasks in the state`, opts, async () => {
    const t = await withTasks(engine, true, []);
    try {
      assert.equal(t.state().tasks, null);
      assert.equal(await t.page.locator('#dock-activity .tb.work').count(), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a Mac pane (no native box) keeps its work strip and posts no box state`, opts, async () => {
    const t = await withTasks(engine, false);
    try {
      assert.equal(await t.page.locator('#dock-activity .tb.work').count(), 1, 'the strip');
      assert.match(await t.page.locator('#dock-activity .tb.work').textContent(), /4 tasks.*2 running/);
      assert.equal(t.posts('composerState').length, 0);
      await t.page.evaluate(() => yahuiChat.composer.task('sa-1'));
      assert.equal(t.posts('openChild').length, 0, 'the box\'s call does nothing without the box');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
