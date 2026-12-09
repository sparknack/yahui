// node --test apple/Packages/YahuiApp/Tests/chat/verifycheck.test.mjs
// "Check session" on the session warning (`agent.verify_session`, 03.03 §7.3, §9): drawn by the capability only,
// never by the agent's name. Listed in `available`: on, and a click posts `verifySession` once; it reads
// "Checking…" and stays off until the host answers (`verifyResult`). Listed in `unavailable`: shown, off, its
// reason as the title. Not listed: no button. Verified: the button is back and the warning goes with the
// capabilities that follow; verified into another conversation: still checking until the page is reset for it.
// Not verified: the reason in words on the warning (panel_not_seen, session_unreadable, no_match). Refused before
// anything was typed: the reason on the warning, the outbox entry let go (no second "Not delivered" line). The
// native box gets the button as the hint's act `verify-session`.
// The protocol's fixtures (core/yahui-protocol/tests/fixtures/agent/intents.json). Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const F = JSON.parse(readFileSync(resolve(here, '../../../../../core/yahui-protocol/tests/fixtures/agent/intents.json'), 'utf8'));
const CAPS = F.capabilities_session_check;
const UNCLEAR = {mode: 'send', canSend: false, sendReason: 'session_unclear', canStop: false, stopReason: 'not_working'};
const CLEAR = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
const META = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''};
const WORDS = {
  panel_not_seen: "Codex didn't show which session it's in. Look at the terminal: the command may be in its input box",
  session_unreadable: "Yahui couldn't read the session on Codex's panel. A wider pane may help",
  no_match: "Codex named a session this terminal doesn't hold",
};
/** What the host sends back for a command record of the fixtures (SentRecord: a failed record is refused with its
 *  `error.details.reason`; a submitted one is delivered with its result). `conversationId`: the page's. */
function answer(rec, conversationId = 'conv-s') {
  return rec.state === 'failed'
    ? {commandId: rec.id, receipt: 'refused', reason: rec.error.details.reason, message: rec.error.message, result: null, conversationId}
    : {commandId: rec.id, receipt: 'delivered', reason: null, message: null, result: rec.result, conversationId};
}

