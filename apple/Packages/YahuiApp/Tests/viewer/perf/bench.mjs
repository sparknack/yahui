#!/usr/bin/env node
// The viewer page's benchmark (not part of `node --test`): each scenario drives
// the page through the entry points the host uses (yahuiViewer.openFile,
// fileMeta/fileChunk through the fake host of ../viewerkit.mjs, openDiff,
// activateTab, fileChanged, command…), in Chromium and WebKit, in a fresh
// browser context per run, and records:
//   ms        time from the call to the frame that shows the result (median, p95)
//   paint     open scenarios: to the first frame with text on screen
//   script / style / layout   Chromium only (CDP Performance metrics), ms per run
//   long      frames that took longer than 50 ms while the scenario ran (both engines: rAF gaps)
//   maxGap    the longest frame
//   nodes     elements in the document afterwards
//
//   PLAYWRIGHT_BROWSERS_PATH=… node apple/Packages/YahuiApp/Tests/viewer/perf/bench.mjs [--runs 7] [--only name,…] [--engine chromium|webkit] [--out file.json]
// `--md` prints the Markdown table.
// `--compare DIR`: DIR holds another copy of Sources/ChatHost/Resources (e.g. `git archive <commit>
// apple/Packages/YahuiApp/Sources/ChatHost/Resources | tar -x -C DIR`); each scenario's runs alternate
// between that copy (before) and this one (after), so a busy machine slows both alike; the table
// then has before, after and before ÷ after (the medians of ms).
import {readFileSync, writeFileSync} from 'node:fs';
import {pathToFileURL} from 'node:url';
import {openViewer, launch, engines, lines} from '../viewerkit.mjs';

const arg = (k, d) => { const i = process.argv.indexOf(k); return i > 0 ? process.argv[i + 1] : d; };
const RUNS = +arg('--runs', 7);
const ONLY = arg('--only', '') ? arg('--only').split(',') : null;
const ENGINE = arg('--engine', null);
const OUT = arg('--out', null);
const COMPARE = arg('--compare', null);
const beforePage = COMPARE && new URL(`file://${COMPARE.replace(/\/$/, '')}/apple/Packages/YahuiApp/Sources/ChatHost/Resources/Viewer/index.html`).pathname;

// ---------------------------------------------------------------- data

/** JavaScript-looking lines (keywords, strings, numbers, comments): highlighting has work to do. */
const code = i => i % 17 === 0 ? `// section ${i}: helpers for the thing number ${i}`
  : i % 5 === 0 ? `function f${i}(a, b) { return a + b * ${i}; }`
  : i % 3 === 0 ? `  const s${i} = "string ${i}" + 'more' + \`t\${${i}}\`;`
  : `  if (x${i} > ${i}) { y = call(x${i}, [1, 2, 3], {k: ${i}}); }`;
const T100 = lines(100, code), T10K = lines(10000, code);
const T2MB = (() => { let n = 0, s = ''; const parts = []; for (let i = 0; n < 2 * 1024 * 1024; i++) { s = code(i) + '\n'; parts.push(s); n += s.length; } return parts.join(''); })();
/** A diff: every `every`th line of n changed. */
const diffPair = (n, every) => {
  const old = lines(n, code);
  const neu = old.split('\n').map((l, i) => i % every === (every > 7 ? 7 : 1) ? l.replace(/\d+/, d => d + '9') + ' // edited' : l).join('\n');
  return {old, new: neu};
};
const D20 = diffPair(20, 6), D5K = diffPair(5000, 40), D5Kdense = diffPair(5000, 4);

const files = {'p.py': {text: lines(200, i => `def f${i}(x):\n    return x * ${i}  # c`)}, 'r.rs': {text: lines(200, i => `fn f${i}(x: u32) -> u32 { x * ${i} }`)},
  'j.json': {text: '[' + lines(200, i => `{"k${i}": ${i}},`) + '{}]'}, 'a100.js': {text: T100}, 'a10k.js': {text: T10K}, 'b10k.js': {text: T10K.replace(/f(\d)/g, 'g$1')}, 'a2mb.js': {text: T2MB}};
