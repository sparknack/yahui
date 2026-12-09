// node --test apple/Packages/YahuiApp/Tests/chat/subagents.test.mjs
// Sub-agents on the chat page, on MADE-UP items: messages between agents
// fold into the turn's work and count in its summary; a launch row, a task
// notice and a message open the sub-agent's transcript (read-only panel,
// live, with a way back); the task's state and result are on the parent's
// rows; the work strip follows the task to its end. The page part runs
// in headless Chromium when Playwright and Chrome are installed.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {existsSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';
import * as pk from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

let pos = 0;
const it = (kind, extra) => Object.assign({id: kind[0] + (++pos), kind, position: String(pos * 256), revision: '1', turn_id: 't1'}, extra);
const tool = (state, extra) => it('tool_call', Object.assign({name: 'Bash', tool_kind: 'execute', state, call_id: 'c' + pos, locations: []}, extra));
const peer = extra => it('peer_message', Object.assign({state: 'delivered', from: '/root/inventory', to: '/root', message_type: 'MESSAGE', encrypted: true}, extra));
const turn = extra => Object.assign({id: 't1', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 62000}, extra);
const types = rows => rows.map(r => r.type);

test('messages between agents are work: in the ended turn\'s fold, counted in its summary', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []}), tool('succeeded'), peer(), peer(), tool('succeeded'), peer({message_type: 'FINAL_ANSWER', encrypted: undefined, body: {text: 'Done.'}}),
    it('assistant_message', {blocks: [], phase: 'answer'})];
  const {rows} = P.project({items, turns: {t1: turn()}});
  assert.deepEqual(types(rows), ['top', 'user', 'fold', 'answer']);
  assert.equal(rows[2].items.length, 5);
  assert.equal(rows[2].summary.text, 'Worked for 1m 02s · 2 tools · 3 messages');
  assert.equal(rows[2].summary.messages, 3);
});

test('a running turn folds its messages with its tools; a message outside any turn stays a row', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []}), tool('succeeded'), peer(), peer(), tool('running'), peer({turn_id: null})];
  const live = {activity: {state: 'working'}, requests: [], queue: [], tasks: []};
  const {rows} = P.project({items, live, turns: {t1: turn({state: 'running', outcome: null})}});
  assert.deepEqual(types(rows), ['top', 'user', 'fold', 'peer_message']);
  assert.equal(rows[2].items.length, 4);
  assert.equal(rows[2].summary.text.split(' · ').slice(1).join(' · '), '2 tools · 2 messages');
  // One message alone in a turn: still in a fold, "1 message".
  pos = 0;
  const one = P.project({items: [it('user_message', {blocks: []}), peer()], turns: {t1: turn()}});
  assert.deepEqual(types(one.rows), ['top', 'user', 'fold']);
  assert.match(one.rows[2].summary.text, /· 1 message$/);
});

// ---------------------------------------------------------------------------
// The page (headless Chromium).

const here = dirname(fileURLToPath(import.meta.url));
const pagePath = resolve(here, '../../Sources/ChatHost/Resources/Chat/index.html');
let playwright = null;
for (const m of ['playwright', '/opt/node22/lib/node_modules/playwright']) { try { playwright = require(m); break; } catch { /* not installed */ } }
const chrome = process.env.CHROME || '/usr/bin/google-chrome';
const canRun = !!playwright && existsSync(chrome);

