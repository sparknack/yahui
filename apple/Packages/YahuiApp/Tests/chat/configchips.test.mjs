// node --test apple/Packages/YahuiApp/Tests/chat/configchips.test.mjs
// A setting chip after a pick (design, Config changes): pending shows the
// asked value with a spinner; failed returns to the observed value, outlined
// for settle-linger, with the reason in a line; not confirmed is quiet: "~"
// on the chip, when it was asked in the tooltip, until the agent shows the
// value. Built from `setting.set` receipts and results only. Confirmed: the
// chip shows the observed value at once. A model option's `efforts` narrows the
// effort menu (`[]`: no effort choice; absent: every effort), and a model change
// whose model does not take the current effort asks for the first effort it
// takes. `scope: default` says so in the menu. A picker that changed nothing
// (`reason`) rolls back with its words and Open terminal. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const commands = {
  agent: 'pi', table_version: '1',
  commands: [],
  settings: [
    {category: 'model', options: [{value: 'a', label: 'Model A'}, {value: 'b', label: 'Model B'}], switch: 'command', terminal_command: '/model'},
    {category: 'effort', options: [{value: 'low'}, {value: 'high'}], switch: 'command', terminal_command: '/thinking'},
  ],
};

// Model `a` takes low and high, `b` only medium and high, `c` no effort change, `d` not known.
const perModel = {
  agent: 'x', table_version: '1',
  commands: [],
  settings: [
    {category: 'model', options: [{value: 'a', label: 'Model A', efforts: ['low', 'high']}, {value: 'b', label: 'Model B', efforts: ['medium', 'high']},
      {value: 'c', label: 'Model C', efforts: []}, {value: 'd', label: 'Model D'}], switch: 'command'},
    {category: 'effort', options: [{value: 'low'}, {value: 'medium'}, {value: 'high'}], switch: 'command'},
  ],
};