const diffs = {
  'd20.js': {old: D20.old, new: D20.new, meta: {status: 'modified', section: 'unstaged'}},
  'd5k.js': {old: D5K.old, new: D5K.new, meta: {status: 'modified', section: 'unstaged'}},
  'd5kdense.js': {old: D5Kdense.old, new: D5Kdense.new, meta: {status: 'modified', section: 'unstaged'}},
  'uncommitted': {old: D5K.old, new: D5K.new, meta: {status: 'modified', section: 'unstaged'}},
  'branch': {old: D5Kdense.old, new: D5K.new, meta: {status: 'modified', section: 'branch'}},
};
// Real text (the chat page's sources, ~360 KB, ~4,900 lines) with five one-line edits spread out.
{
  const res = new URL('../../../Sources/ChatHost/Resources/Chat/', import.meta.url);
  const old = ['render.js', 'design.css', 'chat.js'].map(f => readFileSync(new URL(f, res), 'utf8')).join('\n'), L = old.split('\n');
  for (let k = 1; k <= 5; k++) { const i = Math.floor(L.length * k / 6); L[i] += ' /* edited */'; }
  diffs['real.js'] = {old, new: L.join('\n'), meta: {status: 'modified', section: 'unstaged'}};
}
for (let i = 0; i < 60; i++) { const p = diffPair(300, 30 + i); diffs[`list/f${i}.js`] = {old: p.old, new: p.new, meta: {status: 'modified', section: 'unstaged'}}; }

// ---------------------------------------------------------------- page-side probe

/** Installed in the page: frame timing (rAF gaps) and `until`. */
function probe() {
  const B = window.__B = {
    gaps: [], on: false, last: 0,
    start() { B.gaps = []; B.on = true; B.last = performance.now(); const tick = now => { if (!B.on) return; B.gaps.push(now - B.last); B.last = now; requestAnimationFrame(tick); }; requestAnimationFrame(tick); },
    stop() { B.on = false; const g = B.gaps; return {long: g.filter(x => x > 50).length, maxGap: g.length ? Math.max(...g) : 0, frames: g.length, dropped: g.filter(x => x > 25).length}; },
    /** The time of the first frame after `cond()` held (the frame that shows it). */
    until(cond, timeout = 30000) {
      const t0 = performance.now();
      return new Promise((res, rej) => {
        const f = () => {
          if (cond()) { requestAnimationFrame(() => res(performance.now())); return; }
          if (performance.now() - t0 > timeout) { rej(new Error('timeout')); return; }
          requestAnimationFrame(f);
        };
        f();
      });
    },
    dbg: () => JSON.parse(yahuiViewer.debug()),
    tab: () => { const d = B.dbg(); return d.tabs.find(x => x.id === d.active) || {}; },
    nodes: () => document.getElementsByTagName('*').length,
  };
}

// ---------------------------------------------------------------- scenarios
// Each: setup(t) (not measured), then act(page) returns {ms, paint?, …} measured in the page.

/** `warm`: the page has shown a file before (the panel's page lives on); else the first file in a new page. */
const openText = (path, warm = true) => ({
  async setup(t) { if (warm) { await openAndWait(t, {tabId: 'w', path: 'b10k.js'}); await t.page.evaluate(() => yahuiViewer.openDiff({tabId: 'wd', path: 'd20.js', section: 'unstaged', status: 'modified'})); await t.diffReady(); await t.page.evaluate(() => { yahuiViewer.closeTab('wd'); yahuiViewer.closeTab('w'); }); } },
  async act(t) {
    return t.page.evaluate(async path => {
      const B = window.__B, t0 = performance.now();
      yahuiViewer.openFile({tabId: 'x', path});
      const paint = await B.until(() => document.querySelector('#app').dataset.kind === 'text' && yahuiViewer.view.contentDOM.querySelector('.cm-line'));
      const ready = await B.until(() => { const x = B.tab(); return x.done && x.state === 'ready'; });
      const hl = await B.until(() => yahuiViewer.view.contentDOM.querySelector('[class*="tok-keyword"]'));
      return {paint: paint - t0, ms: ready - t0, highlighted: hl - t0};
    }, path);
  },
});
const openAndWait = async (t, o) => { await t.page.evaluate(o => yahuiViewer.openFile(o), o); await t.loaded(); };
const openDiffAndWait = async (t, o) => { await t.page.evaluate(o => yahuiViewer.openDiff(o), o); await t.diffReady(); };
const diffOpen = (path, layout = 'unified') => ({
  width: layout === 'split' ? 1200 : 900,
  async setup(t) { if (layout === 'split') await t.page.evaluate(() => yahuiViewer.init({diffLayout: 'split'})); },
  async act(t) {
    return t.page.evaluate(async path => {
      const B = window.__B, t0 = performance.now();
      yahuiViewer.openDiff({tabId: 'd', path, section: 'unstaged', status: 'modified'});
      const paint = await B.until(() => { const d = B.dbg(); return d.diff && d.diff.layout && document.querySelector('#dview .cm-line'); });
      return {ms: paint - t0};
    }, path);
  },
});
/** Repeated: the median of `n` steps is the run's value. */
const steps = (n, setup, step) => ({
  setup,
  async act(t) {
    await t.page.evaluate(`window.__step = (${step.toString()})`);   // the page's CSP has no eval: Playwright's own evaluation
    return t.page.evaluate(async n => {
      const B = window.__B, step = window.__step, out = [];
      for (let i = 0; i < n; i++) { const t0 = performance.now(); await step(i, B); out.push(performance.now() - t0); }
      out.sort((a, b) => a - b);
      return {ms: out[out.length >> 1], total: out.reduce((a, b) => a + b, 0)};
    }, n);
  },
});