/** A made-up parent: one turn that launched a sub-agent, its messages and its result. */
function parent(taskState) {
  const text = s => [{type: 'text', body: {text: s}}];
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', created_at: '2026-01-01T10:00:00Z', turn_id: 'T1'}, x);
  const items = [
    at({id: 'u1', kind: 'user_message', blocks: text('Count the files')}),
    at({id: 't:call_s', kind: 'tool_call', name: 'spawn_agent', tool_kind: 'agent', state: 'succeeded', call_id: 'call_s', locations: [],
      summary: 'inventory', display: {type: 'task', task_id: 'call_s', agent_type: 'explorer', description: 'inventory'}, output: {text: '{"task_name":"/root/inventory"}'}}),
    at({id: 'p1', kind: 'peer_message', state: 'delivered', from: '/root/inventory', to: '/root', message_type: 'MESSAGE', encrypted: true, task_id: 'call_s'}),
    at({id: 'p2', kind: 'peer_message', state: 'delivered', from: '/root', to: '/root/inventory', message_type: 'MESSAGE', task_id: 'call_s', body: {text: '{"also": "count dirs", "depth": 2}'}}),
    at({id: 't:call_m', kind: 'tool_call', name: 'send_message', tool_kind: 'agent', state: 'succeeded', call_id: 'call_m', locations: [], summary: 'Also count dirs',
      input: {text: '{"target":"/root/inventory","message":"Also count **dirs**"}'}}),
    at({id: 'p3', kind: 'peer_message', state: 'delivered', from: '/root/inventory', to: '/root', message_type: 'FINAL_ANSWER', task_id: 'call_s', body: {text: 'Found **3** files.\n\n- a\n- b'}}),
    at({id: 'n1', kind: 'task_notice', task_id: 'call_s', state: 'completed', title: 'inventory', launched_by: 't:call_s'}),
    at({id: 'a1', kind: 'assistant_message', phase: 'answer', blocks: text('Three files.')}),
  ];
  const turns = [{id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 3000}];
  return {items, turns, live: live(taskState)};
}

function live(taskState) {
  return {activity: {state: 'idle', observed_at: '2026-01-01T10:00:00Z', freshness: 'live'}, requests: [], queue: [], schedules: [], settings: [],
    tasks: [{id: 'call_s', kind: 'subagent', state: taskState, title: 'inventory', agent: {name: 'Robie', agent_type: 'explorer'}, launched_by: 't:call_s',
      child_conversation: 'child-1', started_at: '2026-01-01T10:00:00Z', summary: taskState === 'completed' ? {text: 'Found **3** files.\n\n- a\n- b'} : undefined}]};
}