async function setUp(engine, {caps = CAPS, agentName = 'Codex', native = false} = {}) {
  const t = await openPage(native ? {engine, width: 390, height: 700, touch: engine === 'chromium'} : {engine, width: 900, height: 700});
  if (native) {
    await t.page.evaluate(() => new Promise(r => {
      document.getElementById('pane').classList.add('v-body', 'phone');
      document.documentElement.dataset.platform = 'phone';
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
    }));
  }
  const c = longConversation(2);
  c.agentName = agentName;
  c.live = {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks: []};
  c.capabilities = caps;
  await load(t.page, c);
  if (native) await t.page.evaluate(m => yahuiChat.setMeta(m), Object.assign({nativeComposer: true}, META, {agentName}));
  await t.page.evaluate(c => yahuiChat.setComposer(c), UNCLEAR);
  await t.frame();
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  /** The button on the warning: {label, disabled, busy, title}, or null. */
  const button = () => t.page.evaluate(() => {
    const b = document.querySelector('#tray .tb.hint [data-act="verify-session"]');
    return b ? {label: b.textContent.trim(), disabled: b.disabled, busy: b.getAttribute('aria-busy') === 'true', title: b.title} : null;
  });
  const note = () => t.page.evaluate(() => { const n = document.querySelector('#tray .tb.hint .vnote'); return n ? n.textContent : null; });
  const warning = () => t.page.evaluate(() => { const w = document.querySelector('#tray .tb.hint'); return w ? w.textContent : null; });
  const result = async r => { await t.page.evaluate(r => yahuiChat.verifyResult(r), r); await t.frame(); };
  const caps2 = async (caps, composer) => {
    await t.page.evaluate(([caps, composer]) => { yahuiChat.apply({header: {capabilities: caps}}); yahuiChat.setComposer(composer); }, [caps, composer]);
    await t.frame();
  };
  const set = async o => { await t.page.evaluate(o => yahuiChat.setOutbox(o), o); await t.frame(); };
  const state = async () => { await t.frame(); const all = posts('composerState'); assert.ok(all.length, 'the page posted its state'); return JSON.parse(all.at(-1).json); };
  return Object.assign(t, {posts, button, note, warning, result, caps: caps2, set, state});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: offered by the capability: a click asks once and reads Checking… until the answer`, opts, async () => {
    const t = await setUp(engine);
    try {
      assert.deepEqual(await t.button(), {label: 'Check session', disabled: false, busy: false, title: 'Ask Codex which session takes input, and follow it here'});
      assert.match(await t.warning(), /another session open/);
      await t.page.locator('#tray [data-act="verify-session"]').click();
      await t.frame();
      assert.equal(t.posts('verifySession').length, 1);
      const b = await t.button();
      assert.equal(b.label, 'Checking…');
      assert.ok(b.disabled && b.busy);
      // Clicked again while it runs: nothing more is asked.
      await t.page.evaluate(() => document.querySelector('#tray [data-act="verify-session"]').click());
      assert.equal(t.posts('verifySession').length, 1);
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: never by the agent's name: absent without the capability, present with it for any agent`, opts, async () => {
    const t = await setUp(engine, {caps: {available: [], unavailable: {'prompt.submit': 'session_unclear'}}});
    try {
      assert.match(await t.warning(), /another session open/, 'the warning is there');
      assert.equal(await t.button(), null, 'no capability, no button');
      await t.caps({available: ['agent.verify_session'], unavailable: {'prompt.submit': 'session_moved'}}, Object.assign({}, UNCLEAR, {sendReason: 'session_moved'}));
      assert.equal((await t.button()).label, 'Check session', 'on the moved warning too');
    } finally {
      await t.browser.close();
    }
    const c = await setUp(engine, {agentName: 'Claude'});
    try {
      assert.equal((await c.button()).disabled, false, 'whatever the agent');
      assert.deepEqual(c.errors, []);
    } finally {
      await c.browser.close();
    }
  });

  test(`${engine}: in unavailable: shown, off, its reason as the title; a click asks nothing`, opts, async () => {
    const t = await setUp(engine, {caps: {available: [], unavailable: {'prompt.submit': 'session_unclear', 'agent.verify_session': 'draft_present'}}});
    try {
      assert.deepEqual(await t.button(), {label: 'Check session', disabled: true, busy: false, title: "Codex's input box in the terminal has text you haven't sent"});
      await t.page.evaluate(() => document.querySelector('#tray [data-act="verify-session"]').click());
      assert.equal(t.posts('verifySession').length, 0);
      // Available again: on.
      await t.caps(CAPS, UNCLEAR);
      assert.equal((await t.button()).disabled, false);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: verified: the button is back, and the warning goes with the capabilities that follow`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.locator('#tray [data-act="verify-session"]').click();
      // The fixture's verified result names conv-r: the page's own conversation here.
      await t.result(answer(F.verify_verified, 'conv-r'));
      assert.deepEqual(await t.button(), {label: 'Check session', disabled: false, busy: false, title: 'Ask Codex which session takes input, and follow it here'});
      assert.equal(await t.note(), null);
      await t.caps({available: ['prompt.submit'], unavailable: {}}, CLEAR);
      assert.equal(await t.warning(), null, 'the session is clear: no warning, no button');
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: verified into another conversation: still checking until the page is reset for it`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.locator('#tray [data-act="verify-session"]').click();
      await t.result(answer(F.verify_verified, 'conv-s'));
      const b = await t.button();
      assert.ok(b.busy && b.disabled && b.label === 'Checking…', 'the pane moves to conv-r by its chat binding');
      // The host resets the page for the conversation the terminal is bound to now.
      await t.page.evaluate(() => yahuiChat.reset({draftKey: 'm|conv-r'}));
      await t.page.evaluate(c => yahuiChat.apply({header: {capabilities: c}}), CAPS);
      await t.page.evaluate(c => yahuiChat.setComposer(c), UNCLEAR);
      await t.frame();
      assert.equal((await t.button()).busy, false, 'nothing of the check is left');
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: not verified: each reason in words on the warning; the button is back`, opts, async () => {
    const t = await setUp(engine);
    try {
      // The fixture's no_match, then the other two reasons in its shape.
      const results = {
        no_match: F.verify_no_match,
        panel_not_seen: Object.assign({}, F.verify_no_match, {id: 'cmd-verify-4', result: {outcome: 'not_verified', reason: 'panel_not_seen'}}),
        session_unreadable: Object.assign({}, F.verify_no_match, {id: 'cmd-verify-5', result: {outcome: 'not_verified', reason: 'session_unreadable'}}),
      };
      for (const [reason, rec] of Object.entries(results)) {
        await t.page.locator('#tray [data-act="verify-session"]').click();
        await t.result(answer(rec));
        assert.equal(await t.note(), WORDS[reason], reason);
        assert.equal((await t.button()).disabled, false, reason);
      }
      // The session clear: the note goes with the button.
      await t.caps({available: ['prompt.submit'], unavailable: {}}, CLEAR);
      await t.caps(CAPS, UNCLEAR);
      assert.equal(await t.note(), null);
      assert.equal(t.posts('verifySession').length, 3);
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: refused before anything was typed: the reason on the warning, its entry let go`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.locator('#tray [data-act="verify-session"]').click();
      const rec = F.verify_refused_draft;
      await t.set([{commandId: rec.id, kind: rec.kind, receipt: 'refused', reason: rec.error.details.reason, message: rec.error.message, resolved: false, unseen: false}]);
      await t.result(answer(rec));
      assert.equal(await t.note(), "Codex's input box in the terminal has text you haven't sent");
      assert.deepEqual(t.posts('dismiss').map(m => m.commandId), [rec.id]);
      assert.equal(await t.page.locator('#tray .unkb').count(), 0, 'no second "Not delivered" line');
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: a check whose answer came back pending: its final record settles it from the outbox`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.locator('#tray [data-act="verify-session"]').click();
      await t.set([{commandId: 'cmd-verify-1', kind: 'agent.verify_session', receipt: 'pending', resolved: false, unseen: false}]);
      await t.result({commandId: 'cmd-verify-1', receipt: 'pending', reason: null, message: null, result: null, conversationId: 'conv-s'});
      assert.equal((await t.button()).busy, true);
      // Its record final (submitted): it leaves the outbox; the capabilities say the rest.
      await t.set([]);
      assert.equal((await t.button()).busy, false);
      // Unknown (a key's delivery cut): the tray's line says it, with the check's name.
      await t.page.locator('#tray [data-act="verify-session"]').click();
      await t.result({commandId: 'cmd-verify-6', receipt: 'pending', reason: null, message: null, result: null, conversationId: 'conv-s'});
      await t.set([{commandId: 'cmd-verify-6', kind: 'agent.verify_session', receipt: 'unknown', resolved: false, unseen: false}]);
      assert.equal((await t.button()).busy, false);
      assert.match(await t.page.$eval('#tray', e => e.textContent), /Result unknown.*Check session/);
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: the native box: the hint's act verify-session, by the capability`, opts, async () => {
    const t = await setUp(engine, {native: true});
    try {
      let s = await t.state();
      assert.deepEqual(s.hint.acts.map(a => [a.act, a.label]), [['verify-session', 'Check session'], ['open-terminal', 'Open terminal']]);
      await t.page.evaluate(() => yahuiChat.composer.act('verify-session'));
      await t.frame();
      assert.equal(t.posts('verifySession').length, 1);
      s = await t.state();
      assert.equal(s.hint.acts[0].label, 'Checking…');
      await t.result(answer(F.verify_no_match));
      s = await t.state();
      assert.equal(s.hint.note, WORDS.no_match);
      // Off (in unavailable): not offered to the box.
      await t.caps({available: [], unavailable: {'prompt.submit': 'session_unclear', 'agent.verify_session': 'menu_open'}}, UNCLEAR);
      s = await t.state();
      assert.ok(!s.hint.acts.some(a => a.act === 'verify-session'));
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });
}
