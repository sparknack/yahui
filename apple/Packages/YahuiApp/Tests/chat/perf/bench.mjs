// The chat page's benchmark: the page driven the way the host drives it (ChatWebView.swift: reset,
// apply with a JSON header and items, setComposer, setDraft; clicks and keys as the user gives them),
// with constructed data (data.mjs), in Chromium and in WebKit.
//
//   PLAYWRIGHT_BROWSERS_PATH=… NODE_PATH=… node apple/Packages/YahuiApp/Tests/chat/perf/bench.mjs \
//     [--engine chromium|webkit|both] [--runs 5] [--only name,name] [--out file.json] [--page DIR] [--profile DIR]
//
// What is measured, per scenario (median and p95 over the runs or updates):
//  busy    main-thread time the operation costs until the page is quiet again (script, style,
//          layout and the rest of the frames it causes). Chromium: CDP Performance metrics
//          (TaskDuration; `script` and `style+layout` from ScriptDuration, RecalcStyleDuration +
//          LayoutDuration). WebKit (no protocol access): a MessageChannel ping loop runs during the
//          operation and every gap longer than 1 ms is counted as the page being busy.
//  long    frames longer than 50 ms while it ran (the page's own frame monitor), and the longest.
//  nodes   DOM elements in the document afterwards.
import {createRequire} from 'node:module';
import {cpSync, mkdirSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
// --page DIR: another copy of the page (e.g. the baseline's, from `git archive`), else this tree's.
const pageArg = process.argv.indexOf('--page');
const pageDir = pageArg > 0 ? resolve(process.argv[pageArg + 1]) : resolve(here, '../../../Sources/ChatHost/Resources/Chat');
// A copy whose CSP also allows eval, for the harness's in-page driver (the host's calls come as JS
// text; WebKit keeps a <meta> CSP even with bypassCSP). Nothing else in the page differs. The copy
// is the fixed /tmp/yahui-chat-bench, made fresh and removed by that literal path.
rmSync('/tmp/yahui-chat-bench', {recursive: true, force: true});
mkdirSync('/tmp/yahui-chat-bench');
const copyDir = '/tmp/yahui-chat-bench';
cpSync(pageDir, copyDir, {recursive: true});
writeFileSync(resolve(copyDir, 'index.html'), readFileSync(resolve(copyDir, 'index.html'), 'utf8').replace("script-src 'self'", "script-src 'self' 'unsafe-eval'"));
process.on('exit', () => rmSync('/tmp/yahui-chat-bench', {recursive: true, force: true}));
const pagePath = resolve(copyDir, 'index.html');
let playwright = null;
for (const m of ['playwright', '/opt/node-tools/node_modules/playwright', '/opt/node22/lib/node_modules/playwright']) {
  try { playwright = require(m); break; } catch { /* next */ }
}
const chrome = process.env.CHROME || '/usr/bin/google-chrome';

const args = process.argv.slice(2);
const opt = (k, d) => { const i = args.indexOf('--' + k); return i >= 0 ? args[i + 1] : d; };
const ENGINES = (opt('engine', 'both') === 'both' ? ['chromium', 'webkit'] : [opt('engine')]);
const RUNS = +opt('runs', 5);
const ONLY = opt('only', '') ? opt('only').split(',') : null;
const OUT = opt('out', null);
// --profile DIR (Chromium): a CPU profile of every measured operation, and its top functions by self time.
const PROFILE = opt('profile', null);
let current = '', profiled = 0;

// data.mjs as a classic script (window.__data), for generating the data inside the page.
const dataSrc = '(function(){' + readFileSync(resolve(here, 'data.mjs'), 'utf8').replace(/^export /gm, '') +
  ';window.__data={conversation,header,applyJS,applyBatches,markdown,diffText,META,ITEMS_PER_TURN};})();';

// In-page helpers: the host's calls (eval of the JS it sends), settling, the WebKit busy meter.
const helperSrc = `(function(){
  const raf = () => new Promise(r => requestAnimationFrame(() => r()));
  window.__host = s => (0, eval)(s);
  window.__settle = async (frames = 4) => { for (let i = 0; i < frames; i++) await raf(); await new Promise(r => setTimeout(r, 30)); await raf(); };
  window.__nodes = () => document.getElementsByTagName('*').length;
  window.__ping = {
    start() {
      const ch = new MessageChannel(); let last = performance.now(), busy = 0, on = true;
      ch.port1.onmessage = () => { const now = performance.now(), g = now - last; if (g > 1) busy += g; last = now; if (on) ch.port2.postMessage(0); };
      this.stop = () => { on = false; const now = performance.now(), g = now - last; if (g > 1) busy += g; ch.port1.onmessage = null; return busy; };
      ch.port2.postMessage(0);
    },
  };
})();`;

async function openPage(browser, engine, {width = 900, height = 800} = {}) {
  const context = await browser.newContext({viewport: {width, height}});
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', e => errors.push(String(e)));
  // The host's message handler: in-page, so a `loadEarlier` can be answered without a round trip.
  await page.addInitScript(() => {
    window.__posted = [];
    window.webkit = {messageHandlers: {yahui: {postMessage: m => { window.__posted.push(m); if (window.__onPost) window.__onPost(m); }}}};
  });
  await page.goto(pathToFileURL(pagePath).href);
  await page.evaluate(src => (0, eval)(src), dataSrc + helperSrc);
  await page.evaluate(() => yahuiChat.setMeta(__data.META));
  let cdp = null;
  if (engine === 'chromium') { cdp = await context.newCDPSession(page); await cdp.send('Performance.enable'); }
  return {context, page, cdp, errors};
}

async function metrics(t) {
  const m = {};
  for (const x of (await t.cdp.send('Performance.getMetrics')).metrics) m[x.name] = x.value;
  return m;
}

/** Runs `fn` (async, in node) and returns {busy, script, layout} in ms, the page quiet before and after. */
async function measure(t, fn, settleFrames = 4) {
  await t.page.evaluate(() => __settle());
  if (t.cdp) {
    if (PROFILE) { await t.cdp.send('Profiler.enable'); await t.cdp.send('Profiler.setSamplingInterval', {interval: 100}); await t.cdp.send('Profiler.start'); }
    const a = await metrics(t);
    await fn();
    await t.page.evaluate(f => __settle(f), settleFrames);
    const b = await metrics(t);
    if (PROFILE) saveProfile((await t.cdp.send('Profiler.stop')).profile);
    const d = k => (b[k] - a[k]) * 1000;
    return {busy: d('TaskDuration'), script: d('ScriptDuration'), layout: d('LayoutDuration') + d('RecalcStyleDuration')};
  }
  await t.page.evaluate(() => __ping.start());
  await fn();
  await t.page.evaluate(f => __settle(f), settleFrames);
  return {busy: await t.page.evaluate(() => __ping.stop())};
}

function saveProfile(p) {
  const file = resolve(PROFILE, `${current}-${++profiled}.cpuprofile`);
  writeFileSync(file, JSON.stringify(p));
  const self = new Map(), byId = new Map(p.nodes.map(n => [n.id, n]));
  const dt = p.timeDeltas || [];
  (p.samples || []).forEach((id, i) => { const n = byId.get(id), f = n.callFrame; const k = `${f.functionName || '(anon)'} ${(f.url || '').split('/').pop()}:${f.lineNumber + 1}`; self.set(k, (self.get(k) || 0) + (dt[i] || 0) / 1000); });
  const top = [...self].sort((a, b) => b[1] - a[1]).slice(0, 14).map(([k, v]) => `    ${v.toFixed(1).padStart(8)} ms  ${k}`).join('\n');
  console.log(`  profile ${file}\n${top}`);
}

const q = (a, p) => { const s = [...a].sort((x, y) => x - y); return s.length ? s[Math.min(s.length - 1, Math.floor(p * (s.length - 1) + 0.5))] : NaN; };
const r1 = x => Math.round(x * 10) / 10;
function summary(samples, extra) {
  const out = {n: samples.length};
  for (const k of ['busy', 'script', 'layout']) {
    const v = samples.map(s => s[k]).filter(x => x != null);
    if (v.length) { out[k] = r1(q(v, 0.5)); out[k + 'P95'] = r1(q(v, 0.95)); }
  }
  return Object.assign(out, extra || {});
}

// ---------------------------------------------------------------- scenarios

/** Loads a conversation the host's way: reset, then the batches (each its own task). */
async function loadConv(page, n, o = {}) {
  await page.evaluate(({n, o}) => {
    const c = __data.conversation(n, o);
    window.__conv = c;
    window.__batches = __data.applyBatches(__data.header(c, o.header), c.items);
  }, {n, o});
  await page.evaluate(async () => {
    yahuiChat.reset({});
    for (const b of window.__batches) { await new Promise(r => setTimeout(r, 0)); __host(b); }
  });
}

const scenarios = {};

/** What measuring itself costs (a quiet page, nothing done): subtract it from small numbers. */
scenarios['idle'] = async (browser, engine) => {
  const t = await openPage(browser, engine);
  await loadConv(t.page, 200);
  const samples = [];
  for (let i = 0; i < RUNS; i++) samples.push(await measure(t, async () => {}));
  await t.context.close();
  return summary(samples);
};

/** The engine parsing what the host sends (`s` = an apply call), without the page's own work: the
 * same literal with `yahuiChat.apply` replaced by nothing. Host side: the format and size of the push. */
async function hostParse(page, expr) {
  return page.evaluate(expr => {
    const src = eval(expr).map(s => s.replace(/^yahuiChat\.apply\(/, 'void ('));
    const ms = [];
    // A new source each time: the engine caches what eval compiled for the same text.
    for (let k = 0; k < 5; k++) { const t0 = performance.now(); for (const s of src) (0, eval)(s + '/*' + Math.random() + '*/'); ms.push(performance.now() - t0); }
    ms.sort((a, b) => a - b);
    return Math.round(ms[2] * 10) / 10;
  }, expr);
}

for (const n of [200, 2000, 20000]) {
  scenarios['first-paint-' + n] = async (browser, engine) => {
    const samples = [];
    let nodes = 0, rows = 0, parse = 0, renders = 0, drawn = 0;
    for (let i = 0; i < RUNS; i++) {
      const t = await openPage(browser, engine);
      await t.page.evaluate(n => { const c = __data.conversation(n); window.__batches = __data.applyBatches(__data.header(c), c.items); }, n);
      samples.push(await measure(t, () => t.page.evaluate(async () => {
        yahuiChat.reset({});
        for (const b of window.__batches) { await new Promise(r => setTimeout(r, 0)); __host(b); }
      })));
      nodes = await t.page.evaluate(() => __nodes());
      const dbg = JSON.parse(await t.page.evaluate(() => yahuiChat.debug()));
      rows = dbg.rows; renders = dbg.stats.renders; drawn = dbg.stats.work ? dbg.stats.work.drawn : null;
      if (i === 0) parse = await hostParse(t.page, 'window.__batches');
      await t.context.close();
    }
    return summary(samples, {hostParse: parse, nodes, rows, renders, drawn});
  };
}

/** One streaming answer at the end of a long conversation: 30 updates a second for 3 s. */
for (const n of [2000, 20000]) {
  scenarios['stream-' + n] = async (browser, engine) => {
    const t = await openPage(browser, engine);
    await loadConv(t.page, n, {running: true, header: {live: {activity: {state: 'working'}, requests: [], queue: [], tasks: []}}});
    await t.page.evaluate(() => __settle(6));
    const samples = [];
    let mon = null, sync = [];
    for (let run = 0; run < Math.max(1, Math.round(RUNS / 2)); run++) {
      await t.page.evaluate(run => {
        const c = window.__conv, last = c.items[c.items.length - 1];
        const text = __data.markdown(999, 6000);
        const head = __data.header(c, {live: {activity: {state: 'working'}, requests: [], queue: [], tasks: []}});
        window.__updates = [];
        for (let k = 0; k < 90; k++) {
          const it = Object.assign({}, last, {revision: String(2 + run * 100 + k), blocks: [{type: 'text', body: {text: text.slice(0, 200 + (run * 90 + k) * 40)}}]});
          window.__updates.push(__data.applyJS(head, [it]));
        }
      }, run);
      await t.page.evaluate(() => __settle(6));
      await t.page.evaluate(() => yahuiChat.monitor(true));
      const s = await measure(t, () => t.page.evaluate(() => new Promise(done => {
        const ms = [];
        let k = 0;
        const id = setInterval(() => {
          const t0 = performance.now();
          __host(window.__updates[k++]);
          ms.push(performance.now() - t0);
          if (k >= window.__updates.length) { clearInterval(id); window.__sync = ms; done(); }
        }, 1000 / 30);
      })));
      mon = JSON.parse(await t.page.evaluate(() => yahuiChat.monitor(false)));
      sync = sync.concat(await t.page.evaluate(() => window.__sync));
      samples.push({busy: s.busy / 90, script: s.script != null ? s.script / 90 : null, layout: s.layout != null ? s.layout / 90 : null});
    }
    const nodes = await t.page.evaluate(() => __nodes());
    const parse = await hostParse(t.page, '[window.__updates[0]]');
    await t.context.close();
    return summary(samples, {hostParse: parse, applySync: r1(q(sync, 0.5)), applySyncP95: r1(q(sync, 0.95)), longFrames: mon.longFrames, frames: mon.frames, maxFrameMs: r1(mon.maxFrameMs), nodes, unit: 'per update'});
  };
}

/** The live state alone changes (activity label, queue, plan), as the host sends it: the whole header. */
scenarios['live-20000'] = async (browser, engine) => {
  const t = await openPage(browser, engine);
  await loadConv(t.page, 20000, {header: {live: {activity: {state: 'working'}, requests: [], queue: [], tasks: []}}});
  await t.page.evaluate(() => __settle(6));
  const samples = [];
  for (let k = 0; k < RUNS * 4; k++) {
    await t.page.evaluate(k => {
      const live = {activity: {state: 'working', label: 'Bash cargo test ' + k}, requests: [], queue: k % 2 ? [{text: {text: 'next prompt ' + k}, delivery: 'queued'}] : [], tasks: [],
        plan: {kind: 'plan', entries: [{content: 'one', status: 'completed'}, {content: 'two', status: k % 3 ? 'in_progress' : 'pending'}, {content: 'three', status: 'pending'}]}};
      window.__u = __data.applyJS(__data.header(window.__conv, {live}), []);
    }, k);
    samples.push(await measure(t, () => t.page.evaluate(() => { __host(window.__u); })));
  }
  const nodes = await t.page.evaluate(() => __nodes());
  const parse = await hostParse(t.page, '[window.__u]');
  await t.context.close();
  return summary(samples, {hostParse: parse, nodes, unit: 'per update'});
};

/** A work fold with 500 tool calls (the last turn), opened and closed by a click. */
scenarios['fold-500'] = async (browser, engine) => {
  const t = await openPage(browser, engine);
  await t.page.evaluate(() => {
    const a = __data.conversation(2000), b = __data.conversation(504, {first: 1000, tools: 500});
    const c = {items: a.items.concat(b.items), turns: a.turns.concat(b.turns)};
    window.__conv = c;
    yahuiChat.reset({});
    for (const s of __data.applyBatches(__data.header(c), c.items)) __host(s);
  });
  await t.page.evaluate(() => __settle(6));
  const open = [], close = [];
  let nodesOpen = 0;
  const click = () => t.page.evaluate(() => document.querySelector('.row[data-key="fold:r1000"] .wk-h').click());
  for (let i = 0; i < RUNS; i++) {
    open.push(await measure(t, click));
    nodesOpen = await t.page.evaluate(() => __nodes());
    close.push(await measure(t, click));
  }
  const nodes = await t.page.evaluate(() => __nodes());
  await t.context.close();
  return {open: summary(open, {nodes: nodesOpen}), close: summary(close, {nodes})};
};

/** Scrolling up through the history by 300 px a frame (wheel) for 300 frames from 350 items at the bottom,
 * older pages (about 1,000 items each) loaded on the way. */
const STEPS = 300;
scenarios['scroll-history'] = async (browser, engine) => {
  const samples = [];
  let mon = null, pages = 0, nodes = 0;
  for (let i = 0; i < Math.max(1, Math.round(RUNS / 2)); i++) {
    const t = await openPage(browser, engine);
    await t.page.evaluate(() => {
      const first = 3000;
      const c = __data.conversation(350, {first});
      window.__oldest = first; window.__all = c;
      yahuiChat.reset({});
      for (const s of __data.applyBatches(__data.header(c, {has_more: true}), c.items)) __host(s);
      // The host answers loadEarlier with the page before (Chat.swift: a refresh with the new items and the whole header).
      window.__pages = 0;
      window.__onPost = m => {
        if (m.type !== 'loadEarlier') return;
        setTimeout(() => {
          const turns = 143, first = window.__oldest - turns;
          const older = __data.conversation(turns * __data.ITEMS_PER_TURN, {first});
          window.__oldest = first; window.__pages++;
          window.__all = {items: older.items.concat(window.__all.items), turns: older.turns.concat(window.__all.turns)};
          __host(__data.applyJS(__data.header(window.__all, {has_more: first > 0}), older.items));
        }, 30);
      };
    });
    await t.page.evaluate(() => __settle(6));
    await t.page.evaluate(() => yahuiChat.monitor(true));
    await t.page.mouse.move(450, 300);
    samples.push(await measure(t, async () => {
      for (let k = 0; k < STEPS; k++) { await t.page.mouse.wheel(0, -300); await t.page.evaluate(() => new Promise(r => requestAnimationFrame(r))); }
    }));
    mon = JSON.parse(await t.page.evaluate(() => yahuiChat.monitor(false)));
    pages = await t.page.evaluate(() => window.__pages);
    nodes = await t.page.evaluate(() => __nodes());
    await t.context.close();
  }
  return summary(samples.map(s => ({busy: s.busy / STEPS, script: s.script != null ? s.script / STEPS : null, layout: s.layout != null ? s.layout / STEPS : null})),
    {pages, longFrames: mon.longFrames, frames: mon.frames, maxFrameMs: r1(mon.maxFrameMs), nodes, unit: 'per frame step'});
};

/** Typing in the composer (real key events) with 20,000 items behind it; then with a long draft. */
async function typing(browser, engine, longDraft) {
  const t = await openPage(browser, engine);
  await loadConv(t.page, 20000);
  await t.page.evaluate(longDraft => {
    yahuiChat.setComposer({mode: 'send', canSend: true, canStop: false});
    if (longDraft) yahuiChat.setDraft(__data.markdown(3, 20000));
  }, longDraft);
  await t.page.evaluate(() => __settle(6));
  await t.page.click('#composer-input');
  await t.page.keyboard.press(engine === 'webkit' ? 'Meta+ArrowDown' : 'Control+End');
  const samples = [];
  const N = 20;
  for (let i = 0; i < RUNS; i++) {
    const s = await measure(t, () => t.page.keyboard.type('word '.repeat(N / 5)));
    samples.push({busy: s.busy / N, script: s.script != null ? s.script / N : null, layout: s.layout != null ? s.layout / N : null});
  }
  const nodes = await t.page.evaluate(() => __nodes());
  await t.context.close();
  return summary(samples, {nodes, unit: 'per key'});
}
scenarios['type-20000'] = (b, e) => typing(b, e, false);
scenarios['type-long-draft'] = (b, e) => typing(b, e, true);

/** Switching to another conversation and back (the host: reset, then the whole conversation). */
for (const [na, nb] of [[2000, 2000], [20000, 2000]]) {
  scenarios[`switch-${na}-${nb}`] = async (browser, engine) => {
    const t = await openPage(browser, engine);
    await t.page.evaluate(({na, nb}) => {
      const a = __data.conversation(na), b = __data.conversation(nb, {first: 50000});
      window.__A = __data.applyBatches(__data.header(a), a.items);
      window.__B = __data.applyBatches(__data.header(b), b.items);
      yahuiChat.reset({});
      for (const s of window.__A) __host(s);
    }, {na, nb});
    const toB = [], toA = [];
    const go = w => t.page.evaluate(async w => { yahuiChat.reset({}); for (const s of window[w]) { await new Promise(r => setTimeout(r, 0)); __host(s); } }, w);
    for (let i = 0; i < RUNS; i++) { toB.push(await measure(t, () => go('__B'))); toA.push(await measure(t, () => go('__A'))); }
    const nodes = await t.page.evaluate(() => __nodes());
    await t.context.close();
    return {toOther: summary(toB), back: summary(toA, {nodes})};
  };
}

/** One very large message, drawn first (or opened). */
const BIG = {
  'md-100k': () => ({kind: 'answer', text: __data.markdown(1, 100000)}),
  'code-5000': () => ({kind: 'answer', text: 'The file:\n\n```rust\n' + Array.from({length: 5000}, (_, i) => `    let value_${i} = compute(${i}, "text");`).join('\n') + '\n```\n'}),
  'mermaid': () => ({kind: 'answer', text: 'The flow:\n\n```mermaid\nflowchart TD\n' + Array.from({length: 30}, (_, i) => `  N${i}[Step ${i}] --> N${i + 1}[Step ${i + 1}]`).join('\n') + '\n```\n'}),
  'diff-5000': () => ({kind: 'diff', text: __data.diffText(5000)}),
};
for (const name of Object.keys(BIG)) {
  scenarios['big-' + name] = async (browser, engine) => {
    const samples = [];
    let nodes = 0;
    for (let i = 0; i < RUNS; i++) {
      const t = await openPage(browser, engine);
      await t.page.evaluate(src => {
        const big = (0, eval)('(' + src + ')')();
        const c = __data.conversation(7);
        const last = c.items[c.items.length - 1];
        if (big.kind === 'answer') last.blocks = [{type: 'text', body: {text: big.text}}];
        else c.items.splice(c.items.length - 1, 0, {id: 'bigdiff', kind: 'tool_call', turn_id: last.turn_id, position: String(+last.position - 1), revision: '1', name: 'Edit', tool_kind: 'edit', state: 'succeeded', call_id: 'kb', locations: [],
          display: {type: 'diff', files: [{path: '/Users/example/project/src/big.rs', op: 'update', added: 700, removed: 700, diff: {text: big.text}}]}});
        window.__batches = __data.applyBatches(__data.header(c), c.items);
        window.__big = big.kind;
      }, BIG[name].toString());
      if (name === 'diff-5000') {
        await t.page.evaluate(async () => { yahuiChat.reset({}); for (const b of window.__batches) __host(b); });
        await t.page.evaluate(() => __settle(6));
        await t.page.evaluate(() => document.querySelector('.row[data-key="fold:r0"] .wk-h').click());
        await t.page.evaluate(() => __settle(6));
        samples.push(await measure(t, () => t.page.evaluate(() => document.querySelector('[data-act="tool"][data-target="bigdiff"]').click())));
      } else {
        samples.push(await measure(t, () => t.page.evaluate(async () => {
          yahuiChat.reset({});
          for (const b of window.__batches) __host(b);
        }).then(() => name === 'mermaid' ? t.page.waitForFunction(() => document.querySelector('.mmd[data-state="ok"], .mmd[data-state="failed"]'), null, {timeout: 20000}) : null)));
      }
      nodes = await t.page.evaluate(() => __nodes());
      if (t.errors.length) console.error(name, t.errors);
      await t.context.close();
    }
    return summary(samples, {nodes});
  };
}

// ---------------------------------------------------------------- run

const results = {};
for (const engine of ENGINES) {
  const browser = engine === 'webkit'
    ? await playwright.webkit.launch()
    : await playwright.chromium.launch({executablePath: chrome, args: ['--allow-file-access-from-files']});
  results[engine] = {};
  for (const [name, fn] of Object.entries(scenarios)) {
    if (ONLY && !ONLY.some(o => name.startsWith(o))) continue;
    const t0 = Date.now();
    current = engine + '-' + name;
    try { results[engine][name] = await fn(browser, engine); }
    catch (e) { results[engine][name] = {error: String(e).slice(0, 300)}; }
    console.log(engine.padEnd(8), name.padEnd(22), JSON.stringify(results[engine][name]), `(${Math.round((Date.now() - t0) / 1000)} s)`);
  }
  await browser.close();
}
if (OUT) writeFileSync(OUT, JSON.stringify(results, null, 1));