test('the page: the strip follows the task to its end; rows open the sub-agent\'s transcript; messages open to their payload',
  {skip: canRun ? false : 'Playwright or Chrome not installed'}, async () => {
    const browser = await playwright.chromium.launch({executablePath: chrome, args: ['--allow-file-access-from-files']});
    try {
      const page = await browser.newPage({viewport: {width: 900, height: 800}});
      const errors = [];
      page.on('pageerror', e => errors.push(String(e)));
      await page.addInitScript(() => { window.__posts = []; window.webkit = {messageHandlers: {yahui: {postMessage: m => window.__posts.push(m)}}}; });
      await page.goto(pathToFileURL(pagePath).href);
      const c = parent('running');
      await page.evaluate(c => {
        yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''});
        yahuiChat.reset({});
        yahuiChat.apply({header: {turns: c.turns, info: {}, live: c.live, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
      }, c);
      const frame = () => page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      const dbg = async () => { await frame(); return JSON.parse(await page.evaluate(() => yahuiChat.debug())); };
      const posts = () => page.evaluate(() => window.__posts.map(m => typeof m === 'string' ? JSON.parse(m) : m));

      // No top-level message rows: they are in the fold, counted.
      let d = await dbg();
      assert.ok(!d.types.peer_message, JSON.stringify(d.types));
      const head = await page.textContent('.wk-h');
      assert.match(head, /2 tools · 3 messages/);

      // Running: the strip says so.
      const dock = () => page.evaluate(() => (document.querySelector('#dock-activity') || document.body).textContent);
      assert.match(await dock(), /1 running/);
      // The sub-agent ends: the strip and its count follow.
      await page.evaluate(l => yahuiChat.apply({header: {live: l}}), live('completed'));
      await frame();
      assert.doesNotMatch(await dock(), /running/);

      // Open the fold: the launch row carries Open; messages are compact rows.
      await page.click('.wk-h');
      await frame();
      assert.equal(await page.locator('.wk-r.pm').count(), 3);
      assert.equal(await page.locator('.wk-r[data-target="t:call_s"] .sa-open').count(), 1);
      const pmText = await page.textContent('.wk-r.pm[data-target="p1"]');
      assert.match(pmText, /\/root\/inventory → \/root/);
      assert.match(pmText, /message/);
      // An encrypted payload is said, not shown.
      await page.click('.wk-r.pm[data-target="p1"]');
      await frame();
      assert.match(await page.textContent('#rows'), /payload is encrypted in Codex's record/);
      // A JSON payload is formatted; header fields apart.
      await page.click('.wk-r.pm[data-target="p2"]');
      await frame();
      const p2 = await page.evaluate(() => document.querySelector('.wk-r.pm[data-target="p2"]').nextElementSibling.innerText);
      assert.match(p2, /Type\s+MESSAGE/);
      assert.match(p2, /"depth": 2/);
      // Markdown payload drawn as Markdown.
      await page.click('.wk-r.pm[data-target="p3"]');
      await frame();
      assert.equal(await page.evaluate(() => document.querySelector('.wk-r.pm[data-target="p3"]').nextElementSibling.querySelectorAll('.pm-md strong, .pm-md li').length), 3);
      // A message sent by a tool to a sub-agent: To and the message, readable.
      await page.click('.wk-r[data-target="t:call_m"]');
      await frame();
      const sent = await page.evaluate(() => document.querySelector('.wk-r[data-target="t:call_m"]').nextElementSibling.innerText);
      assert.match(sent, /To\s+\/root\/inventory/);
      assert.match(sent, /Also count dirs/);

      // The task notice opens it too; the launch row's Open opens the panel.
      assert.equal(await page.locator('.nl .sa-open').count(), 1);
      await page.click('.wk-r[data-target="t:call_s"] .sa-open');
      await frame();
      assert.ok(await page.isVisible('#child .sa-panel'));
      assert.deepEqual((await posts()).filter(m => m.type === 'openChild').map(m => m.conversationId), ['child-1']);
      assert.match(await page.textContent('#child .hd'), /Finished/);
      // Live: the child's items arrive in patches; the panel draws them, read-only.
      const child = n => ({id: 'c' + n, kind: 'assistant_message', phase: 'commentary', turn_id: 'C1', position: String(n * 256), revision: '1', blocks: [{type: 'text', body: {text: 'Step ' + n}}]});
      await page.evaluate(x => yahuiChat.child.apply({header: {turns: [{id: 'C1', position: '0', revision: '1', state: 'running'}], info: {}, live: null, capabilities: {}, has_more: false}, upserts: x.map(i => JSON.stringify(i))}), [child(1), child(2)]);
      await page.evaluate(x => yahuiChat.child.apply({upserts: [JSON.stringify(x)]}), child(3));
      const body = await page.textContent('#child .bd');
      assert.match(body, /Step 1[\s\S]*Step 3/);
      assert.match(await page.textContent('#child .hd'), /Read-only/);
      // A narrow pane (the placement on wide ones: the test below, in both engines).
      await page.setViewportSize({width: 700, height: 800});
      await frame();
      assert.equal(await page.evaluate(() => document.body.classList.contains('sa-beside')), false, '700: the panel overlays the right part as before');
      // Over the column: an opaque plate with a shadow edge (nothing of the transcript shows through),
      // and the column is not reflowed under it.
      const over = await page.evaluate(() => {
        const cs = getComputedStyle(document.querySelector('#child .sa-panel'));
        return {bg: cs.backgroundColor, blur: cs.backdropFilter || cs.webkitBackdropFilter, shadow: cs.boxShadow, colW: document.querySelector('.col').getBoundingClientRect().width};
      });
      assert.ok(!/rgba\([^)]*, 0?\.\d+\)/.test(over.bg) && !/ \/ 0?\.\d/.test(over.bg), `opaque plate ${JSON.stringify(over)}`);
      assert.ok(over.shadow && over.shadow !== 'none', `shadow edge ${JSON.stringify(over)}`);
      assert.ok(over.colW >= 700 - 30, `the column keeps the pane's width ${JSON.stringify(over)}`);
      // Back to the conversation.
      await page.click('#child .sa-back');
      await frame();
      assert.ok(!(await page.isVisible('#child .sa-panel')));
      assert.ok((await posts()).some(m => m.type === 'closeChild'));
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  });

test('the page: a launch that returned while its sub-agent runs shows it running',
  {skip: canRun ? false : 'Playwright or Chrome not installed'}, async () => {
    const browser = await playwright.chromium.launch({executablePath: chrome, args: ['--allow-file-access-from-files']});
    try {
      const page = await browser.newPage({viewport: {width: 900, height: 800}});
      await page.addInitScript(() => { window.webkit = {messageHandlers: {yahui: {postMessage: () => {}}}}; });
      await page.goto(pathToFileURL(pagePath).href);
      const c = parent('running');
      await page.evaluate(c => {
        yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''});
        yahuiChat.reset({});
        yahuiChat.apply({header: {turns: c.turns, info: {}, live: c.live, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
      }, c);
      await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      await page.click('.wk-h');
      await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      const row = page.locator('.wk-r[data-target="t:call_s"]');
      assert.match(await row.getAttribute('class'), /\brun\b/);
      assert.match(await row.textContent(), /Running/);
    } finally {
      await browser.close();
    }
  });

test('the phone: Open asks for the native sheet (no page panel), with the task state, kept current; the sheet page is read-only',
  {skip: canRun ? false : 'Playwright or Chrome not installed'}, async () => {
    const browser = await playwright.chromium.launch({executablePath: chrome, args: ['--allow-file-access-from-files']});
    try {
      const page = await browser.newPage({viewport: {width: 390, height: 800}});
      const errors = [];
      page.on('pageerror', e => errors.push(String(e)));
      await page.addInitScript(() => { window.__posts = []; window.webkit = {messageHandlers: {yahui: {postMessage: m => window.__posts.push(m)}}}; });
      await page.goto(pathToFileURL(pagePath).href);
      await page.evaluate(() => { document.getElementById('pane').classList.add('v-body', 'phone'); document.documentElement.dataset.platform = 'phone'; });
      const c = parent('running');
      await page.evaluate(c => {
        yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''});
        yahuiChat.reset({});
        yahuiChat.apply({header: {turns: c.turns, info: {}, live: c.live, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
      }, c);
      const frame = () => page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      const posts = () => page.evaluate(() => window.__posts.map(m => typeof m === 'string' ? JSON.parse(m) : m));
      await frame();
      await page.click('.wk-h');
      await frame();
      await page.click('.wk-r[data-target="t:call_s"] .sa-open');
      await frame();
      assert.equal(await page.isVisible('#child .sa-panel'), false, 'no page panel on the phone');
      const open = (await posts()).filter(m => m.type === 'openChild');
      assert.deepEqual(open.map(m => [m.conversationId, m.sheet, m.state]), [['child-1', true, 'running']]);
      // The task ends: the sheet's state follows.
      await page.evaluate(l => yahuiChat.apply({header: {live: l}}), live('completed'));
      await frame();
      assert.deepEqual((await posts()).filter(m => m.type === 'childState').map(m => m.state), ['completed']);
      // The sheet's own page: read-only, no composer, the note once.
      await page.evaluate(() => yahuiChat.setMeta({agentName: 'Codex', subagentSheet: true, readOnly: true}));
      await frame();
      assert.equal(await page.isVisible('#composer'), false);
      assert.equal(await page.locator('.sa-sheet-note:visible').count(), 1);
      assert.deepEqual(errors, []);
    } finally { await browser.close(); }
  });

// The iPhone's sheet page before its first snapshot: loading, then its watch failed. The phone's
// composer rule (`#composer:not(.ro)`) once showed a composer there, the read-only state not come yet.
for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the phone's sheet page has no composer before its first snapshot, loading or failed`,
    {skip: engine === 'webkit' ? pk.skipWebKit : pk.skip}, async () => {
      const t = await pk.openPage({engine, width: 390, height: 800, touch: true});
      try {
        await t.page.evaluate(() => new Promise(r => {
          document.getElementById('pane').classList.add('v-body', 'phone');
          document.documentElement.dataset.platform = 'phone';
          const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
        }));
        // As the host does on `ready`: the meta, the reset, no session yet.
        await t.page.evaluate(() => {
          yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '',
            subagentSheet: true, subagentState: 'running', readOnly: true, canOpenTerminal: false});
          yahuiChat.reset({});
        });
        await t.frame();
        assert.equal(await t.page.isVisible('#composer'), false, 'loading: no composer');
        await t.page.evaluate(() => yahuiChat.closed('No such conversation'));
        await t.frame();
        assert.equal((await t.dbg()).loadError, 'No such conversation', 'the failure, in words');
        assert.equal(await t.page.isVisible('#composer'), false, 'failed: no composer');
        assert.equal(await t.page.locator('.sa-sheet-note:visible').count(), 1, 'the read-only note');
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
}

test('a sub-agent with nothing recorded: Working… while it runs, then that nothing was recorded (sheet page and side view)',
  {skip: canRun ? false : 'Playwright or Chrome not installed'}, async () => {
    const browser = await playwright.chromium.launch({executablePath: chrome, args: ['--allow-file-access-from-files']});
    try {
      const page = await browser.newPage({viewport: {width: 900, height: 800}});
      const errors = [];
      page.on('pageerror', e => errors.push(String(e)));
      await page.addInitScript(() => { window.__posts = []; window.webkit = {messageHandlers: {yahui: {postMessage: m => window.__posts.push(m)}}}; });
      await page.goto(pathToFileURL(pagePath).href);
      const frame = () => page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      // The iPhone's sheet page: an empty conversation of a running sub-agent.
      await page.evaluate(() => {
        yahuiChat.setMeta({agentName: 'Claude Code', subagentSheet: true, subagentState: 'running', readOnly: true, markHtml: ''});
        yahuiChat.reset({});
        yahuiChat.apply({header: {turns: [], info: {}, live: null, capabilities: {}, has_more: false}, upserts: []});
      });
      await frame();
      let text = await page.textContent('#rows');
      assert.match(text, /Working…/);
      assert.doesNotMatch(text, /No messages yet/);
      await page.evaluate(() => yahuiChat.setMeta({subagentState: 'completed'}));
      await frame();
      text = await page.textContent('#rows');
      assert.match(text, /Nothing was recorded for this sub-agent/);
      // The Mac's side view: Loading… until its first snapshot, then the same words.
      await page.evaluate(() => yahuiChat.setMeta({subagentSheet: false, subagentState: null}));
      const c = parent('running');
      await page.evaluate(c => {
        yahuiChat.reset({});
        yahuiChat.apply({header: {turns: c.turns, info: {}, live: c.live, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
      }, c);
      await frame();
      await page.click('.wk-h');
      await frame();
      await page.click('.wk-r[data-target="t:call_s"] .sa-open');
      await frame();
      assert.match(await page.textContent('#child .bd'), /Loading…/);
      assert.ok(await page.isVisible('#child .sa-loading .yx-spin'), 'a spinner and skeleton while it loads');
      // Failed before anything came: in words, with Try Again (which asks again and loads again).
      await page.evaluate(() => yahuiChat.child.failed('runtime_offline'));
      await frame();
      assert.match(await page.textContent('#child .bd'), /Couldn't load this sub-agent/);
      await page.click('#child [data-act="retry-child"]');
      await frame();
      assert.equal((await page.evaluate(() => window.__posts)).filter(m => m.type === 'openChild').length, 2, 'Try Again watches again');
      assert.match(await page.textContent('#child .bd'), /Loading…/);
      await page.evaluate(() => yahuiChat.child.apply({header: {turns: [], info: {}, live: null, capabilities: {}, has_more: false}, upserts: []}));
      await frame();
      assert.match(await page.textContent('#child .bd'), /Working…/);
      assert.doesNotMatch(await page.textContent('#child .bd'), /Loading…|Couldn't load/);
      assert.deepEqual(errors, []);
    } finally { await browser.close(); }
  });

// The panel's place on a wide pane, in both engines: the message column stays
// exactly where it is without the panel (centred) and the panel, at its normal width, sits 12 px
// right of it; less room: the column moves left only as far as needed (its width kept); less
// still: the panel covers the column's right part from the pane's right edge. The dock (strips,
// composer) lines up with the column; nothing scrolls sideways.
for (const engine of ['chromium', 'webkit']) {
  test(`the page (${engine}): the sub-agent panel beside the centred column, then pushing it, then over it`,
    {skip: engine === 'webkit' ? pk.skipWebKit : pk.skip}, async () => {
      const {browser, page, errors, frame} = await pk.openPage({width: 2200, height: 800, engine});
      try {
        await pk.load(page, parent('completed'));
        await frame();
        await page.click('.wk-h');
        await frame();
        const reopen = async () => { await page.click('.wk-r[data-target="t:call_s"] .sa-open'); await frame(); };
        const closeIt = async () => { await page.click('#child .sa-back'); await frame(); };
        await reopen();
        const geo = () => page.evaluate(() => {
          const c = document.querySelector('.col').getBoundingClientRect(), p = document.querySelector('#child .sa-panel').getBoundingClientRect();
          const d = document.querySelector('.dock-wrap .pdock-col').getBoundingClientRect(), sc = document.querySelector('.scroller');
          return {beside: document.body.classList.contains('sa-beside'), gap: Math.round(p.left - c.right), colL: c.left, colR: c.right,
            dockL: d.left, dockR: d.right, right: Math.round(sc.clientWidth - p.right), pw: Math.round(p.width),
            hscroll: document.documentElement.scrollWidth > innerWidth || sc.scrollWidth > sc.clientWidth};
        });
        // The column and the dock with the panel closed.
        const lone = () => page.evaluate(() => {
          const c = document.querySelector('.col').getBoundingClientRect(), d = document.querySelector('.dock-wrap .pdock-col').getBoundingClientRect();
          return {colL: c.left, colR: c.right, dockL: d.left, dockR: d.right};
        });
        const at = {};
        for (const w of [2200, 1600, 1200]) {
          await page.setViewportSize({width: w, height: 800});
          await frame();
          const g = await geo();
          await closeIt();
          const l = await lone();
          await reopen();
          at[w] = {g, l};
        }
        {
          // 1) Room at the column's right: nothing moves.
          const {g, l} = at[2200];
          assert.ok(g.beside, `2200: beside ${JSON.stringify(g)}`);
          assert.equal(g.colL, l.colL, `2200: the column's left edge as without the panel ${JSON.stringify({g, l})}`);
          assert.equal(g.colR, l.colR, '2200: and its right edge');
          assert.equal(g.dockL, l.dockL, '2200: the composer stays too');
          assert.equal(g.dockR, l.dockR);
          assert.equal(g.gap, 12, `2200: ${JSON.stringify(g)}`);
          assert.equal(g.pw, 440, '2200: the panel at its normal width');
          assert.ok(g.right >= 8, `2200: inside the pane ${JSON.stringify(g)}`);
          assert.equal(g.hscroll, false);
        }
        {
          // 2) Not enough: the column moves left only as far as needed, keeping its width.
          const {g, l} = at[1600];
          assert.ok(g.beside, `1600: beside ${JSON.stringify(g)}`);
          assert.ok(g.colL < l.colL - 1, `1600: the column moved left ${JSON.stringify({g, l})}`);
          assert.ok(g.colL >= 0, "1600: not past the pane's left edge");
          assert.ok(Math.abs((g.colR - g.colL) - (l.colR - l.colL)) < 1, '1600: the column keeps its width');
          assert.equal(g.gap, 12);
          assert.equal(g.pw, 440, '1600: the panel keeps its width');
          assert.equal(g.right, 8, `1600: the panel at the pane's right margin, the column moved no further ${JSON.stringify(g)}`);
          assert.ok(Math.abs(g.dockL - g.colL) < 1 && Math.abs(g.dockR - g.colR) < 1, '1600: the dock follows the column');
          assert.equal(g.hscroll, false);
        }
        {
          // 3) Still not enough: over the column's right part from the pane's right edge; the column stays put.
          const {g, l} = at[1200];
          assert.equal(g.beside, false, `1200: the panel overlays ${JSON.stringify(g)}`);
          assert.equal(g.colL, l.colL, '1200: the column does not move');
          assert.ok(g.right <= 16, `1200: anchored at the pane's right edge ${JSON.stringify(g)}`);
          assert.ok(g.gap < 0, `1200: it covers the column's right part ${JSON.stringify(g)}`);
        }
        assert.deepEqual(errors, []);
      } finally { await browser.close(); }
    });
}