export const SCENARIOS = {
  'load the page (its scripts run)': {
    async act(t) { return t.page.evaluate(() => ({ms: performance.getEntriesByType('navigation')[0].domContentLoadedEventEnd})); },
  },
  'open a JavaScript file first, then Python, Rust, JSON (per language)': steps(4, null, async (i, B) => {
    const p = ['a100.js', 'p.py', 'r.rs', 'j.json'][i];
    yahuiViewer.openFile({tabId: 'l' + i, path: p});
    await B.until(() => { const x = B.tab(); return x.id === 'l' + i && x.done && x.state === 'ready' && yahuiViewer.view.contentDOM.querySelector('.cm-line'); });
  }),
  'open text 10,000 lines, first file in a new page': openText('a10k.js', false),
  'open text 100 lines': openText('a100.js'),
  'open text 10,000 lines': openText('a10k.js'),
  'open text 2 MB': openText('a2mb.js'),
  'switch between two open files (per switch)': steps(10, async t => {
    await openAndWait(t, {tabId: 'a', path: 'a10k.js'}); await openAndWait(t, {tabId: 'b', path: 'b10k.js'});
  }, async (i, B) => { yahuiViewer.activateTab(i % 2 ? 'b' : 'a'); await B.until(() => B.dbg().active === (i % 2 ? 'b' : 'a')); }),
  'go to a line range (10k file)': steps(6, async t => { await openAndWait(t, {tabId: 'a', path: 'a10k.js'}); },
    async (i, B) => { yahuiViewer.openFile({tabId: 'a', path: 'a10k.js', line: 1000 + i * 1300, endLine: 1010 + i * 1300}); await B.until(() => B.dbg().flash > 0); }),
  'search in 2 MB (query + next)': steps(5, async t => { await openAndWait(t, {tabId: 'a', path: 'a2mb.js'}); await t.page.evaluate(() => yahuiViewer.command('find')); },
    async (i, B) => {
      const v = yahuiViewer.view, CM = window.CM;
      v.dispatch({effects: CM.setSearchQuery.of(new CM.SearchQuery({search: 'call(x' + (i + 3)}))});
      CM.findNext(v);
      await B.until(() => true);
    }),
  'open diff 20 lines': diffOpen('d20.js'),
  'open diff 5,000 lines': diffOpen('d5k.js'),
  'open diff 5,000 lines, dense changes': diffOpen('d5kdense.js'),
  'open diff 5,000 lines side by side': diffOpen('d5k.js', 'split'),
  'open diff 360 KB real text, 5 edits': diffOpen('real.js'),
  'change list: next file (preview diff, per step)': steps(30, null, async (i, B) => {
    yahuiViewer.openDiff({tabId: 'p' + i, path: `list/f${i}.js`, section: 'unstaged', status: 'modified', preview: true});
    await B.until(() => { const d = B.dbg(); return d.active === 'p' + i && d.diff && d.diff.layout; });
  }),
  'switch uncommitted / branch diff (per switch)': steps(10, async t => {
    await openDiffAndWait(t, {tabId: 'u', path: 'uncommitted', section: 'unstaged', status: 'modified'});
    await openDiffAndWait(t, {tabId: 'b', path: 'branch', section: 'branch', status: 'modified'});
  }, async (i, B) => { const id = i % 2 ? 'b' : 'u'; yahuiViewer.activateTab(id); await B.until(() => { const d = B.dbg(); return d.active === id && d.diff && d.diff.layout; }); }),
  'scroll 2 MB file (120 frames)': {
    async setup(t) { await openAndWait(t, {tabId: 'a', path: 'a2mb.js'}); },
    async act(t) {
      return t.page.evaluate(async () => {
        const s = yahuiViewer.view.scrollDOM, t0 = performance.now();
        for (let i = 0; i < 120; i++) { s.scrollTop += 700; await new Promise(r => requestAnimationFrame(r)); }
        return {ms: performance.now() - t0};
      });
    },
  },
  'scroll 5,000-line dense diff (120 frames)': {
    async setup(t) { await openDiffAndWait(t, {tabId: 'd', path: 'd5kdense.js', section: 'unstaged', status: 'modified'}); },
    async act(t) {
      return t.page.evaluate(async () => {
        const s = document.querySelector('#dview .cm-scroller'), t0 = performance.now();
        s.scrollTop = 0;
        for (let i = 0; i < 120; i++) { s.scrollTop += 700; await new Promise(r => requestAnimationFrame(r)); }
        return {ms: performance.now() - t0};
      });
    },
  },
  'open a 4000×3000 image': {
    async setup(t) {
      const url = await t.page.evaluate(async () => {
        const c = document.createElement('canvas'); c.width = 4000; c.height = 3000;
        const g = c.getContext('2d');
        for (let i = 0; i < 200; i++) { g.fillStyle = `hsl(${i * 7},70%,50%)`; g.fillRect((i * 97) % 3800, (i * 53) % 2800, 300, 200); }
        const b = await new Promise(r => c.toBlob(r, 'image/png'));
        return URL.createObjectURL(b);
      });
      await t.page.evaluate(url => { window.__host.files['big.png'] = {kind: 'image', url, mime: 'image/png'}; }, url);
    },
    async act(t) {
      return t.page.evaluate(async () => {
        const B = window.__B, t0 = performance.now();
        yahuiViewer.openFile({tabId: 'i', path: 'big.png'});
        const shown = await B.until(() => { const d = B.dbg(); return d.shown === 'image' && document.querySelector('#img img').complete && B.tab().state === 'ready'; });
        return {ms: shown - t0};
      });
    },
  },
  'live change reloads an open 5,000-line diff': {
    async setup(t) { await openDiffAndWait(t, {tabId: 'd', path: 'd5k.js', section: 'unstaged', status: 'modified'}); },
    async act(t) {
      return t.page.evaluate(async () => {
        const B = window.__B, d = window.__host.diffs['d5k.js'];
        d.new = d.new.replace('line 2500 ', 'line 2500 changed ');
        const want = d.new.length, t0 = performance.now();
        yahuiViewer.fileChanged({tabId: 'd'});
        await B.until(() => { const x = B.dbg(); return x.diff && x.diff.chars && x.diff.chars[1] === want && x.diff.layout && !x.diff.reloading; });
        return {ms: performance.now() - t0};
      });
    },
  },
};

