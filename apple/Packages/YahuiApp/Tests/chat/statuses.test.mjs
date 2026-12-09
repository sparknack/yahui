// node --test apple/Packages/YahuiApp/Tests/chat/statuses.test.mjs
// Status marks in the chat (design: tool-kinds "Status vocabulary", Work
// fold, Thinking, Hooks, Background tasks, Subagents, Send and stop), in the
// page (headless Chromium) on a conversation with every state
// (states.fixture.mjs):
// - every animation the stylesheets name exists (design.css once shipped
//   without its @keyframes, so no spinner turned), and in-progress marks
//   really move; under Reduce Motion (only then) they stand still;
// - each state's mark and colour: the spinner in the agent's colour, the
//   dashed ring while preparing, the amber ? while a request waits, the
//   words in their tones; a fold's head shows its disclosure while a row
//   under it spins (one spinner per running turn).
import test from 'node:test';
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {dirname, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {openPage, load, skip} from './pagekit.mjs';
import {statesConversation, TOOL_STATES} from './states.fixture.mjs';

const here = dirname(fileURLToPath(import.meta.url));

test('the generated tokens.css is current (Scripts/chat_assets.py --check)', () => {
  execFileSync('python3', [resolve(here, '../../Scripts/chat_assets.py'), '--check'], {stdio: 'pipe'});
});

async function setUp(provider = 'claude', media) {
  const t = await openPage({width: 900, height: 1400, media});
  const c = statesConversation();
  c.provider = provider; c.agentName = provider;
  await load(t.page, c);
  await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, canStop: true}));
  await t.frame();
  // Open the fold that holds a tool in every state.
  await t.page.evaluate(() => { const k = JSON.parse(yahuiChat.rowKeys('fold')).find(k => k.includes('tool-preparing')); yahuiChat.act('fold', k); });
  await t.frame();
  return t;
}

const token = (page, name) => page.evaluate(n => {
  const el = document.createElement('i'); el.style.color = `var(${n})`; document.body.appendChild(el);
  const c = getComputedStyle(el).color; el.remove(); return c;
}, name);

test('every animation named in the stylesheets has its keyframes', {skip}, async () => {
  const t = await openPage();
  try {
    const r = await t.page.evaluate(() => {
      const names = new Set(), frames = new Set();
      const walk = rules => { for (const x of rules) {
        if (x.type === CSSRule.KEYFRAMES_RULE) frames.add(x.name);
        else if (x.cssRules) walk(x.cssRules);
        if (x.style) for (const p of ['animation-name']) { const v = x.style.getPropertyValue(p); if (v) v.split(',').map(s => s.trim()).filter(s => s && s !== 'none').forEach(n => names.add(n)); }
      } };
      for (const ss of document.styleSheets) walk(ss.cssRules);
      return {names: [...names], frames: [...frames]};
    });
    assert.ok(r.names.includes('yx-spin'), 'the spinner animation is used');
    const missing = r.names.filter(n => !r.frames.includes(n));
    assert.deepEqual(missing, [], 'animations without @keyframes');
  } finally { await t.browser.close(); }
});

