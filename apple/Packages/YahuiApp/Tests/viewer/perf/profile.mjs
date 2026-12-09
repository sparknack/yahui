#!/usr/bin/env node
// A CDP CPU profile of one benchmark scenario in Chromium, summarised as the
// functions with the most self time (and the .cpuprofile for DevTools).
//   node apple/Packages/YahuiApp/Tests/viewer/perf/profile.mjs "<scenario name part>" [--out x.cpuprofile] [--under FUNCTION]
//   … profile.mjs --trace "<scenario name part>"   the main thread's time by kind (script, style, layout, paint…)
import {writeFileSync} from 'node:fs';
import {SCENARIOS, prepare} from './bench.mjs';
import {openViewer, launch} from '../viewerkit.mjs';

const opt = k => { const i = process.argv.indexOf(k); return i > 0 ? process.argv[i + 1] : null; };
const trace = process.argv.includes('--trace');
const want = process.argv.slice(2).find((a, i, all) => !a.startsWith('--') && !['--out', '--under'].includes(all[i - 1])) || '';
const [name, sc] = Object.entries(SCENARIOS).find(([n]) => n.includes(want)) || [];
if (!sc) { console.error('no scenario matches', want); process.exit(1); }
const browser = await launch('chromium');
const t = await openViewer({engine: 'chromium', browser, ...prepare(sc)});
await prepare.page(t, sc);
if (trace) {
  await browser.startTracing(t.page, {categories: ['devtools.timeline', 'disabled-by-default-devtools.timeline', 'v8.execute', 'blink.user_timing', 'disabled-by-default-devtools.timeline.stack']});
  const r = await sc.act(t);
  await t.frame();
  const events = JSON.parse((await browser.stopTracing()).toString()).traceEvents;
  const main = events.find(e => e.name === 'TracingStartedInBrowser') && events.filter(e => e.name === 'RunTask' && e.dur > 0);
  const tid = (() => { const c = new Map(); for (const e of main) c.set(e.pid + ':' + e.tid, (c.get(e.pid + ':' + e.tid) || 0) + e.dur); return [...c].sort((a, b) => b[1] - a[1])[0][0]; })();
  const on = events.filter(e => e.pid + ':' + e.tid === tid && e.ph === 'X' && e.dur > 0);
  const sum = {};
  for (const e of on) sum[e.name] = (sum[e.name] || 0) + e.dur / 1000;
  console.log(name, JSON.stringify(r));
  for (const k of ['RunTask', 'FunctionCall', 'EvaluateScript', 'v8.callFunction', 'FireAnimationFrame', 'TimerFire', 'UpdateLayoutTree', 'Layout', 'PrePaint', 'Paint', 'Layerize', 'HitTest', 'MinorGC', 'MajorGC', 'V8.GC_SCAVENGER', 'ScheduleStyleRecalculation', 'InvalidateLayout', 'ParseAuthorStyleSheet', 'UpdateLayer', 'Commit'])
    if (sum[k]) console.log(sum[k].toFixed(1).padStart(8), k);
  const counts = {};
  for (const e of on) if (e.name === 'Layout' || e.name === 'UpdateLayoutTree') counts[e.name] = (counts[e.name] || 0) + 1;
  console.log('counts', JSON.stringify(counts));
  // Forced (synchronous) style and layout: where the script asked for them.
  const forced = {};
  for (const e of on) if ((e.name === 'Layout' || e.name === 'UpdateLayoutTree') && e.args && e.args.beginData && e.args.beginData.stackTrace) {
    const f = e.args.beginData.stackTrace.slice(0, 3).map(x => `${x.functionName || '(anon)'}@${x.url.split('/').pop()}:${x.lineNumber}`).join(' < ');
    forced[e.name + ' ' + f] = (forced[e.name + ' ' + f] || 0) + e.dur / 1000;
  }
  for (const [k, v] of Object.entries(forced).sort((a, b) => b[1] - a[1]).slice(0, 15)) console.log(v.toFixed(1).padStart(8), k);
  await browser.close();
  process.exit(0);
}
const cdp = await t.context.newCDPSession(t.page);
await cdp.send('Profiler.enable');
await cdp.send('Profiler.setSamplingInterval', {interval: 100});
await cdp.send('Profiler.start');
const r = await sc.act(t);
await t.frame();
const {profile} = await cdp.send('Profiler.stop');
if (opt('--out')) writeFileSync(opt('--out'), JSON.stringify(profile));
const self = new Map(), incl = new Map(), byId = new Map(profile.nodes.map(n => [n.id, n])), parent = new Map();
for (const n of profile.nodes) for (const c of n.children || []) parent.set(c, n.id);
const dt = profile.timeDeltas, total = dt.reduce((a, b) => a + b, 0) / 1000;
const key = f => `${f.functionName || '(anon)'} ${f.url.split('/').pop()}:${f.lineNumber + 1}:${f.columnNumber + 1}`;
profile.samples.forEach((id, i) => {
  const ms = (dt[i] || 0) / 1000, seen = new Set();
  self.set(key(byId.get(id).callFrame), (self.get(key(byId.get(id).callFrame)) || 0) + ms);
  for (let x = id; x; x = parent.get(x)) { const k = key(byId.get(x).callFrame); if (!seen.has(k)) { seen.add(k); incl.set(k, (incl.get(k) || 0) + ms); } }
});
console.log(name, JSON.stringify(r), `profile ${total.toFixed(0)} ms`);
console.log('self time');
for (const [k, v] of [...self].sort((a, b) => b[1] - a[1]).slice(0, 20)) console.log(v.toFixed(1).padStart(8), k);
console.log('inclusive, the page\'s own functions');
for (const [k, v] of [...incl].filter(([k]) => /viewer\.js/.test(k)).sort((a, b) => b[1] - a[1]).slice(0, 15)) console.log(v.toFixed(1).padStart(8), k);
// --under NAME: the self time of what runs inside the function NAME.
const under = opt('--under');
if (under) {
  const sub = new Map();
  profile.samples.forEach((id, i) => {
    let inside = false;
    for (let x = id; x; x = parent.get(x)) if (byId.get(x).callFrame.functionName === under) { inside = true; break; }
    if (inside) { const k = key(byId.get(id).callFrame); sub.set(k, (sub.get(k) || 0) + (dt[i] || 0) / 1000); }
  });
  console.log('inside ' + under);
  for (const [k, v] of [...sub].sort((a, b) => b[1] - a[1]).slice(0, 15)) console.log(v.toFixed(1).padStart(8), k);
}
await browser.close();