// ---------------------------------------------------------------- run

const q = (a, p) => { const s = [...a].sort((x, y) => x - y); return s[Math.min(s.length - 1, Math.floor(p * (s.length - 1) + 0.5))]; };
/** The page options of a scenario, and its unmeasured part (probe, the host's chunk size, setup). */
export const prepare = sc => ({files, diffs, width: sc.width || 900, height: 700});
prepare.page = async (t, sc) => {
  await t.page.evaluate(probe);
  await t.page.evaluate(() => { window.__host.chunk = 256 * 1024; });   // the host's read size (ViewerWebView: 256 KB)
  if (sc.setup) await sc.setup(t);
  await t.frame();
};
async function runOne(browser, engine, name, sc, page) {
  const t = await openViewer({engine, browser, ...prepare(sc), ...(page ? {page} : {})});
  try {
    await prepare.page(t, sc);
    let cdp = null, m0 = null;
    if (engine === 'chromium') { cdp = await t.context.newCDPSession(t.page); await cdp.send('Performance.enable'); m0 = await cdp.send('Performance.getMetrics'); }
    await t.page.evaluate(() => window.__B.start());
    const r = await sc.act(t);
    await t.frame();
    Object.assign(r, await t.page.evaluate(() => window.__B.stop()));
    r.nodes = await t.page.evaluate(() => window.__B.nodes());
    if (cdp) {
      const m1 = await cdp.send('Performance.getMetrics');
      const g = (m, k) => m.metrics.find(x => x.name === k).value * 1000;
      r.script = g(m1, 'ScriptDuration') - g(m0, 'ScriptDuration');
      r.style = g(m1, 'RecalcStyleDuration') - g(m0, 'RecalcStyleDuration');
      r.layout = g(m1, 'LayoutDuration') - g(m0, 'LayoutDuration');
    }
    if (t.errors.length) throw new Error(t.errors.join('\n'));
    return r;
  } finally { await t.context.close(); }
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
const results = {};
for (const [engine, skip] of engines) {
  if (skip || (ENGINE && ENGINE !== engine)) continue;
  const browser = await launch(engine);
  for (const [name, sc] of Object.entries(SCENARIOS)) {
    if (ONLY && !ONLY.some(o => name.includes(o))) continue;
    const runs = [], before = [];
    for (let i = 0; i < RUNS; i++) {
      if (COMPARE) before.push(await runOne(browser, engine, name, sc, beforePage));
      runs.push(await runOne(browser, engine, name, sc));
    }
    const summary = rs => { const agg = {}; for (const k of Object.keys(rs[0])) agg[k] = {median: q(rs.map(r => r[k]), 0.5), p95: q(rs.map(r => r[k]), 0.95)}; return agg; };
    const agg = summary(runs);
    (results[name] = results[name] || {})[engine] = COMPARE ? {before: summary(before), after: agg} : agg;
    const f = (a, k, d = 1) => a[k] ? `${a[k].median.toFixed(d)}/${a[k].p95.toFixed(d)}` : '-';
    const line = a => `ms ${f(a, 'ms')}  paint ${f(a, 'paint')}  hl ${f(a, 'highlighted')}  script ${f(a, 'script')}  style ${f(a, 'style')}  layout ${f(a, 'layout')}  long ${f(a, 'long', 0)}  maxGap ${f(a, 'maxGap', 0)}  nodes ${f(a, 'nodes', 0)}`;
    if (COMPARE) console.log(`${engine.padEnd(8)} ${name.padEnd(48)} BEFORE ${line(summary(before))}`);
    console.log(`${engine.padEnd(8)} ${name.padEnd(48)} ${COMPARE ? 'AFTER  ' : ''}${line(agg)}`);
  }
  await browser.close();
}
if (OUT) writeFileSync(OUT, JSON.stringify(results, null, 1));
if (process.argv.includes('--md')) {
  const f = (a, k, d = 1) => a && a[k] ? `${a[k].median.toFixed(d)} / ${a[k].p95.toFixed(d)}` : '–';
  if (COMPARE) {
    console.log('\n| Scenario | Engine | before ms (med / p95) | after ms (med / p95) | before ÷ after | nodes before → after | long frames before → after |\n|---|---|---|---|---|---|---|');
    for (const [name, by] of Object.entries(results)) for (const [engine, {before: b, after: a}] of Object.entries(by)) {
      console.log(`| ${name} | ${engine} | ${f(b, 'ms')} | ${f(a, 'ms')} | ${(b.ms.median / a.ms.median).toFixed(1)}× | ${b.nodes.median} → ${a.nodes.median} | ${b.long.median} → ${a.long.median} |`);
    }
  } else {
    console.log('\n| Scenario | Engine | ms (med / p95) | first paint | script | style | layout | long frames | max frame | nodes |\n|---|---|---|---|---|---|---|---|---|---|');
    for (const [name, by] of Object.entries(results)) for (const [engine, a] of Object.entries(by)) {
      console.log(`| ${name} | ${engine} | ${f(a, 'ms')} | ${f(a, 'paint')} | ${f(a, 'script')} | ${f(a, 'style')} | ${f(a, 'layout')} | ${f(a, 'long', 0)} | ${f(a, 'maxGap', 0)} | ${f(a, 'nodes', 0)} |`);
    }
  }
}
}
