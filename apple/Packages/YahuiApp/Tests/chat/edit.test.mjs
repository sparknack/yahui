// node --test apple/Packages/YahuiApp/Tests/chat/edit.test.mjs
// "Edit" on a held message (`agent.edit_queued`): beside "Send now", icon +
// label, 44 pt on the phone. It asks the host to take the message back
// (the agent's own gesture; the host answers with takenBack); the texts
// the agent gave back fill the composer: alone when it is empty, above the
// draft (a newline between) when there is one; focus and the caret at the
// end. The terminal's box holding a draft: the button shows, off, with
// "The terminal's input box has a draft". A prompt never typed into the
// terminal ("Not delivered", under the message in the transcript) has a local Edit.
// From the Edit click until the texts are in the composer, the held messages
// are never drawn in the transcript, though the agent's queue stops showing
// them before the outbox lets them go.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: true, stopReason: null};
const TEXT = 'Please also list the largest file.';
const OTHER = 'Then summarise the result in one line.';
const live = queue => ({activity: {state: 'working'}, requests: [], queue, schedules: [], settings: [], tasks: []});
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'delivered', resolved: false, unseen: false}, x);
const CAPS = {available: ['prompt.submit', 'agent.interrupt', 'agent.steer', 'agent.edit_queued'], unavailable: {}};

