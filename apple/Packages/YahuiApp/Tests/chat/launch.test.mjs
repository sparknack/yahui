// node --test apple/Packages/YahuiApp/Tests/chat/launch.test.mjs
// Starting an agent in a terminal (03.03 §2.2; protocol/agent-launch.md): the page draws `Terminal.launch`
// (yahuiChat.setLaunch) in place of a conversation. starting and ready: the agent's mark and "Starting
// <agent>…"; a message sent waits ("Sends when ready") and goes by itself, one at a time: with launchSend
// while the launch is ready, with send (prompt.submit) once the conversation the agent started is shown.
// asking: the ask as a request card in the middle (kicker words per kind, paths and message, the agent's
// options in its order, decline in the danger tone), answered with launchAnswer. needs_terminal: one
// sentence per reason, the screen's line, Open terminal (signed_out: the sign-in card); the waiting
// messages go back into the composer. Ended without a conversation, or replaced by another launch: the
// waiting messages are a draft again, never sent by a later launch. A send whose outcome is unknown is never
// sent again.
// Constructed protocol data only.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, longConversation, skip, skipWebKit} from './pagekit.mjs';

const META = {agentName: 'Claude Code', agentKind: 'claude', provider: 'claude', machine: 'machine-a', home: '/Users/example', markHtml: '<span class="mk"></span>'};
const CODEX = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'machine-a', home: '/Users/example', markHtml: '<span class="mk"></span>'};
const PANE = 'machine-a/pane-3', CONV = 'machine-a/conv-1';
const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
const L = (state, extra) => Object.assign({id: 'ln-1', agent: 'claude', state}, extra || {});
// As the source gives them (core/yahui-protocol/tests/fixtures/agent/launch.json).
const FOLDER = {
  id: 'rq_8f2a61', kind: 'folder_trust', title: 'Accessing workspace',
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
  id: 'rq_c41d07', kind: 'folder_trust', title: 'Folder access', subject: {paths: ['/Users/example/src/app']},
  options: [{id: 'o1', label: 'Trust and continue', kind: 'allow_always'}, {id: 'exit', label: 'No, exit', kind: 'decline'}],
};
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
      document.getElementById('pane').classList.add('v-body', 'phone');
      document.documentElement.dataset.platform = 'phone';
      document.documentElement.style.zoom = String(z);
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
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
  Object.assign(t, {posts, text, setLaunch, call, type, rows, input, bind, composer});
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
      assert.equal(await t.text(`${card} .yx-kicker`), 'Claude Code · Folder trust');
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
      assert.equal(await t.text(`${card} .yx-kicker`), 'Codex · Folder trust');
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
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}
