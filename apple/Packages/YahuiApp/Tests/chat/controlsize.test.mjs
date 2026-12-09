// node --test apple/Packages/YahuiApp/Tests/chat/controlsize.test.mjs
// Controls keep their size in a narrow row (shared.css): at 320 and 375 px, in a Mac pane and on the
// phone, with long titles beside them, every control and mark in the rows that hold them is at least
// as wide as it is on its own, a round one stays square (within 1 px), and nothing runs past its row
// or the page; the text beside them gives way. The rows: the work strip above the
// composer (the phone's round ▴ was drawn as a narrow oval beside a long title), an open strip's card
// (its head and its rows), request cards (their head with "1 of 2", their buttons), the composer's
// controls (a link's mark, the context ring, Send), a notice, a fold's head, the sub-agent panel's
// head. The setting chips: the longest value gives way first, a short one stays whole.
// Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const LONG = 'Find out why the nightly integration suite stalls on the reader shard after the cache warm-up step';
const PATH = '/Users/example/projects/demo/scripts/a-long-directory-name/another-long-directory/run-the-nightly-suite.sh --shard=3';
const text = s => [{type: 'text', body: {text: s}}];
const ago = s => new Date(Date.now() - s * 1000).toISOString();
const ahead = s => new Date(Date.now() + s * 1000).toISOString();
const info = (links = true) => ({settings: [{category: 'model', value: 'model-large-preview'}, {category: 'effort', value: 'xhigh'}],
  context: {used_tokens: 157000, window_tokens: 272000},
  rate_limits: [{window: '300m', used_percent: 37, resets_at: '2030-01-01T16:00:00Z', observed_at: '2030-01-01T10:00:00Z'}],
  links: links ? [{kind: 'pull_request', url: 'https://example.com/review/7', label: '#1234 ' + LONG}] : []});
const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
// Spinners still: a turning square's box is wider than the square.
const STILL = {reducedMotion: 'reduce'};

/** Two commands an earlier turn left running (background tasks), more background tasks and sub-agents with
 *  long titles (the work strip; some finished: Dismiss), a running hook, a running fold: every row with a control. */
function dock({tasks = 'both'} = {}) {
  let p = 0;
  const at = (turn, x) => Object.assign({position: String(++p * 256), revision: '1', created_at: ago(3000), turn_id: turn}, x);
  const shell = (turn, id, cmd) => at(turn, {id, kind: 'tool_call', name: 'run_command', tool_kind: 'execute', state: 'running', call_id: id, locations: [],
    started_at: ago(2800), display: {type: 'shell', command: cmd}});
  const items = [
    at('t1', {id: 'u1', kind: 'user_message', blocks: text('Start the two jobs')}),
    shell('t1', 'c1', PATH), shell('t1', 'c2', 'cargo build --release --workspace --all-features'),
    at('t1', {id: 'a1', kind: 'assistant_message', phase: 'answer', blocks: text('Both started.')}),
    at('t2', {id: 'u2', kind: 'user_message', blocks: text('And now?')}),
    at('t2', {id: 'h2', kind: 'hook', event: 'PreToolUse', name: LONG, outcome: 'running'}),
    shell('t2', 'c3', PATH),
  ];
  const bg = [
    {id: 'bg1', kind: 'background_shell', state: 'running', launched_by: 'c1', background: true, title: LONG, started_at: ago(2790)},
    {id: 'bg2', kind: 'background_shell', state: 'running', launched_by: 'c2', background: true, title: PATH, started_at: ago(2790)},
    {id: 'bg3', kind: 'background_shell', state: 'completed', title: LONG, output: {path: '/Users/example/out.log'}},
  ];
  const sa = [
    {id: 'sa1', kind: 'subagent', state: 'running', title: LONG, started_at: ago(100), child_conversation: 'child-1'},
    {id: 'sa2', kind: 'subagent', state: 'completed', title: PATH},
  ];
  return {items, turns: [{id: 't1', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 62000, started_at: ago(3000)},
    {id: 't2', position: '1', revision: '1', state: 'running', started_at: ago(60)}],
  live: {activity: {state: 'working', since: ago(60)}, requests: [], queue: [], schedules: [], settings: [],
    tasks: tasks === 'subagents' ? sa : tasks === 'background' ? bg : [...sa, ...bg]},
  info: info(), capabilities: {available: ['prompt.submit', 'setting.set', 'agent.interrupt'], unavailable: {}}, meta: {showHooks: true}};
}

