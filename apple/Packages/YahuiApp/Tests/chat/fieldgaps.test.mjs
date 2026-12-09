// node --test apple/Packages/YahuiApp/Tests/chat/fieldgaps.test.mjs
// Four fields the page now draws (protocol/agent-field-claims.json, gaps
// closed): `activity.label` (the working row says the source's words, one
// line, else its own); `assistant_message.author` (a sub-agent's message
// shows its name, not as the main agent's); `info.context.window_estimated`
// (the context ring says the window is approximate, "~");
// `question.allows_text` (false: no "Other" typed in the terminal).
// Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
let p = 0;
const at = (turn, x) => Object.assign({position: String(++p * 256), revision: '1', turn_id: turn, created_at: '2026-01-01T10:00:00Z'}, x);

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: the working row says the source's label, one line, else its own words`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      p = 0;
      const items = [at('T1', {id: 'u1', kind: 'user_message', blocks: text('Test it')}),
        at('T1', {id: 'c1', kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'k', locations: [], display: {type: 'shell', command: 'ls', exit_code: 0}})];
      const conv = (state, label) => ({items: state === 'ended' ? items : [items[0], Object.assign({}, items[0], {id: 'm1', kind: 'assistant_message', phase: 'commentary', position: '9000', blocks: text('Running the tests.')})], turns: [{id: 'T1', position: '1', revision: '1', state, outcome: state === 'ended' ? 'completed' : null, started_at: '2026-01-01T10:00:00Z'}],
        live: {activity: Object.assign({state: 'working', since: '2026-01-01T10:00:01Z'}, label ? {label} : {})}});
      const row = () => t.page.evaluate(() => { const s = document.querySelector('.row[data-key^="working:"] .still'); return s && {text: s.textContent, title: s.title}; });
      await load(t.page, conv('ended', 'Bash go test ./...\nsecond line'));
      await t.frame();
      assert.deepEqual(await row(), {text: 'Bash go test ./...', title: 'Bash go test ./...'}, 'the first line of the label');
      await load(t.page, conv('ended', null));
      await t.frame();
      assert.equal((await row()).text, 'Working…', 'no label: as before');
      await load(t.page, conv('running', 'Bash make'));
      await t.frame();
      assert.equal((await row()).text, 'Bash make', 'a running turn too');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a sub-agent's message shows the sub-agent, not the main agent`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      p = 0;
      await load(t.page, {items: [at('T1', {id: 'u1', kind: 'user_message', blocks: text('Look around')}),
        at('T1', {id: 's1', kind: 'assistant_message', phase: 'commentary', author: {task_id: 'tk1', name: 'Explore gateway reader', agent_type: 'Explore'}, blocks: text('Found the reader.')}),
        at('T1', {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Done.')})],
        turns: [{id: 'T1', position: '1', revision: '1', state: 'running', started_at: '2026-01-01T10:00:00Z'}]});
      await t.frame();
      const sub = await t.page.evaluate(() => { const r = document.querySelector('.row[data-key="s1"]'); return {by: r.querySelector('.ans-by') && r.querySelector('.ans-by').textContent.replace(/\s+/g, ' ').trim(), label: r.querySelector('[data-item="s1"]').getAttribute('aria-label')}; });
      assert.match(sub.by || '', /^Explore gateway reader\s*· Explore\s*· subagent$/, JSON.stringify(sub));
      assert.equal(sub.label, 'Explore gateway reader');
      const main = await t.page.evaluate(() => { const r = document.querySelector('.row[data-key="a1"]'); return {by: !!r.querySelector('.ans-by'), label: r.querySelector('[data-item="a1"]').getAttribute('aria-label')}; });
      assert.deepEqual(main, {by: false, label: 'Codex'});
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the context ring marks an estimated window as approximate`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      p = 0;
      const c = {items: [at('T1', {id: 'u1', kind: 'user_message', blocks: text('Hi')})], turns: [{id: 'T1', position: '1', revision: '1', state: 'ended', outcome: 'completed'}]};
      await load(t.page, Object.assign({info: {context: {used_tokens: 50000, window_tokens: 200000}}}, c));
      await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, canStop: false}));
      await t.frame();
      const ring = () => t.page.evaluate(() => { const r = document.querySelector('#composer .mc-ctx'); return {hidden: r.hidden, title: r.title, label: r.getAttribute('aria-label')}; });
      // The words are its label and its own tooltip's (contextring.test.mjs); no system tooltip.
      assert.deepEqual(await ring(), {hidden: false, title: '', label: 'Context 50k / 200k · 25%'});
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {context: {used_tokens: 50000, window_tokens: 200000, window_estimated: true}}}}));
      await t.frame();
      const r = await ring();
      assert.equal(r.label, 'Context 50k / ~200k · ~25% · window estimated');
      assert.equal(r.title, '');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a question without free text offers no "Other" typed in the terminal`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      const q = allows => ({
        id: 'rq_q', kind: 'question', title: 'Question',
        options: [{id: 'o1', label: 'Red', kind: 'submit'}, {id: 'o2', label: 'Green', kind: 'submit'}, {id: 'o3', label: 'Other', kind: 'submit', takes_text: true}],
        questions: [{id: 'q1', text: 'Which color?', options: [{id: 'o1', label: 'Red'}, {id: 'o2', label: 'Green'}, {id: 'o3', label: 'Other'}], multi_select: false, allows_text: allows}],
      });
      const live = r => ({activity: {state: 'idle'}, requests: [r], queue: [], schedules: [], settings: [], tasks: []});
      const caps = {available: ['request.answer'], unavailable: {'prompt.submit': 'request_pending'}};
      const choices = () => t.page.$$eval('#dock-activity .yx-choice', cs => cs.map(c => c.textContent.trim()));
      await load(t.page, {items: [], turns: [], live: live(q(true)), capabilities: caps});
      await t.frame();
      assert.deepEqual(await choices(), ['Red', 'Green', 'Other · type it in the terminal'], 'allows_text: as today');
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(q(false)));
      await t.frame();
      assert.deepEqual(await choices(), ['Red', 'Green']);
      assert.equal(await t.page.locator('#dock-activity [data-opt="o3"]').count(), 0, 'no "Other" anywhere on the card');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