test('in-progress marks move: tool, fold, thinking, hook, background strip, waiting dots', {skip}, async () => {
  const t = await setUp();
  const {page} = t;
  try {
    // The fold head's spinner (only when no row under it spins) is the rows' .wk .spin: the rows cover it.
    const sel = ['.wk-r.run .lead .spin', '.wk-r.p .lead .spin', '.yx-think-row .yx-spin', '.yx-notice .yx-spin', '#dock-activity .tb .yx-spin'];
    const state = () => page.evaluate(sel => sel.map(s => {
      const el = document.querySelector(s);
      if (!el) return {s, missing: true};
      const a = el.getAnimations();
      return {s, running: a.length > 0 && a.every(x => x.playState === 'running'), transform: getComputedStyle(el).transform};
    }), sel);
    const a = await state();
    for (const x of a) { assert.ok(!x.missing, `${x.s} drawn`); assert.ok(x.running, `${x.s} animates`); }
    await page.waitForTimeout(170);
    const b = await state();
    for (let i = 0; i < a.length; i++) assert.notEqual(a[i].transform, b[i].transform, `${a[i].s} turns`);
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

test('under Reduce Motion (only when the system asks) nothing moves', {skip}, async () => {
  const t = await setUp('claude', {reducedMotion: 'reduce'});
  try {
    const n = await t.page.evaluate(() => document.getAnimations().filter(a => a.playState === 'running').length);
    assert.equal(n, 0);
    assert.equal(JSON.parse(await t.page.evaluate(() => yahuiChat.debug())).reduceMotion, true);
  } finally { await t.browser.close(); }
});

for (const [provider, agentToken] of [['claude', '--agent-claude'], ['codex', '--agent-openai'], ['pi', '--agent-pi'], ['opencode', '--agent-generic']]) {
  test(`marks and colours per state (${provider})`, {skip}, async () => {
    const t = await setUp(provider);
    const {page} = t;
    try {
      const agent = await token(page, agentToken);
      const rows = await page.evaluate(states => states.map(s => {
        const row = document.querySelector(`.wk-r[data-target="tool-${s}"]`);
        const lead = row.querySelector('.lead > *');
        const end = row.querySelector('.end .w');
        const cs = lead ? getComputedStyle(lead) : null;
        return {s, lead: lead ? lead.className : null, topColor: cs && cs.borderTopColor, style: cs && cs.borderTopStyle, word: end ? end.textContent : '', wordColor: end ? getComputedStyle(end).color : null};
      }), TOOL_STATES);
      const by = Object.fromEntries(rows.map(r => [r.s, r]));
      const [danger, attention, success, secondary] = await Promise.all(['--danger', '--attention', '--success', '--secondary'].map(n => token(page, n)));
      // In progress: the spinner in the agent's colour; preparing: the dashed ring in it.
      assert.equal(by.running.lead, 'spin');
      assert.equal(by.running.topColor, agent, 'running: the agent colour');
      assert.equal(by.preparing.lead, 'spin prep');
      assert.equal(by.preparing.style, 'dashed', 'preparing: a dashed ring');
      assert.equal(by.preparing.topColor, agent);
      // Ended: the disclosure, with the word in its tone.
      for (const s of ['succeeded', 'failed', 'rejected', 'interrupted', 'cancelled', 'unknown']) assert.equal(by[s].lead, 'dis', `${s}: disclosure`);
      assert.equal(by.failed.wordColor, danger, 'Failed in danger');
      assert.equal(by.rejected.wordColor, attention, 'Rejected by you in attention');
      assert.equal(by.unknown.wordColor, attention, 'Result unknown in attention');
      assert.equal(by.preparing.wordColor, attention, 'Preparing… in attention');
      assert.equal(by.interrupted.wordColor, secondary, 'Interrupted grey');
      assert.equal(by.cancelled.wordColor, secondary, 'Cancelled grey');
      // A request waits on a running tool: the amber ? (in the collapsed fold: the current tool's).
      const ask = await page.evaluate(() => { const x = document.querySelector('.st-ic.st-ask'); return x && getComputedStyle(x).backgroundColor; });
      assert.ok(ask === null || ask === attention, 'needs approval: amber');
      // The open running fold shows its disclosure (its rows spin); the collapsed one too, its running live row spins.
      const heads = await page.evaluate(() => [...document.querySelectorAll('.wk.live > .wk-h .lead > *')].map(x => x.className));
      assert.ok(heads.includes('dis open'), `open running fold: disclosure (${heads})`);
      assert.ok(heads.includes('dis') && !heads.includes('spin'), `collapsed running fold with a spinning live row: disclosure, no second spinner (${heads})`);
      // Thinking, hooks, the background strip and the waiting dots: agent colour.
      const spins = await page.evaluate(() => ['.yx-think-row .yx-spin', '.yx-notice .yx-spin', '#dock-activity .tb .yx-spin'].map(s => getComputedStyle(document.querySelector(s)).borderTopColor));
      for (const c of spins) assert.equal(c, agent);
      // Finished task notices: green ✓, red ✕.
      const ic = await page.evaluate(() => ['.st-ic.st-ok', '.st-ic.st-fail'].map(s => getComputedStyle(document.querySelector(s)).backgroundColor));
      assert.deepEqual(ic, [success, danger]);
      // A failed hook in danger.
      const hook = await page.evaluate(() => { const n = [...document.querySelectorAll('.yx-notice')].find(x => /check failed/.test(x.textContent)); return getComputedStyle(n).color; });
      assert.equal(hook, danger);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