async function setUp(engine, list = commands, model = 'a') {
  const t = await openPage({engine});
  const c = longConversation(3);
  c.info = {settings: [{category: 'model', value: model}, {category: 'effort', value: 'low'}]};
  c.capabilities = {available: ['prompt.submit', 'setting.set'], unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(cmds => { yahuiChat.setComposer({mode: 'send', canSend: true}); yahuiChat.commands(cmds); }, list);
  await t.frame();
  const chip = cat => t.page.evaluate(cat => { const b = document.querySelector(`#composer [data-chip="${cat}"]`); return {text: b.textContent, cls: b.className, title: b.title}; }, cat);
  const pick = async (cat, i) => {
    await t.page.click(`#composer [data-chip="${cat}"]`);
    await t.page.click(`#cmdmenu [data-setting]:nth-of-type(${i + 1})`);
    await t.frame();
  };
  const rows = async cat => {
    await t.page.click(`#composer [data-chip="${cat}"]`);
    await t.frame();
    const r = await t.page.evaluate(() => ({head: document.querySelector('#cmdmenu .chipm h6').textContent,
      values: [...document.querySelectorAll('#cmdmenu [data-setting]')].map(x => x.dataset.setting)}));
    await t.page.keyboard.press('Escape');
    await t.frame();
    return r;
  };
  const sets = () => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'setSetting').map(m => [m.category, m.value]);
  const result = async r => { await t.page.evaluate(r => yahuiChat.settingResult(r), r); await t.frame(); };
  return Object.assign(t, {chip, pick, rows, sets, result});
}

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: pending shows the asked value with a spinner; confirmed settles on it`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await t.pick('model', 1);
      let c = await t.chip('model');
      assert.equal(c.text, 'Model B', 'the asked value');
      assert.match(c.cls, /\bpend\b/);
      assert.match(c.title, /Asked for Model B · waiting for Codex to confirm/);
      await t.page.evaluate(() => yahuiChat.settingResult({category: 'model', value: 'b', receipt: 'delivered', result: {confirmed: true, observed: 'b', from: 'record'}}));
      await t.frame();
      // Confirmed: the observed value at once, before the agent's reading reaches the page.
      c = await t.chip('model');
      assert.equal(c.text, 'Model B', 'the observed value, not the old reading');
      assert.doesNotMatch(c.cls, /pend|fail|unk/);
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {settings: [{category: 'model', value: 'b'}, {category: 'effort', value: 'low'}]}}}));
      await t.frame();
      c = await t.chip('model');
      assert.equal(c.text, 'Model B');
      assert.doesNotMatch(c.cls, /pend|fail|unk/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: failed rolls the chip back to the observed value, outlined for a while, with the reason`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await t.pick('model', 1);
      await t.page.evaluate(() => yahuiChat.settingResult({category: 'model', value: 'b', receipt: 'refused', reason: 'setting_value_unknown'}));
      await t.frame();
      let c = await t.chip('model');
      assert.equal(c.text, 'Model A', 'back on the observed value');
      assert.match(c.cls, /\bfail\b/);
      assert.equal(c.title, 'Still on Model A');
      assert.match(await t.page.textContent('#cmdmenu'), /doesn't offer that value/);
      // After settle-linger the outline goes; the reason line stays until dismissed.
      await t.page.waitForFunction(() => !document.querySelector('#composer [data-chip="model"]').classList.contains('fail'), null, {timeout: 5000});
      c = await t.chip('model');
      assert.equal(c.text, 'Model A');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: not confirmed is a quiet "~" with a tooltip, until the agent shows the value`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await t.pick('effort', 1);
      await t.page.evaluate(() => yahuiChat.settingResult({category: 'effort', value: 'high', receipt: 'delivered', result: {confirmed: false, observed: 'low'}}));
      await t.frame();
      let c = await t.chip('effort');
      assert.equal(c.text, 'high');
      assert.match(c.cls, /\bunk\b/);
      assert.match(c.title, /^Asked \d\d:\d\d · Codex hasn't reported it yet · not confirmed$/);
      const mark = await t.page.evaluate(() => getComputedStyle(document.querySelector('#composer [data-chip="effort"]'), '::before').content);
      assert.equal(mark, '"~"');
      assert.equal(await t.page.locator('#cmdmenu .unkb.bad').count(), 0, 'no alert line: quiet');
      // An unknown receipt (could not confirm) reads the same.
      await t.pick('model', 1);
      await t.page.evaluate(() => yahuiChat.settingResult({category: 'model', value: 'b', receipt: 'unknown'}));
      await t.frame();
      assert.match((await t.chip('model')).cls, /\bunk\b/);
      // The agent's record shows the value: the mark goes.
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {settings: [{category: 'model', value: 'a'}, {category: 'effort', value: 'high'}]}}}));
      await t.frame();
      c = await t.chip('effort');
      assert.doesNotMatch(c.cls, /\bunk\b/);
      assert.equal(c.text, 'high');
      assert.match((await t.chip('model')).cls, /\bunk\b/, 'the model is still not confirmed');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the effort menu offers only the efforts of the model now; [] offers none; absent offers every one`, {skip: sk}, async () => {
    const t = await setUp(engine, perModel);
    try {
      assert.deepEqual((await t.rows('effort')).values, ['low', 'high'], 'model a');
      // While a model change runs, and once it is confirmed, the effort menu follows the asked model.
      await t.pick('model', 3);
      assert.deepEqual(t.sets(), [['model', 'd']]);
      await t.result({category: 'model', value: 'd', receipt: 'delivered', result: {confirmed: true, observed: 'd'}});
      assert.equal((await t.chip('model')).text, 'Model D');
      assert.deepEqual((await t.rows('effort')).values, ['low', 'medium', 'high'], 'efforts not known: all');
      // A model whose effort cannot be changed: the effort chip offers nothing and says why.
      await t.pick('model', 2);
      await t.result({category: 'model', value: 'c', receipt: 'delivered', result: {confirmed: true, observed: 'c'}});
      const e = await t.chip('effort');
      assert.match(e.cls, /\boff\b/);
      assert.equal(e.title, 'Not adjustable for this model');
      assert.equal(await t.page.locator('#composer [data-chip="effort"]').isDisabled(), true);
      assert.deepEqual(t.sets(), [['model', 'd'], ['model', 'c']], 'no effort asked for a model without one');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a model that does not take the current effort: the first effort it takes is asked once the model is applied`, {skip: sk}, async () => {
    const t = await setUp(engine, perModel);
    try {
      // a → b: low is not one of b's (medium, high): medium is asked after the model.
      await t.pick('model', 1);
      assert.deepEqual(t.sets(), [['model', 'b']], 'nothing more while the model is pending');
      await t.result({category: 'model', value: 'b', receipt: 'delivered', result: {confirmed: true, observed: 'b'}});
      assert.deepEqual(t.sets(), [['model', 'b'], ['effort', 'medium']]);
      const e = await t.chip('effort');
      assert.equal(e.text, 'medium');
      assert.match(e.cls, /\bpend\b/);
      await t.result({category: 'effort', value: 'medium', receipt: 'delivered', result: {confirmed: true, observed: 'medium'}});
      // The agent shows b with high; a takes high too, so a change back to a asks for no effort.
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {settings: [{category: 'model', value: 'b'}, {category: 'effort', value: 'high'}]}}}));
      await t.frame();
      await t.pick('model', 0);
      await t.result({category: 'model', value: 'a', receipt: 'delivered', result: {confirmed: false}});
      assert.deepEqual(t.sets(), [['model', 'b'], ['effort', 'medium'], ['model', 'a']], 'the current effort is kept when the model takes it');
      // A model change the picker did not make asks for no effort.
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {settings: [{category: 'model', value: 'a'}, {category: 'effort', value: 'low'}]}}}));
      await t.frame();
      await t.pick('model', 1);
      await t.result({category: 'model', value: 'b', receipt: 'delivered', result: {confirmed: false, reason: 'value_not_offered'}});
      assert.deepEqual(t.sets().slice(3), [['model', 'b']]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: scope default says in the menu that the choice also becomes the default; session or absent says nothing more`, {skip: sk}, async () => {
    for (const [scope, head, title] of [
      ['default', 'Model · also becomes the default for new sessions', 'Change the model · also becomes the default for new sessions'],
      ['session', 'Model for this session', 'Change the model for this session'],
      [undefined, 'Model for this session', 'Change the model for this session'],
    ]) {
      const list = {...commands, settings: [{...commands.settings[0], scope}, commands.settings[1]]};
      const t = await setUp(engine, list);
      try {
        assert.equal((await t.rows('model')).head, head, String(scope));
        assert.equal((await t.chip('model')).title, title, String(scope));
        assert.equal((await t.rows('effort')).head, 'Effort for this session', 'the effort choices have no scope');
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    }
  });

  for (const [reason, words] of [['value_not_offered', /picker doesn't offer that now · nothing was changed/], ['picker_unreadable', /Couldn't read .+'s picker · nothing was changed/]]) {
    test(`${engine}: a picker that changed nothing (${reason}) rolls the chip back with its words and Open terminal`, {skip: sk}, async () => {
      const t = await setUp(engine);
      try {
        await t.pick('model', 1);
        await t.result({category: 'model', value: 'b', receipt: 'delivered', result: {confirmed: false, observed: 'a', from: 'screen', reason}});
        const c = await t.chip('model');
        assert.equal(c.text, 'Model A', 'back on the observed value');
        assert.match(c.cls, /\bfail\b/);
        assert.doesNotMatch(c.cls, /\bunk\b/, 'not the quiet not-confirmed state');
        const note = await t.page.textContent('#cmdmenu .unkb.bad');
        assert.match(note, words);
        assert.equal(await t.page.locator('#cmdmenu .unkb.bad [data-act="open-terminal"]').count(), 1);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  // A model whose value is longer than the chip keeps its end, which tells it from the next one; a value that fits
  // shows whole. By the value's length and the room, for any agent.
  const LONG = ['provider/codex/gpt-6-luna-preview-2026', 'provider/codex/gpt-6-terra-preview-2026'];
  test(`${engine}: a model value longer than its chip keeps its end, cut at its start; one that fits shows whole`, {skip: sk}, async () => {
    const list = {agent: 'x', table_version: '1', commands: [],
      settings: [{category: 'model', options: [...LONG.map(value => ({value})), {value: 'Model A'}], switch: 'command'}, {category: 'effort', options: [{value: 'low'}], switch: 'command'}]};
    /** Whether the value's first and last characters are laid out inside the chip that clips it (measured with the
     *  ellipsis off: WebKit reports the characters under it where the ellipsis is). */
    const ends = () => t.page.evaluate(() => {
      const chip = document.querySelector('#composer [data-chip="model"]'), box = chip.getBoundingClientRect();
      const els = [chip, ...chip.querySelectorAll('*')];
      for (const el of els) el.style.textOverflow = 'clip';
      const w = document.createTreeWalker(chip, NodeFilter.SHOW_TEXT), tn = w.nextNode(), r = document.createRange();
      const at = i => { r.setStart(tn, i); r.setEnd(tn, i + 1); const b = r.getBoundingClientRect(); return b.left >= box.left - 0.5 && b.right <= box.right + 0.5; };
      const e = {text: tn.data, first: at(0), last: at(tn.length - 1), w: box.width};
      for (const el of els) el.style.textOverflow = '';
      return e;
    });
    let t;
    for (const v of LONG) {
      t = await setUp(engine, list, v);
      try {
        const e = await ends();
        assert.equal(e.text, v);
        assert.deepEqual([e.first, e.last], [false, true], `${v}: its start cut, its end shown: ${JSON.stringify(e)}`);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    }
    t = await setUp(engine, list, 'Model A');
    try {
      const e = await ends();
      assert.deepEqual([e.first, e.last], [true, true], `whole: ${JSON.stringify(e)}`);
    } finally { await t.browser.close(); }
  });

  // While this page's change of the model or the effort holds the terminal (input_busy), the line above the box says
  // that change; another device's send holding it is still "Sending the previous message…".
  test(`${engine}: a change of the model or the effort on its way: the line says the change, not a message on its way`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      const hints = () => t.page.evaluate(() => [...document.querySelectorAll('#tray .tb.hint')].map(e => (e.querySelector(':scope > b, :scope > span:not(.ki):not(.sp)') || {}).textContent || ''));
      const gate = r => t.page.evaluate(r => {
        yahuiChat.apply({header: {capabilities: r ? {available: [], unavailable: {'prompt.submit': r, 'setting.set': r}, gate_command: 'cmd-1'} : {available: ['prompt.submit', 'setting.set'], unavailable: {}}}});
        yahuiChat.setComposer(r ? {mode: 'send', canSend: false, sendReason: r} : {mode: 'send', canSend: true});
      }, r).then(() => t.frame());
      for (const [cat, i, value, words] of [['model', 1, 'b', 'Changing the model…'], ['effort', 1, 'high', 'Changing the effort…']]) {
        await t.pick(cat, i);
        await gate('input_busy');
        assert.deepEqual(await hints(), [words], cat);
        await t.result({category: cat, value, receipt: 'delivered', result: {confirmed: true, observed: value, from: 'record'}});
        await gate(null);
        assert.deepEqual(await hints(), [], `${cat}: done, the line goes`);
      }
      await gate('input_busy');
      assert.deepEqual(await hints(), ['Sending the previous message…'], "another device's send");
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