/** Two requests (a permission with a long option, a question): each card's head says "1 of 2" / "2 of 2". */
function requests() {
  const items = [{id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', created_at: ago(9), blocks: text('Go')},
    {id: 'c1', kind: 'tool_call', turn_id: 'T1', position: '512', revision: '1', name: 'exec_command', tool_kind: 'execute', state: 'running', call_id: 'c1', locations: [],
      display: {type: 'shell', command: PATH}}];
  return {items, turns: [{id: 'T1', position: '256', revision: '1', state: 'running', started_at: ago(9)}], info: info(false),
    live: {activity: {state: 'working', since: ago(9)}, queue: [], schedules: [], settings: [], tasks: [], requests: [
      {id: 'rq1', kind: 'permission', title: LONG, tool_call: 'c1', subject: {command: PATH}, deadline: ahead(600),
        options: [{id: 'o1', label: 'Yes, proceed', kind: 'allow_once'}, {id: 'o2', label: 'Yes, and don\'t ask again for ' + PATH, kind: 'allow_always'},
          {id: 'o3', label: 'No', kind: 'reject_once'}]},
      {id: 'rq2', kind: 'question', title: LONG, subject: {}, question: {text: LONG}, options: [{id: 'a', label: PATH}, {id: 'b', label: 'Keep it'}]},
    ]},
    capabilities: {available: ['request.answer'], unavailable: {'prompt.submit': 'request_pending'}}};
}

async function phoneLayout(page) {
  // As ChatPhoneHost does: the phone layout and phone.css.
  await page.evaluate(() => new Promise(r => {
    document.getElementById('pane').classList.add('v-body', 'phone');
    document.documentElement.dataset.platform = 'phone';
    const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
  }));
}

/** Every drawn row that holds controls: each control's box against its own size, round ones square, all
 *  of it inside its row (a card's rows: inside the card, whose padding a round plate may reach into)
 *  and the window; the page not wider than the window. */
const measure = page => page.evaluate(() => {
  const ROWS = '#dock-activity .tb, #dock-activity .yx-kicker, #dock-activity .sarow, #dock-activity .yx-actions, #composer, #composer .mc-ctl, .yx-notice, .wk-h, #child .sa-panel .hd';
  const CONTROLS = 'button, [role="button"], .yx-spin, .yx-dot, .ki, .st-ic, .yx-badge, .pg, .mc-ctx, a.lk';
  const shown = e => e.checkVisibility({visibilityProperty: true}) && !e.closest('[hidden], .sr');
  // The row a control sits in (the phone's composer lays its controls in its own row: .mc-ctl is display: contents).
  const rowOf = c => { for (let e = c.parentElement; e; e = e.parentElement) if (e.matches(ROWS) && getComputedStyle(e).display !== 'contents') return e; return null; };
  const name = e => (e.className && typeof e.className === 'string' ? '.' + e.className.trim().split(/\s+/).join('.') : e.tagName.toLowerCase()) + ` "${(e.textContent || '').trim().slice(0, 16)}"`;
  const bad = [];
  let controls = 0;
  for (const row of document.querySelectorAll(ROWS)) {
    if (!shown(row)) continue;
    const rb = row.getBoundingClientRect();
    if (!rb.width) continue;
    const ob = (row.closest('.yx-card, .sa-panel') || row).getBoundingClientRect();
    const W = document.documentElement.clientWidth;
    for (const c of row.querySelectorAll(CONTROLS)) {
      // The row's own controls: not a nested row's, not the row itself, not one laid over the row.
      if (!shown(c) || c.matches(ROWS) || rowOf(c) !== row) continue;
      if (c.matches('.chips-c .chip')) continue;   // the setting chips give way by design: their own test
      const cs = getComputedStyle(c);
      if (cs.position === 'absolute' || cs.position === 'fixed' || cs.display === 'contents') continue;
      const r = c.getBoundingClientRect();
      if (!r.width && !r.height) continue;
      // Its own size: the same box taken out of the row's flow (its width and height, else its content's).
      const keep = c.style.cssText;
      c.style.position = 'absolute';
      const own = c.getBoundingClientRect();
      c.style.cssText = keep;
      controls++;
      const what = `${name(c)} in ${name(row)}`;
      // A label longer than the row wraps inside its button (a request's option): not a set size.
      if (own.width <= rb.width + 0.5 && r.width < own.width - 0.5) bad.push(`${what}: ${r.width.toFixed(1)} px wide, ${own.width.toFixed(1)} px on its own`);
      if (/%$/.test(cs.borderTopLeftRadius) && parseFloat(cs.borderTopLeftRadius) >= 50 && Math.abs(r.width - r.height) > 1)
        bad.push(`${what}: round, drawn ${r.width.toFixed(1)} × ${r.height.toFixed(1)}`);
      if (r.left < ob.left - 0.5 || r.right > ob.right + 0.5 || r.left < -0.5 || r.right > W + 0.5)
        bad.push(`${what}: ${r.left.toFixed(1)}..${r.right.toFixed(1)}, past its row ${ob.left.toFixed(1)}..${ob.right.toFixed(1)} or the window's ${W} px`);
    }
  }
  const page = document.scrollingElement.scrollWidth, win = document.documentElement.clientWidth;
  if (page > win) bad.push(`the page is ${page} px wide in a ${win} px window`);
  return {bad, controls};
});

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;
  for (const phone of [false, true]) {
    for (const width of [320, 375]) {
      const where = `${engine}, ${phone ? 'phone' : 'Mac pane'}, ${width} px`;

      test(`${where}: every control beside a long title keeps its size; round ones stay round; nothing runs past its row`, {skip: sk}, async () => {
        const t = await openPage({engine, width, height: 800, touch: phone, media: STILL});
        try {
          if (phone) await phoneLayout(t.page);
          await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
          // The conversation takes attachments: "+" among the composer's controls.
          await t.page.evaluate(() => yahuiChat.setAttachments({chips: [], policy: {maxBytes: 2e7, maxCount: 10}}));
          const bad = [];
          const check = async (state, min) => {
            await t.frame(); await t.frame();
            const m = await measure(t.page);
            assert.ok(m.controls >= min, `${state}: ${m.controls} controls measured (at least ${min})`);
            bad.push(...m.bad.map(b => `${state}: ${b}`));
          };
          // The work strip (spinner, Dismiss Completed, ▴), the composer.
          await load(t.page, dock());
          await check('the work strip', 9);
          assert.match(await t.page.textContent('#dock-activity .tb.work'), /3 running/);
          // Sub-agents alone; then the card open (head: Dismiss, ▾; rows: marks, ✕).
          await load(t.page, dock({tasks: 'subagents'}));
          await check('the sub-agents strip', 9);
          await t.page.click('#dock-activity .tb.work');
          await check('the sub-agents card', 11);
          // Every conversation's list is the same card (`work`), and `load` resets the same conversation
          // (no draftKey), which keeps its open card: so it is closed here by its own ▾ before the next one.
          await t.page.click('#dock-activity .dockc .strip-x');
          // Background tasks: a row's Output, ↑ to its launch, ✕.
          await load(t.page, dock({tasks: 'background'}));
          await t.page.click('#dock-activity .tb.work');
          await check('the background card', 13);
          assert.equal(await t.page.locator('#dock-activity .dockc .sarow .sa-out').count(), 1, 'Output drawn');
          assert.equal(await t.page.locator('#dock-activity .dockc .sarow .sa-go').count(), 2, '↑ drawn');
          await t.page.click('#dock-activity .dockc .strip-x');
          // Request cards: their head ("1 of 2"), their buttons.
          await load(t.page, requests());
          await check('the request cards', 9);
          assert.equal(await t.page.locator('#dock-activity .yx-kicker .pg').count(), 2, '"1 of 2" drawn');
          if (!phone) {
            // The sub-agent panel (the Mac's; the phone opens a native sheet): ‹ back, its state, ✕.
            await load(t.page, dock({tasks: 'subagents'}));
            await t.page.click('#dock-activity .tb.work');
            await t.frame();
            await t.page.click('#dock-activity .sarow[data-act="open-child"]');
            await t.page.evaluate(() => yahuiChat.child.apply({header: {turns: [{id: 'C1', position: '0', revision: '1', state: 'running'}], info: {}, live: null, capabilities: {}, has_more: false},
              upserts: [JSON.stringify({id: 'm1', kind: 'assistant_message', phase: 'commentary', turn_id: 'C1', position: '256', revision: '1', blocks: [{type: 'text', body: {text: 'Step one'}}]})]}));
            await check('the sub-agent panel', 14);
            assert.equal(await t.page.locator('#child .sa-panel .hd .x').count(), 1, 'its ✕ drawn');
          }
          assert.deepEqual(bad, []);
          assert.deepEqual(t.errors, []);
        } finally { await t.browser.close(); }
      });

      test(`${where}: the setting chips: the longest value gives way first, a short one stays whole`, {skip: sk}, async () => {
        const t = await openPage({engine, width, height: 700, touch: phone, media: STILL});
        try {
          if (phone) await phoneLayout(t.page);
          await load(t.page, {items: [], turns: [], info: info(false), capabilities: {available: ['prompt.submit', 'setting.set'], unavailable: {}}});
          await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
          await t.frame(); await t.frame();
          const chips = await t.page.$$eval('#composer .chips-c .chip', cs => cs.map(c => {
            const w = c.getBoundingClientRect().width, keep = c.style.cssText;
            c.style.position = 'absolute';
            const own = c.getBoundingClientRect().width;
            c.style.cssText = keep;
            return {text: c.textContent, w, own};
          }));
          assert.deepEqual(chips.map(c => c.text), ['model-large-preview', 'xhigh']);
          const [model, effort] = chips;
          assert.ok(effort.w >= effort.own - 0.5, `"xhigh" whole: ${JSON.stringify(chips)}`);
          // The value that gives way keeps at least the room the whole one has.
          assert.ok(model.w >= Math.min(model.own, effort.own) - 0.5, `the model's room: ${JSON.stringify(chips)}`);
          const m = await measure(t.page);
          assert.deepEqual(m.bad, []);
          assert.deepEqual(t.errors, []);
        } finally { await t.browser.close(); }
      });
    }
  }
}