async function setUp(engine, {phone = false, caps = CAPS} = {}) {
  const t = await openPage(phone ? {engine, width: 390, height: 800, touch: true} : {engine, width: 900, height: 800});
  if (phone) {
    await t.page.evaluate(() => new Promise(r => {
      document.getElementById('pane').classList.add('v-body', 'phone');
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
    }));
  }
  const c = longConversation(2);
  c.agentName = 'Antigravity CLI';
  c.live = live([{id: 'screen:0', text: {text: TEXT}, delivery: 'queued'}]);
  c.capabilities = caps;
  await load(t.page, c);
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  const tray = () => t.page.$eval('#tray', e => e.innerText.replace(/\s+/g, ' ').trim());
  const set = async o => { await t.page.evaluate(o => yahuiChat.setOutbox(o), o); await t.frame(); };
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  const composer = () => t.page.$eval('#composer-input', ta => ({value: ta.value, focused: document.activeElement === ta, start: ta.selectionStart, end: ta.selectionEnd, disabled: ta.disabled}));
  const takenBack = async r => { await t.page.evaluate(r => yahuiChat.takenBack(r), r); await t.frame(); };
  return Object.assign(t, {tray, set, posts, composer, takenBack});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: Edit beside Send now; taken back into an empty composer`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.set([entry({queue: 'queued'})]);
      assert.match(await t.tray(), /^Queued .*largest file\. Edit Send now$/);
      const b = t.page.locator('#tray .yx-edit');
      assert.equal(await b.locator('.ki.k-edit').count(), 1, 'icon + label');
      await b.click();
      assert.deepEqual(t.posts('editQueued').map(m => [m.commandId, m.text]), [['c1', TEXT]]);
      // The agent gave it back; the host took the entry off the outbox.
      await t.set([]);
      await t.takenBack({texts: [TEXT]});
      const c = await t.composer();
      assert.equal(c.value, TEXT);
      assert.ok(c.focused, 'focus in the composer');
      assert.equal(c.start, TEXT.length);
      assert.equal(c.end, TEXT.length);
      assert.equal(c.disabled, false);
      assert.equal(t.posts('draft').at(-1).text, TEXT);
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: taken back above a draft, in the agent's order`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.fill('#composer-input', 'my draft');
      await t.set([entry({queue: 'queued'}), entry({commandId: 'c2', text: OTHER, queue: 'queued'})]);
      await t.page.locator('#tray .yx-edit').nth(1).click();
      assert.deepEqual(t.posts('editQueued').map(m => m.commandId), ['c2']);
      // The agent gives back both (agy, Claude Code: every held message).
      await t.takenBack({texts: [TEXT, OTHER]});
      const c = await t.composer();
      const want = `${TEXT}\n${OTHER}\nmy draft`;
      assert.equal(c.value, want);
      assert.ok(c.focused);
      assert.equal(c.start, want.length);
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: the terminal's box has a draft: Edit shows, off, and says why`, opts, async () => {
    const caps = {available: ['agent.interrupt'], unavailable: {'prompt.submit': 'draft_present', 'agent.steer': 'draft_present', 'agent.edit_queued': 'draft_present'}};
    const t = await setUp(engine, {caps});
    try {
      await t.set([entry({queue: 'queued'})]);
      const b = t.page.locator('#tray .yx-edit');
      assert.equal(await b.count(), 1);
      assert.equal(await b.isDisabled(), true);
      assert.equal(await b.getAttribute('title'), "The terminal's input box has a draft");
      await b.click({force: true});
      assert.equal(t.posts('editQueued').length, 0);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: no take-back gesture, no Edit; a message held from the terminal has one`, opts, async () => {
    const none = await setUp(engine, {caps: {available: ['prompt.submit', 'agent.interrupt', 'agent.steer'], unavailable: {}}});
    try {
      await none.set([entry({queue: 'queued'})]);
      assert.equal(await none.page.locator('.yx-edit').count(), 0);
    } finally {
      await none.browser.close();
    }
    const t = await setUp(engine);
    try {
      // Typed in the terminal (not Yahui's): the dock row has Edit, by its text.
      await t.set([]);
      await t.page.click('#dock-activity .yx-edit');
      assert.deepEqual(t.posts('editQueued').map(m => [m.commandId, m.text]), [[null, TEXT]]);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: a prompt never typed into the terminal: Edit is local`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.set([entry({receipt: 'refused', reason: 'menu_open', message: 'x'})]);
      await t.page.click('#rows .row[data-key="sent:c1"] .unkb [data-act="edit-local"]');
      assert.deepEqual(t.posts('editQueued').map(m => [m.commandId, m.text, m.local]), [['c1', TEXT, true]]);
    } finally {
      await t.browser.close();
    }
  });

  // An agent that gives back every held message (Claude Code); its queue empties before the outbox lets them go.
  const twoHeld = async t => {
    await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}),
      live([{id: 'screen:0', text: {text: TEXT}, delivery: 'queued'}, {id: 'screen:1', text: {text: OTHER}, delivery: 'queued'}]));
    // Held by the agent's queue only (no `queue` on the entries): paired by their texts.
    await t.set([entry({}), entry({commandId: 'c2', text: OTHER})]);
    assert.match(await t.tray(), /Queued .*largest file\..*Queued .*one line\./);
    // Every user message the transcript draws for these sends, at any change.
    await t.page.evaluate(() => {
      window.__sent = [];
      const rows = document.querySelector('#rows');
      new MutationObserver(() => { for (const r of rows.querySelectorAll('.row[data-key^="sent:"]')) window.__sent.push(r.dataset.key); })
        .observe(rows, {childList: true, subtree: true, characterData: true, attributes: true});
    });
  };
  const emptied = async t => { await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live([])); await t.frame(); };

  test(`${engine}: Edit on a held message: it never shows in the transcript on its way back into the composer`, opts, async () => {
    const t = await setUp(engine);
    try {
      await twoHeld(t);
      await t.page.locator('#tray .yx-edit').first().click();
      assert.deepEqual(t.posts('editQueued').map(m => m.commandId), ['c1']);
      // The agent's queue is empty while the outbox still has both; then the host lets them go and answers.
      await emptied(t);
      await t.set([entry({}), entry({commandId: 'c2', text: OTHER})]);
      await t.set([]);
      await t.takenBack({texts: [TEXT, OTHER]});
      await t.page.waitForTimeout(100);
      await t.frame();
      assert.deepEqual(await t.page.evaluate(() => window.__sent), [], 'no user message drawn for them');
      assert.equal(await t.page.locator('#rows .row[data-key^="sent:"]').count(), 0);
      assert.equal((await t.composer()).value, `${TEXT}\n${OTHER}`);
      assert.equal(await t.tray(), '');
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: Edit refused: the held messages stay held where they were`, opts, async () => {
    const t = await setUp(engine);
    try {
      await twoHeld(t);
      await t.page.locator('#tray .yx-edit').first().click();
      await t.takenBack({receipt: 'refused', reason: 'draft_present', message: 'x'});
      assert.match(await t.tray(), /Queued .*largest file\..*Queued .*one line\./);
      assert.deepEqual(await t.page.evaluate(() => window.__sent), []);
      assert.equal((await t.composer()).value, '');
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: phone: Edit is 44 pt`, opts, async () => {
    const t = await setUp(engine, {phone: true});
    try {
      await t.set([entry({queue: 'queued'})]);
      const b = await t.page.locator('#tray .yx-edit').boundingBox();
      assert.ok(b && b.height >= 44 && b.width >= 44, JSON.stringify(b));
      const s = await t.page.locator('#tray .yx-steer:not(.yx-edit)').boundingBox();
      assert.ok(s && Math.abs(s.y - b.y) < 2, 'on one row with Send now');
    } finally {
      await t.browser.close();
    }
  });
}
