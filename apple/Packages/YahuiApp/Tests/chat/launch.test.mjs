// node --test apple/Packages/YahuiApp/Tests/chat/launch.test.mjs
// Starting an agent in a terminal (03.03 §2.2; protocol/agent-launch.md): the page draws `Terminal.launch`
// (yahuiChat.setLaunch) in place of a conversation. starting and ready: the agent's mark and "Starting
// <agent>…"; a message sent waits ("Sends when ready") and goes by itself, one at a time: with launchSend
// while the launch is ready, with send (prompt.submit) once the conversation the agent started is shown.
// asking: the ask as a request card in the middle (kicker words per kind, paths and message, the agent's
// options in its order, decline in the danger tone, `open` options as rows of a list), answered with
// launchAnswer. needs_terminal: one sentence per reason, the screen's line, Open terminal (signed_out: the
// sign-in card); the waiting messages go back into the composer. Ended without a conversation, or replaced by
// another launch: the waiting messages are a draft again, never sent by a later launch. A send whose outcome is
// unknown is never sent again. The conversation the agent started, before its first message: its pending
// requests in the middle, as the ask was; the waiting messages go once its capabilities list prompt.submit.
// Constructed protocol data only.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, longConversation, skip, skipWebKit} from './pagekit.mjs';

const META = {agentName: 'Claude Code', agentKind: 'claude', provider: 'claude', machine: 'machine-a', home: '/Users/example', markHtml: '<span class="mk"></span>'};
const CODEX = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'machine-a', home: '/Users/example', markHtml: '<span class="mk"></span>'};
const PANE = 'machine-a/pane-3', CONV = 'machine-a/conv-1';
const SEND = {mode: 'send', canSend: true, sendReason: null};
const L = (state, extra) => Object.assign({id: 'ln-1', agent: 'claude', state}, extra || {});
// As the source gives them (core/yahui-protocol/tests/fixtures/agent/launch.json).
const FOLDER = {
  id: 'rq_8f2a61', kind: 'trust', title: 'Accessing workspace',
  message: {text: 'The agent will read, edit and run files in this folder.'}, subject: {paths: ['/Users/example/src/app']},
  options: [{id: 'o1', label: 'No, exit', kind: 'decline'}, {id: 'o2', label: 'Yes, I trust this folder', kind: 'allow_always'}],
};
const YOLO = {
  id: 'rq_y1', kind: 'yolo_confirm', title: 'Bypass Permissions mode',
  message: {text: 'Claude Code will not ask before running commands.'},
  options: [{id: 'o1', label: 'No, exit', kind: 'decline'}, {id: 'o2', label: 'Yes, I accept', kind: 'allow_once'}],
};
// An agent whose trust dialog has no way back: the source adds the decline (`exit`) after the agent's own option.
const CODEX_FOLDER = {
  id: 'rq_c41d07', kind: 'trust', title: 'Folder access', subject: {paths: ['/Users/example/src/app']},
  options: [{id: 'o1', label: 'Trust and continue', kind: 'allow_always'}, {id: 'exit', label: 'No, exit', kind: 'decline'}],
};
// Codex's folder trust whose key legend offers its own quit (`ctrl+c`): that is the decline.
const CODEX_QUIT = {
  id: 'rq_c41d08', kind: 'trust', title: 'Folder access', subject: {paths: ['/Users/example/src/app']},
  message: {text: 'Trust this folder? The agent can read, edit, and run files here, subject to your permission settings.'},
  options: [{id: 'o1', label: 'Trust and continue', kind: 'allow_always'}, {id: 'ctrl+c', label: 'Quit', kind: 'decline'}],
};
// Codex's hook review (core/yahui-protocol/tests/fixtures/agent/launch.json `terminal_asking_hooks`): no decline;
// "Review hooks" opens the hooks panel (`open`).
const HOOKS = {
  id: 'rq_5b0e2c', kind: 'trust', title: 'Hooks need review',
  message: {text: '3 hooks are new or changed.\nHooks can run outside the sandbox after you trust them.'},
  options: [{id: 'o1', label: 'Review hooks', kind: 'open'}, {id: 'o2', label: 'Trust all and continue', kind: 'allow_always'},
    {id: 'o3', label: "Continue without trusting (hooks won't run)", kind: 'skip'}],
};
// Its hooks panel, a request of the conversation the agent started: the list of events, then one event's hooks.
const HOOKS_LIST = {
  id: 'rq_91d0aa', kind: 'trust', title: 'Hooks', created_at: '2026-12-01T09:00:00Z', blocking: true,
  message: {text: 'Lifecycle hooks from config and enabled plugins.\n\n3 hooks need review before they can run.'},
  options: [{id: 'o6', label: 'SessionStart', kind: 'open', description: 'When a new session starts'},
    {id: 'o8', label: 'UserPromptSubmit', kind: 'open', description: 'When the user submits a prompt'},
    {id: 'more', label: 'Show more', kind: 'open'}, {id: 't', label: 'Trust all', kind: 'allow_always'}, {id: 'esc', label: 'Close', kind: 'skip'}],
};
const HOOK_VIEW = {
  id: 'rq_44c1e0', kind: 'trust', title: 'SessionStart hooks', created_at: '2026-12-01T09:00:02Z', blocking: true,
  message: {text: '1 hook needs review before it can run.\n\nEvent SessionStart\nSource User config\nMode Sync\nTimeout 10s\nTrust New hook - review required'},
  subject: {command: '/Users/example/bin/notify session-start', paths: ['/Users/example/.codex/hooks.json']},
  options: [{id: 't', label: 'Trust', kind: 'allow_always'}, {id: 'esc', label: 'Back', kind: 'cancel'}],
};
// An event holding several hooks, the first selected: the others as rows.
const HOOK_VIEW_MANY = Object.assign({}, HOOK_VIEW, {
  id: 'rq_44c1e1', options: [...[2, 3, 4, 5, 6].map(n => ({id: `o${n}`, label: `Unnamed hook ${n} · new`, kind: 'open'})), ...HOOK_VIEW.options],
});
// The capabilities of a conversation while a dialog is open, and once it is closed.
const PENDING = {available: ['request.answer'], unavailable: {'prompt.submit': 'request_pending'}};
const OPEN = {available: ['prompt.submit'], unavailable: {}};
const ASKING = {mode: 'send', canSend: false, sendReason: 'request_pending'};
const TEXT = 'Summarise the README', SECOND = 'Then list the open issues', THIRD = 'And the failing tests';
// One sentence per reason (requests.js REASONS).
const WORDS = {
  first_run_setup: 'Claude Code shows its first-run setup: finish it in the terminal',
  screen_unknown: "Yahui doesn't recognise Claude Code's screen right now",
  launch_timeout: 'Claude Code is taking longer than expected to start',
  command_not_found: "Claude Code wasn't found on this machine",
  agent_exited: 'Claude Code ended: the terminal is back at its shell',
};

async function setUp(engine, {phone = false, zoom = 1, readOnly = false, launch = L('starting'), meta = META, native = false} = {}) {
  const t = await openPage(phone || native ? {engine, width: 390, height: 800, touch: engine === 'chromium'} : {engine, width: 900, height: 800});
  // A set-up that fails (a page without the launch calls) closes its browser: the test fails, nothing is left running.
  try { await start(t, {phone, zoom, readOnly, launch, meta, native}); } catch (err) { await t.browser.close(); throw err; }
  return t;
}

async function start(t, {phone, zoom, readOnly, launch, meta, native}) {
  if (phone || native) {
    await t.page.evaluate(z => new Promise(r => {
      document.documentElement.dataset.input = 'touch';
      document.documentElement.style.zoom = String(z);
      r();
    }), zoom);
  }
  // What the host does for a pane whose terminal has a launch: the pane's page, the launcher named, then the launch.
  await t.page.evaluate(([m, k]) => { yahuiChat.setMeta(m); yahuiChat.reset({draftKey: k, draft: ''}); },
    [Object.assign({}, meta, readOnly ? {readOnly: true} : {}, native ? {nativeComposer: true} : {}), PANE]);
  if (launch) await t.page.evaluate(l => yahuiChat.setLaunch(l), launch);
  await t.frame();
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  const text = sel => t.page.$eval(sel, e => e.innerText.replace(/\s+/g, ' ').trim()).catch(() => null);
  const setLaunch = async l => { await t.page.evaluate(l => yahuiChat.setLaunch(l), l); await t.frame(); };
  const call = async (fn, arg) => { await t.page.evaluate(([fn, arg]) => yahuiChat[fn](arg), [fn, arg]); await t.frame(); };
  const type = async s => { await t.page.fill('#composer-input', s); await t.page.press('#composer-input', 'Enter'); await t.frame(); };
  const rows = () => t.page.$$eval('#tray .yx-qi.held', els => els.map(e => e.dataset.q));
  const input = () => t.page.$eval('#composer-input', ta => ta.value);
  // The session bound: the host shows the conversation the agent started (another draftKey) and its composer.
  const bind = async () => {
    await t.page.evaluate(([k, c]) => {
      yahuiChat.reset({draftKey: k, draft: ''});
      yahuiChat.apply({header: {turns: c.turns, info: {}, live: {activity: {state: 'idle', observed_at: '2026-12-03T10:00:00Z', freshness: 'live'}},
        capabilities: {available: ['prompt.submit'], unavailable: {}}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
    }, [CONV, longConversation(1)]);
    await t.frame();
  };
  const composer = async c => { await t.page.evaluate(c => yahuiChat.setComposer(c), c); await t.frame(); };
  // The hand-over alone: the host shows the conversation the agent started, before its state has come.
  const handOver = async () => { await t.page.evaluate(k => yahuiChat.reset({draftKey: k, draft: ''}), CONV); await t.frame(); };
  // The conversation's state: its pending requests, its capabilities and (`c`) what its record holds (none: nothing yet).
  const state = async (requests, caps, c) => {
    await t.page.evaluate(([rs, caps, c]) => yahuiChat.apply({header: {turns: c ? c.turns : [], info: {},
      live: {activity: {state: 'idle', observed_at: '2026-12-03T10:00:00Z', freshness: 'live'}, requests: rs}, capabilities: caps, has_more: false},
      upserts: c ? c.items.map(i => JSON.stringify(i)) : []}), [requests, caps, c || null]);
    await t.frame();
  };
  Object.assign(t, {posts, text, setLaunch, call, type, rows, input, bind, composer, handOver, state});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: starting shows the mark and the agent; a message waits, then goes with launch.send one at a time`, opts, async () => {
    const t = await setUp(engine);
    try {
      assert.equal(await t.page.locator('#launch').isVisible(), true);
      assert.equal(await t.text('#launch'), 'Starting Claude Code…');
      assert.equal(await t.page.locator('#launch .lc-ring .mk').count(), 1, "the agent's mark");
      assert.equal(await t.page.locator('#rows .row').count(), 0, 'no conversation yet');
      assert.deepEqual((await t.dbg()).launch, {id: 'ln-1', state: 'starting', view: 'start', shown: true});
      assert.equal(t.posts('commands').length, 0, 'no conversation to list commands for');
      // The composer takes a message; it waits.
      await t.page.fill('#composer-input', TEXT);
      assert.equal(await t.page.locator('#composer-send').isDisabled(), false);
      assert.equal(await t.page.getAttribute('#composer-send', 'title'), 'Sends when ready (↩)');
      await t.page.press('#composer-input', 'Enter');
      await t.frame();
      assert.equal(t.posts('launchSend').length + t.posts('send').length, 0, 'nothing goes before ready');
      assert.equal(await t.input(), '');
      assert.equal(await t.text('#tray'), `Sends when ready ${TEXT} Edit Dismiss`);
      assert.deepEqual([t.posts('draft').at(-1).text, t.posts('draft').at(-1).key], [TEXT, PANE], 'kept in the saved draft');
      await t.type(SECOND);
      assert.deepEqual(await t.rows(), ['waiting', 'waiting']);
      // The rows sit in the tray, one under the other, above the composer (none drawn over another).
      const boxes = await t.page.$$eval('#tray .yx-qi.held, #composer', els => els.map(e => { const r = e.getBoundingClientRect(); return [Math.round(r.top), Math.round(r.bottom)]; }));
      for (let i = 1; i < boxes.length; i++) assert.ok(boxes[i][0] >= boxes[i - 1][1] - 1, JSON.stringify(boxes));
      // Ready: the first goes, alone.
      await t.setLaunch(L('ready'));
      assert.equal(await t.text('#launch'), 'Starting Claude Code…');
      assert.deepEqual(t.posts('launchSend').map(m => [m.launch_id, m.text, m.id]), [['ln-1', TEXT, 'ls1']]);
      assert.deepEqual(await t.rows(), ['sending', 'waiting']);
      assert.equal(await t.page.locator('#tray .yx-qi.held[data-q="sending"] button').count(), 0, 'on its way: no longer editable');
      assert.equal(t.posts('draft').at(-1).text, SECOND, 'the saved draft has what has not gone');
      await t.call('launchSendResult', {id: 'ls1', receipt: 'delivered', commandId: 'cmd-1'});
      assert.deepEqual(t.posts('launchSend').map(m => m.text), [TEXT, SECOND]);
      assert.deepEqual(await t.rows(), ['sent', 'sending']);
      assert.match(await t.text('#tray .yx-qi.held[data-q="sent"]'), new RegExp(`^Sent ${TEXT}$`));
      await t.call('launchSendResult', {id: 'ls2', receipt: 'delivered'});
      assert.deepEqual(await t.rows(), ['sent', 'sent']);
      // Ready: a new message goes at once.
      await t.page.fill('#composer-input', THIRD);
      assert.equal(await t.page.getAttribute('#composer-send', 'title'), 'Send (↩)');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a waiting message's Edit and Dismiss`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.type(TEXT);
      await t.type(SECOND);
      await t.page.fill('#composer-input', 'my draft');
      await t.page.locator('#tray [data-act="edit-held"]').first().click();
      assert.equal(await t.input(), `${TEXT}\nmy draft`);
      await t.page.click('#tray [data-act="dismiss-held"]');
      assert.deepEqual(await t.rows(), []);
      await t.setLaunch(L('ready'));
      assert.equal(t.posts('launchSend').length, 0, 'nothing left to send');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: waiting messages go to the conversation the agent started, never twice`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.type(TEXT);
      await t.type(SECOND);
      await t.setLaunch(L('ready'));
      await t.call('launchSendResult', {id: 'ls1', receipt: 'delivered'});   // TEXT went; SECOND on its way
      await t.type(THIRD);                                                    // waits behind it
      await t.page.fill('#composer-input', 'my draft');
      assert.deepEqual(await t.rows(), ['sent', 'sending', 'waiting']);
      // Bound: the launch goes in the same change that brings the session; the host shows the conversation,
      // then says the launch is gone.
      await t.bind();
      await t.setLaunch(null);
      await t.composer(SEND);
      assert.equal(await t.page.locator('#launch').isVisible(), false);
      assert.equal((await t.dbg()).launch, null);
      assert.ok(await t.page.locator('#rows .row').count() > 0, 'the conversation is shown');
      assert.equal(t.posts('commands').length, 1, 'its commands asked for now');
      // The pane's key keeps nothing; the conversation's has what has not gone, the composer its text.
      assert.ok(t.posts('draft').some(m => m.key === PANE && m.text === ''));
      assert.deepEqual([t.posts('draft').at(-1).key, t.posts('draft').at(-1).text], [CONV, `${THIRD}\nmy draft`]);
      assert.equal(await t.input(), 'my draft');
      // The one sent is the record's now; the one on its way says what became of it; nothing goes before that.
      assert.deepEqual(await t.rows(), ['sending', 'waiting']);
      assert.equal(t.posts('send').length, 0);
      await t.call('launchSendResult', {id: 'ls2', receipt: 'delivered'});
      // Then the next with prompt.submit.
      assert.deepEqual(t.posts('send').map(m => m.text), [THIRD]);
      assert.deepEqual(t.posts('launchSend').map(m => m.text), [TEXT, SECOND], 'no launch.send after the launch');
      await t.call('sendResult', {receipt: 'delivered'});
      assert.deepEqual(await t.rows(), []);
      assert.equal(await t.input(), 'my draft');
      assert.equal(t.posts('draft').at(-1).text, 'my draft');
      assert.deepEqual(t.posts('send').map(m => m.text), [THIRD], 'nothing sent twice');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the launch said gone before the conversation is shown: what waited is a draft, carried there, not sent`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.type(TEXT);
      await t.type(SECOND);
      await t.setLaunch(L('ready'));                                          // TEXT on its way
      await t.setLaunch(null);
      assert.deepEqual(await t.rows(), ['sending']);
      assert.equal(await t.input(), SECOND);
      await t.bind();
      await t.composer(SEND);
      // The composer's text goes with the conversation the pane shows now; the one on its way says what became of it.
      assert.equal(await t.input(), SECOND);
      assert.deepEqual([t.posts('draft').at(-1).key, t.posts('draft').at(-1).text], [CONV, SECOND]);
      await t.call('launchSendResult', {id: 'ls1', receipt: 'delivered'});
      assert.deepEqual(await t.rows(), []);
      assert.equal(t.posts('send').length, 0, 'nothing sent by itself');
      assert.deepEqual(t.posts('launchSend').map(m => m.text), [TEXT]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a launch that ends without a conversation: what waited is a draft again, never sent by a later launch`, opts, async () => {
    const t = await setUp(engine, {launch: L('asking', {ask: FOLDER})});
    try {
      await t.type(TEXT);
      await t.type(SECOND);
      await t.page.fill('#composer-input', 'my draft');
      // Declined: the agent ended, the host says the launch is gone (and shows the terminal).
      await t.page.click('#launch .yx-card.req.lc-ask button[data-opt="o1"]');
      await t.setLaunch(null);
      assert.deepEqual(await t.rows(), []);
      assert.equal(await t.input(), `${TEXT}\n${SECOND}\nmy draft`);
      assert.deepEqual([t.posts('draft').at(-1).key, t.posts('draft').at(-1).text], [PANE, `${TEXT}\n${SECOND}\nmy draft`]);
      // Started again in the pane: the placeholder, then the catalog's launch, ready. Nothing goes by itself.
      await t.setLaunch({id: '', agent: 'claude', state: 'starting'});
      await t.setLaunch(L('ready', {id: 'ln-2'}));
      assert.equal(t.posts('launchSend').length + t.posts('send').length, 0);
      assert.equal(await t.input(), `${TEXT}\n${SECOND}\nmy draft`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: another launch, the last one's end never said: it does not send what waited for the last one`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.type(TEXT);
      await t.setLaunch(L('ready', {id: 'ln-2'}));
      assert.equal(t.posts('launchSend').length, 0);
      assert.deepEqual(await t.rows(), []);
      assert.equal(await t.input(), TEXT, 'a draft again');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the host's placeholder: what waits for it goes with the launch the catalog then shows`, opts, async () => {
    const t = await setUp(engine, {launch: {id: '', agent: 'claude', state: 'starting'}});
    try {
      assert.equal(await t.text('#launch'), 'Starting Claude Code…');
      await t.type(TEXT);
      await t.setLaunch(L('starting'));
      assert.deepEqual(await t.rows(), ['waiting']);
      await t.setLaunch(L('ready'));
      assert.deepEqual(t.posts('launchSend').map(m => [m.launch_id, m.text]), [['ln-1', TEXT]]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a message on its way when its launch ends without a conversation: refused, it is a draft, not sent by the next launch`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.type(TEXT);
      await t.setLaunch(L('ready'));
      assert.deepEqual(await t.rows(), ['sending']);
      await t.setLaunch(null);
      await t.call('launchSendResult', {id: 'ls1', receipt: 'refused', reason: 'launch_ended'});
      assert.deepEqual(await t.rows(), []);
      assert.equal(await t.input(), TEXT);
      await t.setLaunch(L('ready', {id: 'ln-2'}));
      assert.deepEqual(t.posts('launchSend').map(m => m.launch_id), ['ln-1'], 'not sent again');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: bound before ready: the waiting messages go with prompt.submit, one at a time`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.type(TEXT);
      await t.type(SECOND);
      await t.bind();
      assert.equal(t.posts('send').length, 0, 'not before its composer can send');
      await t.composer(SEND);
      assert.deepEqual(t.posts('send').map(m => m.text), [TEXT]);
      await t.call('sendResult', {receipt: 'delivered'});
      assert.deepEqual(t.posts('send').map(m => m.text), [TEXT, SECOND]);
      await t.call('sendResult', {receipt: 'delivered'});
      assert.deepEqual(await t.rows(), []);
      assert.equal(t.posts('launchSend').length, 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: folder trust: the centred card, answered with launch.answer`, opts, async () => {
    const t = await setUp(engine, {launch: L('asking', {ask: FOLDER})});
    try {
      const card = '#launch .yx-card.req.lc-ask';
      assert.equal(await t.page.locator(card).count(), 1);
      assert.equal(await t.page.locator('#dock-activity .yx-card.req').count(), 0, 'not in the dock');
      assert.equal(await t.text(`${card} .yx-kicker`), 'Claude Code · Trust');
      assert.equal(await t.page.locator(`${card} .yx-kicker .lc-mk .mk`).count(), 1, "the agent's mark");
      assert.equal(await t.text(`${card} .yx-title`), 'Accessing workspace');
      assert.match(await t.text(`${card} .yx-cmd`), /src\/app/);
      assert.match(await t.text(card), /The agent will read, edit and run files in this folder\./);
      // The agent's options, in its order; the decline in the danger tone.
      const btns = await t.page.$$eval(`${card} .yx-actions button`, bs => bs.map(b => [b.innerText.trim(), b.classList.contains('danger'), b.classList.contains('primary')]));
      assert.deepEqual(btns, [['No, exit', true, false], ['Yes, I trust this folder', false, true]]);
      // A message typed meanwhile waits.
      await t.type(TEXT);
      assert.deepEqual(await t.rows(), ['waiting']);
      await t.page.click(`${card} button[data-opt="o2"]`);
      await t.frame();
      assert.deepEqual(t.posts('launchAnswer').map(m => [m.launch_id, m.request_id, m.option_id]), [['ln-1', 'rq_8f2a61', 'o2']]);
      assert.equal(t.posts('answer').length, 0);
      assert.match(await t.text(card), /Answering · Yes, I trust this folder…/);
      assert.equal(await t.page.locator(`${card} .yx-actions button:not([disabled])`).count(), 0, 'one answer at a time');
      await t.call('answerResult', {requestId: 'rq_8f2a61', optionId: 'o2', commandId: 'cmd-a', receipt: 'delivered'});
      assert.match(await t.text(card), /Yes, I trust this folder · sent, waiting for Claude Code…/);
      // Answered: starting again.
      await t.setLaunch(L('starting'));
      assert.equal(await t.page.locator(card).count(), 0);
      assert.equal(await t.text('#launch'), 'Starting Claude Code…');
      assert.equal(t.posts('launchSend').length, 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: YOLO confirmation: its kicker, the agent's options, decline ends the launch`, opts, async () => {
    const t = await setUp(engine, {launch: L('asking', {ask: YOLO})});
    try {
      const card = '#launch .yx-card.req.lc-ask';
      assert.equal(await t.text(`${card} .yx-kicker`), 'Claude Code · YOLO mode');
      assert.equal(await t.text(`${card} .yx-title`), 'Bypass Permissions mode');
      assert.match(await t.text(card), /will not ask before running commands/);
      const btns = await t.page.$$eval(`${card} .yx-actions button`, bs => bs.map(b => [b.innerText.trim(), b.classList.contains('danger')]));
      assert.deepEqual(btns, [['No, exit', true], ['Yes, I accept', false]]);
      await t.page.click(`${card} button[data-opt="o1"]`);
      assert.deepEqual(t.posts('launchAnswer').map(m => m.option_id), ['o1']);
      // The agent ended: no launch any more (the host shows the terminal).
      await t.setLaunch(null);
      assert.equal(await t.page.locator('#launch').isVisible(), false);
      assert.equal((await t.dbg()).launch, null);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: declined where the source added the decline: the message typed stays in the pane's draft`, opts, async () => {
    const t = await setUp(engine, {meta: CODEX, launch: {id: 'ln-2', agent: 'codex', state: 'asking', ask: CODEX_FOLDER}});
    try {
      const card = '#launch .yx-card.req.lc-ask';
      assert.equal(await t.text(`${card} .yx-kicker`), 'Codex · Trust');
      const btns = await t.page.$$eval(`${card} .yx-actions button`, bs => bs.map(b => [b.dataset.opt, b.classList.contains('danger')]));
      assert.deepEqual(btns, [['o1', false], ['exit', true]], 'the added decline last, in the danger tone');
      await t.type(TEXT);
      await t.page.click(`${card} button[data-opt="exit"]`);
      assert.deepEqual(t.posts('launchAnswer').map(m => [m.launch_id, m.option_id]), [['ln-2', 'exit']]);
      await t.setLaunch(null);
      assert.equal(await t.page.locator('#launch').isVisible(), false);
      assert.equal(t.posts('launchSend').length + t.posts('send').length, 0, 'nothing sent');
      assert.deepEqual([t.posts('draft').at(-1).key, t.posts('draft').at(-1).text], [PANE, TEXT]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: Codex folder trust: its Quit is the decline`, opts, async () => {
    const t = await setUp(engine, {meta: CODEX, launch: {id: 'ln-8', agent: 'codex', state: 'asking', ask: CODEX_QUIT}});
    try {
      const card = '#launch .yx-card.req.lc-ask';
      assert.equal(await t.text(`${card} .yx-kicker`), 'Codex · Trust');
      assert.equal(await t.text(`${card} .yx-title`), 'Folder access');
      assert.equal(await t.text(`${card} .yx-cmd`), '~/src/app', 'the folder, the home as ~');
      assert.match(await t.text(card), /Trust this folder\?/);
      const btns = await t.page.$$eval(`${card} .yx-actions button`, bs => bs.map(b => [b.innerText.trim(), b.classList.contains('primary'), b.classList.contains('danger')]));
      assert.deepEqual(btns, [['Trust and continue', true, false], ['Quit', false, true]]);
      assert.equal(await t.page.locator(`${card} .rq-open`).count(), 0);
      await t.type(TEXT);
      await t.page.click(`${card} button[data-opt="ctrl+c"]`);
      assert.deepEqual(t.posts('launchAnswer').map(m => [m.launch_id, m.request_id, m.option_id]), [['ln-8', 'rq_c41d08', 'ctrl+c']]);
      // Codex ended: the launch is gone; what waited is a draft again, nothing sent.
      await t.setLaunch(null);
      assert.equal(t.posts('launchSend').length + t.posts('send').length, 0);
      assert.equal(await t.input(), TEXT);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: hooks need review: the Review row, Trust all and continue primary, Continue without trusting quiet; each answered with launchAnswer`, opts, async () => {
    const t = await setUp(engine, {meta: CODEX, launch: {id: 'ln-7', agent: 'codex', state: 'asking', ask: HOOKS}});
    try {
      const card = '#launch .yx-card.req.lc-ask';
      const ask = n => t.setLaunch({id: 'ln-7', agent: 'codex', state: 'asking', ask: Object.assign({}, HOOKS, {id: `rq_5b0e2c${n}`})});
      assert.equal(await t.text(`${card} .yx-kicker`), 'Codex · Trust');
      assert.equal(await t.text(`${card} .yx-title`), 'Hooks need review');
      // The count and the risk note, each on its own line.
      assert.equal(await t.page.$eval(`${card} .rq-msg`, e => e.innerText.trim()), '3 hooks are new or changed.\nHooks can run outside the sandbox after you trust them.');
      // "Review hooks": a row of the card's list (its label, a chevron) after the message and before the buttons,
      // in neither the primary nor the danger tone.
      const rows = await t.page.$$eval(`${card} .rq-opens button.yx-choice.rq-open`, bs => bs.map(b => [b.querySelector('.lb').innerText.trim(), !!b.querySelector('.ki.g-right'), b.classList.contains('primary') || b.classList.contains('danger')]));
      assert.deepEqual(rows, [['Review hooks', true, false]]);
      const order = await t.page.$eval(card, c => { const r = s => c.querySelector(s).getBoundingClientRect(); return [r('.rq-msg').bottom <= r('.rq-open').top + 0.5, r('.rq-open').bottom <= r('.yx-actions').top + 0.5]; });
      assert.deepEqual(order, [true, true]);
      const btns = await t.page.$$eval(`${card} .yx-actions button`, bs => bs.map(b => [b.innerText.trim(), b.classList.contains('primary'), b.classList.contains('quiet')]));
      assert.deepEqual(btns, [['Trust all and continue', true, false], ["Continue without trusting (hooks won't run)", false, true]]);
      // The row clicked: launch.answer; it turns, nothing can be pressed until the answer's end.
      await t.page.click(`${card} .rq-open[data-opt="o1"]`);
      await t.frame();
      assert.match(await t.text(card), /Answering · Review hooks…/);
      assert.equal(await t.page.locator(`${card} .rq-open.busy[disabled] .yx-spin`).count(), 1);
      assert.equal(await t.page.locator(`${card} button:not([disabled])`).count(), 0, 'one answer at a time');
      // The keyboard (a new prompt each time): Enter on the row answers it; an arrow goes to the next control
      // without answering, and Enter there answers that one.
      await ask(1);
      await t.page.focus(`${card} .rq-open`);
      await t.page.keyboard.press('Enter');
      await t.frame();
      await ask(2);
      await t.page.focus(`${card} .rq-open`);
      await t.page.keyboard.press('ArrowDown');
      assert.equal(await t.page.evaluate(() => document.activeElement.dataset.opt), 'o2');
      assert.equal(t.posts('launchAnswer').length, 2, 'an arrow answers nothing');
      await t.page.keyboard.press('Enter');
      await t.frame();
      await ask(3);
      await t.page.click(`${card} button[data-opt="o3"]`);
      await t.frame();
      assert.deepEqual(t.posts('launchAnswer').map(m => [m.launch_id, m.request_id, m.option_id]),
        [['ln-7', 'rq_5b0e2c', 'o1'], ['ln-7', 'rq_5b0e2c1', 'o1'], ['ln-7', 'rq_5b0e2c2', 'o2'], ['ln-7', 'rq_5b0e2c3', 'o3']]);
      assert.equal(t.posts('answer').length, 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: before the first message a pending request is in the middle; the first item puts it in the dock`, opts, async () => {
    const t = await setUp(engine, {meta: CODEX, launch: null});
    try {
      // The conversation the agent started, nothing recorded yet, its hooks panel pending.
      await t.handOver();
      await t.state([HOOKS_LIST], PENDING);
      await t.composer(ASKING);
      const card = '#launch .yx-card.req.lc-ask[data-req="rq_91d0aa"]';
      assert.equal(await t.page.locator('#launch').isVisible(), true);
      assert.equal(await t.page.locator(card).count(), 1);
      assert.equal(await t.page.locator('#dock-activity .yx-card.req').count(), 0, 'none in the dock');
      assert.equal(await t.page.locator('#rows .empty').count(), 0, 'no empty row');
      assert.equal(await t.text(`${card} .yx-kicker`), 'Codex · Trust');
      assert.equal(await t.page.locator(`${card} .yx-kicker .lc-mk .mk`).count(), 1, "the agent's mark");
      assert.equal(await t.text(`${card} .yx-title`), 'Hooks');
      assert.equal(await t.page.$eval(`${card} .rq-msg`, e => e.innerText.trim()), 'Lifecycle hooks from config and enabled plugins.\n\n3 hooks need review before they can run.');
      const rows = await t.page.$$eval(`${card} .rq-open`, bs => bs.map(b => [b.dataset.opt, b.querySelector('.lb').innerText.trim(), b.querySelector('small') ? b.querySelector('small').innerText.trim() : null, !!b.querySelector('.ki.g-right')]));
      assert.deepEqual(rows, [['o6', 'SessionStart', 'When a new session starts', true], ['o8', 'UserPromptSubmit', 'When the user submits a prompt', true], ['more', 'Show more', null, true]]);
      const btns = await t.page.$$eval(`${card} .yx-actions button`, bs => bs.map(b => [b.innerText.trim(), b.classList.contains('primary'), b.classList.contains('quiet')]));
      assert.deepEqual(btns, [['Trust all', true, false], ['Close', false, true]]);
      // Keys: an arrow goes from row to row (nothing chosen), Enter answers the row with request.answer.
      await t.page.focus(`${card} [data-opt="o6"]`);
      await t.page.keyboard.press('ArrowDown');
      assert.equal(await t.page.evaluate(() => document.activeElement.dataset.opt), 'o8');
      assert.equal(t.posts('answer').length, 0);
      await t.page.keyboard.press('Enter');
      await t.frame();
      assert.deepEqual(t.posts('answer').map(m => [m.requestId, m.optionId]), [['rq_91d0aa', 'o8']]);
      assert.equal(t.posts('launchAnswer').length, 0);
      assert.match(await t.text(card), /Answering · UserPromptSubmit…/);
      // The panel's next view, one event's hooks, in the same place: the command, the file, the hook's lines.
      await t.state([HOOK_VIEW], PENDING);
      const view = '#launch .yx-card.req.lc-ask[data-req="rq_44c1e0"]';
      assert.equal(await t.text(`${view} .yx-title`), 'SessionStart hooks');
      assert.deepEqual(await t.page.$$eval(`${view} .yx-cmd`, es => es.map(e => e.innerText.trim())), ['/Users/example/bin/notify session-start', '~/.codex/hooks.json']);
      assert.match(await t.text(view), /1 hook needs review before it can run\. Event SessionStart Source User config Mode Sync Timeout 10s Trust New hook - review required/);
      assert.deepEqual(await t.page.$$eval(`${view} .yx-actions button`, bs => bs.map(b => [b.innerText.trim(), b.classList.contains('primary'), b.classList.contains('quiet')])),
        [['Trust', true, false], ['Back', false, true]]);
      assert.equal(await t.page.locator(`${view} .rq-open`).count(), 0);
      // No request left, nothing recorded: the empty conversation.
      await t.state([], OPEN);
      assert.equal(await t.page.locator('#launch').isVisible(), false);
      assert.match(await t.text('#rows .empty'), /No messages yet\./);
      // A request again: in the middle; with the first item, the usual layout (the card in the dock).
      await t.state([HOOK_VIEW], PENDING);
      assert.equal(await t.page.locator(view).count(), 1);
      await t.state([HOOK_VIEW], PENDING, longConversation(1));
      assert.equal(await t.page.locator('#launch').isVisible(), false);
      assert.equal(await t.page.locator('#dock-activity .yx-card.req[data-req="rq_44c1e0"]').count(), 1);
      assert.ok(await t.page.locator('#rows .row').count() > 0);
      assert.equal((await t.dbg()).launch, null);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: handed-over messages wait while a request is pending and go after`, opts, async () => {
    const t = await setUp(engine, {meta: CODEX, launch: {id: 'ln-7', agent: 'codex', state: 'asking', ask: HOOKS}});
    try {
      // The composer the host last set for this pane (a conversation it showed before) says Send; the launch's
      // own is used while the launch is shown.
      await t.composer(SEND);
      await t.type(TEXT);
      assert.deepEqual(await t.rows(), ['waiting']);
      await t.page.click('#launch .yx-card.req.lc-ask [data-opt="o1"]');
      // Review hooks: the agent starts its thread, the host shows that conversation (the hand-over) and its outbox
      // before its state has come: nothing goes on a composer that is not this conversation's.
      await t.handOver();
      await t.call('setOutbox', []);
      assert.equal(t.posts('send').length, 0, 'not before the conversation says it takes a message');
      // Its state: the hooks panel pending, prompt.submit unavailable for request_pending: it waits.
      await t.state([HOOKS_LIST], PENDING);
      await t.composer(ASKING);
      assert.equal(t.posts('send').length, 0, 'not while a request is pending');
      assert.deepEqual(await t.rows(), ['waiting']);
      assert.match(await t.text('#tray'), new RegExp(`Sends when ready ${TEXT}`));
      assert.equal(await t.page.locator('#launch .yx-card.req[data-req="rq_91d0aa"]').count(), 1, 'the panel in the middle');
      // Closed from the card: the request goes and prompt.submit is available: the message goes, once.
      await t.page.click('#launch .yx-card.req [data-opt="esc"]');
      assert.deepEqual(t.posts('answer').map(m => [m.requestId, m.optionId]), [['rq_91d0aa', 'esc']]);
      await t.state([], OPEN);
      await t.composer(SEND);
      assert.deepEqual(t.posts('send').map(m => m.text), [TEXT]);
      await t.call('sendResult', {receipt: 'delivered'});
      assert.deepEqual(await t.rows(), []);
      assert.deepEqual(t.posts('send').map(m => m.text), [TEXT], 'once');
      assert.equal(t.posts('launchSend').length, 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: an answer refused is said on the card, launch_ended in its own words`, opts, async () => {
    const t = await setUp(engine, {launch: L('asking', {ask: FOLDER})});
    try {
      const card = '#launch .yx-card.req.lc-ask';
      await t.page.click(`${card} button[data-opt="o2"]`);
      await t.call('answerResult', {requestId: 'rq_8f2a61', optionId: 'o2', receipt: 'refused', reason: 'option_gone', message: 'x'});
      assert.match(await t.text(card), /Not answered: that choice is no longer offered/);
      assert.equal(await t.page.locator(`${card} button[data-opt="o2"]:not([disabled])`).count(), 1, 'can be answered again');
      await t.page.click(`${card} button[data-opt="o2"]`);
      await t.call('answerResult', {requestId: 'rq_8f2a61', optionId: 'o2', receipt: 'refused', reason: 'launch_ended', message: 'x'});
      assert.match(await t.text(card), /Claude Code is no longer starting in this terminal/);
      assert.equal(t.posts('launchAnswer').length, 2);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a message refused: back into the composer with the reason; launch_ended: it waits, a later launch never sends it`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.type(TEXT);
      await t.type(SECOND);
      await t.setLaunch(L('ready'));
      await t.call('launchSendResult', {id: 'ls1', receipt: 'refused', reason: 'draft_present', message: 'x'});
      assert.deepEqual(await t.rows(), [], 'it and those after it are the user\'s again');
      assert.equal(await t.input(), `${TEXT}\n${SECOND}`);
      assert.match(await t.text('#composer-st'), /Not sent/);
      assert.match(await t.text('#composer-st'), /input box in the terminal has text you haven't sent/);
      assert.equal(t.posts('launchSend').length, 1);
      // Sent again by the user; refused launch_ended: it waits, not sent again for the same launch.
      await t.page.fill('#composer-input', '');
      await t.type(THIRD);
      assert.deepEqual(t.posts('launchSend').map(m => [m.text, m.id]), [[TEXT, 'ls1'], [THIRD, 'ls2']]);
      await t.call('launchSendResult', {id: 'ls2', receipt: 'refused', reason: 'launch_ended'});
      assert.deepEqual(await t.rows(), ['waiting']);
      await t.setLaunch(L('ready'));
      assert.equal(t.posts('launchSend').length, 2, 'the same launch: not again');
      // Another launch: a draft again, not sent by it.
      await t.setLaunch(L('ready', {id: 'ln-4'}));
      assert.deepEqual(t.posts('launchSend').map(m => m.text), [TEXT, THIRD]);
      assert.deepEqual(await t.rows(), []);
      assert.equal(await t.input(), THIRD);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a message whose outcome is unknown is never sent again; Unblock lets the gate go`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.type(TEXT);
      await t.type(SECOND);
      await t.setLaunch(L('ready'));
      await t.call('launchSendResult', {id: 'ls1', receipt: 'unknown', commandId: 'cmd-9'});
      assert.deepEqual(await t.rows(), ['unknown']);
      assert.equal(await t.text('#tray'), `Result unknown ${TEXT} Unblock`);
      assert.equal(await t.input(), SECOND, 'those after it are not sent by themselves');
      await t.setLaunch(L('ready'));
      assert.equal(t.posts('launchSend').length, 1);
      await t.page.click('#tray [data-act="launch-unblock"]');
      await t.frame();
      assert.deepEqual(t.posts('launchResolve').map(m => m.commandId), ['cmd-9']);
      assert.deepEqual(await t.rows(), []);
      assert.deepEqual(t.posts('launchSend').map(m => m.text), [TEXT], 'not resent');
      // A new message goes.
      await t.page.fill('#composer-input', '');
      await t.type(THIRD);
      assert.deepEqual(t.posts('launchSend').map(m => m.text), [TEXT, THIRD]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: needs the terminal: one sentence per reason, the screen's line, Open terminal; waiting messages back to the composer`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.type(TEXT);
      await t.type(SECOND);
      for (const [reason, words] of Object.entries(WORDS)) {
        await t.setLaunch(L('needs_terminal', {reason, detail: `screen line for ${reason}`}));
        const card = `#launch .yx-card.lc-term[data-reason="${reason}"]`;
        assert.equal(await t.page.locator(card).count(), 1, reason);
        assert.equal(await t.text(`${card} .yx-kicker`), 'Claude Code');
        assert.equal(await t.page.locator(`${card} .yx-kicker .yx-dot.bad`).count(), 1, 'the red dot');
        assert.equal(await t.text(`${card} .yx-title`), words);
        assert.equal(await t.text(`${card} .lc-detail`), `screen line for ${reason}`);
        assert.equal(await t.text(`${card} button`), 'Open terminal');
        assert.deepEqual((await t.dbg()).launch.view, 'terminal');
      }
      // The waiting messages are a draft again; sending waits for the terminal.
      assert.deepEqual(await t.rows(), []);
      assert.equal(await t.input(), `${TEXT}\n${SECOND}`);
      assert.equal(await t.page.locator('#composer-send').isDisabled(), true);
      await t.page.press('#composer-input', 'Enter');
      assert.equal(t.posts('launchSend').length + t.posts('send').length, 0);
      await t.page.click('#launch .yx-card.lc-term button');
      assert.equal(t.posts('openTerminal').length, 1);
      // No detail; a reason this page has no words for.
      await t.setLaunch(L('needs_terminal', {reason: 'brand_new_reason'}));
      assert.equal(await t.text('#launch .yx-card.lc-term .yx-title'), 'Claude Code needs you in the terminal');
      assert.equal(await t.page.locator('#launch .lc-detail').count(), 0);
      // Back to starting (fixed in the terminal): the composer takes messages again.
      await t.setLaunch(L('starting'));
      assert.equal(await t.page.locator('#composer-send').isDisabled(), false);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: signed out while starting: the sign-in card in the middle`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.type(TEXT);
      await t.setLaunch(L('needs_terminal', {reason: 'signed_out', detail: 'Select login method:'}));
      const card = '#launch .yx-card.auth';
      assert.equal(await t.page.locator(card).count(), 1);
      assert.equal(await t.page.locator('#dock-activity .yx-card.auth').count(), 0);
      const s = await t.text(card);
      assert.match(s, /Claude Code is signed out/);
      assert.match(s, /Claude Code needs you to sign in/);
      assert.match(s, /Select login method:/);
      assert.equal((await t.dbg()).launch.view, 'signin');
      assert.equal(await t.input(), TEXT, 'the waiting message is a draft again');
      await t.page.click(`${card} button`);
      assert.equal(t.posts('openTerminal').length, 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: view only: the ask readable without answers, no Open terminal, no composer`, opts, async () => {
    const t = await setUp(engine, {readOnly: true, launch: L('asking', {ask: FOLDER})});
    try {
      const card = '#launch .yx-card.ro.req.lc-ask';
      assert.equal(await t.page.locator(card).count(), 1);
      assert.equal(await t.page.locator(`${card} button`).count(), 0);
      assert.match(await t.text(card), /No, exit · Yes, I trust this folder/);
      assert.match(await t.text(card), /View only on this device/);
      assert.equal(await t.page.locator('#composer-input').count(), 0);
      assert.equal(await t.text('#composer-reason'), 'View only on this device');
      // The hook review: its "Review hooks" row as text, no control, no chevron.
      await t.setLaunch(L('asking', {ask: HOOKS}));
      assert.deepEqual(await t.page.$$eval(`${card} .rq-opens li`, ls => ls.map(l => l.innerText.trim())), ['Review hooks']);
      assert.equal(await t.page.locator(`${card} button, ${card} .ki.g-right`).count(), 0);
      assert.match(await t.text(card), /Trust all and continue · Continue without trusting \(hooks won't run\)/);
      await t.setLaunch(L('needs_terminal', {reason: 'command_not_found', detail: 'zsh: command not found: claude'}));
      assert.equal(await t.page.locator('#launch .yx-card.lc-term').count(), 1);
      assert.equal(await t.page.locator('#launch button').count(), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the iPhone's native box: a message waits the same way`, opts, async () => {
    const t = await setUp(engine, {native: true});
    try {
      const state = async () => { await t.frame(); return JSON.parse(t.posts('composerState').at(-1).json); };
      await t.page.evaluate(s => yahuiChat.composer.input(s), TEXT);
      const s = await state();
      assert.equal(s.mode, 'send');
      assert.equal(s.editable, true);
      assert.equal(s.send.enabled, true);
      await t.page.evaluate(() => yahuiChat.composer.send());
      await t.frame();
      assert.equal((await state()).text, '');
      assert.equal(await t.text('#tray'), `Sends when ready ${TEXT} Edit Dismiss`);
      await t.setLaunch(L('ready'));
      assert.deepEqual(t.posts('launchSend').map(m => m.text), [TEXT]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  for (const zoom of [0.85, 1, 1.5]) {
    test(`${engine} phone, zoom ${zoom}: 44 pt targets, nothing off screen`, opts, async () => {
      const t = await setUp(engine, {phone: true, zoom, launch: L('asking', {ask: FOLDER})});
      try {
        await t.type('A longer message that the phone has to cut short on one line.');
        const check = async (sel, n) => {
          const boxes = await t.page.evaluate(sel => [...document.querySelectorAll(sel)].map(b => ({t: b.textContent.trim(), h: b.offsetHeight, w: b.offsetWidth})), sel);
          assert.equal(boxes.length, n, JSON.stringify(boxes));
          for (const b of boxes) assert.ok(b.h >= 44 && b.w >= 44, JSON.stringify(b));
          const g = await t.page.evaluate(sel => {
            const pane = document.getElementById('pane').getBoundingClientRect();
            const els = [...document.querySelectorAll(`#launch .yx-card, #launch .yx-title, ${sel}`)];
            return {out: els.filter(e => { const r = e.getBoundingClientRect(); return r.left < pane.left - 1 || r.right > pane.right + 1 || r.width < 1; }).map(e => e.className || e.tagName),
              over: document.documentElement.scrollWidth - document.documentElement.clientWidth};
          }, sel);
          assert.deepEqual(g.out, [], JSON.stringify(g));
          assert.ok(g.over <= 1, `no sideways scroll ${JSON.stringify(g)}`);
        };
        // The ask's two options and the waiting message's Edit and Dismiss.
        await check('#launch .yx-card button, #tray .yx-qi.held button', 4);
        await t.setLaunch(L('needs_terminal', {reason: 'command_not_found', detail: 'zsh: command not found: claude --dangerously-skip-permissions --and-a-long-tail'}));
        await check('#launch .yx-card button', 1);
        // A hook view with the event's other hooks as rows: rows and buttons 44 pt, nothing off screen sideways, no
        // hover; taller than the pane, the card scrolls inside it to its last button.
        await t.setLaunch({id: 'ln-1', agent: 'codex', state: 'asking', ask: HOOK_VIEW_MANY});
        await check('#launch .yx-card button', 7);
        await t.page.hover('#launch .rq-open');
        assert.equal(await t.page.$eval('#launch .rq-open', b => getComputedStyle(b).backgroundColor), 'rgba(0, 0, 0, 0)', 'no hover on touch');
        const s = await t.page.evaluate(() => {
          const l = document.getElementById('launch');
          const tall = l.scrollHeight > l.clientHeight + 1;
          l.scrollTop = l.scrollHeight;
          const lr = l.getBoundingClientRect(), last = [...l.querySelectorAll('.yx-card button')].at(-1).getBoundingClientRect();
          return {tall, top: l.scrollTop, end: last.bottom <= lr.bottom + 1 && last.top >= lr.top - 1};
        });
        if (zoom === 1.5) assert.ok(s.tall, `taller than the pane ${JSON.stringify(s)}`);
        if (s.tall) assert.ok(s.top > 0, JSON.stringify(s));
        assert.ok(s.end, `the last button reached ${JSON.stringify(s)}`);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}
