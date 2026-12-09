#!/usr/bin/env node
// Development harness for the chat page (Sources/ChatHost/Resources/Chat)
// in headless Chromium: feeds a conversation dumped by
// `cargo run -p yahui-agents --example dump_conversation` the way the app
// does (reset, apply in pages, content reads), runs a list of steps and
// writes screenshots and the page's debug state. Chromium is not WebKit:
// the page tests (Tests/chat, Chromium and WebKit) are the acceptance; this
// is for quick iterations on Linux.
//
//   node chat_harness.mjs <dump.json> <out-dir> [steps.json]
// steps: [{"do":"shot","name":"x"}, {"do":"act","kind":"fold","target":"fold:…"}, {"do":"eval","js":"…"},
//         {"do":"scroll","dy":-400}, {"do":"theme","t":"dark"}, {"do":"wait","ms":200}, {"do":"size","w":900,"h":700},
//         {"do":"type","text":"/mo"} (into the composer), {"do":"key","key":"ArrowDown"}]
import {readFileSync, writeFileSync, mkdirSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';
import {createRequire} from 'node:module';

const require = createRequire(import.meta.url);
let playwright;
try { playwright = require('playwright'); } catch { playwright = require('/opt/node22/lib/node_modules/playwright'); }
const here = dirname(fileURLToPath(import.meta.url));
const page_ = resolve(here, '../Sources/ChatHost/Resources/Chat/index.html');
const [dumpPath, out, stepsPath] = process.argv.slice(2);
const dump = JSON.parse(readFileSync(dumpPath, 'utf8'));
const steps = stepsPath ? JSON.parse(readFileSync(stepsPath, 'utf8')) : [{do: 'shot', name: 'initial'}];
mkdirSync(out, {recursive: true});

const browser = await playwright.chromium.launch({executablePath: process.env.CHROME || '/usr/bin/google-chrome', args: ['--allow-file-access-from-files']});
const page = await browser.newPage({viewport: {width: 900, height: 800}, deviceScaleFactor: 2});
const PAGE = Number(process.env.PAGE || 60);
let shown = Math.max(0, dump.items.length - PAGE);
const log = [];
const errors = [];
page.on('pageerror', e => errors.push(String(e) + ' ' + (e.stack || '').split('\n').slice(0, 3).join(' | ')));
await page.exposeBinding('__native', async (_src, m) => {
  log.push(m.type === 'send' || m.type === 'setSetting' || m.type === 'pickerInTerminal' ? m.type + ':' + (m.text || m.value) : m.type);
  if (m.type === 'loadEarlier') {
    const from = Math.max(0, shown - PAGE);
    const upserts = dump.items.slice(from, shown).map(i => JSON.stringify(i));
    shown = from;
    await page.evaluate(([u, more]) => { yahuiChat.apply({upserts: u, header: {has_more: more}}); yahuiChat.setLoading(false); }, [upserts, shown > 0]);
  } else if (m.type === 'readContent') {
    const text = dump.contents[m.id] || '';
    const enc = new TextEncoder().encode(text);
    const slice = new TextDecoder().decode(enc.slice(m.offset, m.offset + m.max));
    const next = Math.min(enc.length, m.offset + m.max);
    await page.evaluate(([req, r]) => yahuiChat.content(req, r), [m.req, text ? {text: slice, nextOffset: next, eof: next >= enc.length, size: enc.length} : {error: 'not found', gone: true}]);
  } else if (m.type === 'firstContent') log.push('first ' + Math.round(m.ms));
});
await page.addInitScript(() => { window.webkit = {messageHandlers: {yahui: {postMessage: m => window.__native(m)}}}; });
await page.goto(pathToFileURL(page_).href);
await page.evaluate(([d, items, more]) => {
  yahuiChat.setMeta({agentName: 'Claude', agentKind: 'claude', provider: 'claude', machine: 'mbp-test', home: '/Users/test', markHtml: '<img src="../Brands/claude.png" alt="">'});
  yahuiChat.reset({});
  yahuiChat.apply({header: {turns: d.turns, info: d.info, live: d.live, capabilities: {}, has_more: more}, upserts: items});
  yahuiChat.setComposer({mode: 'disabled', reason: 'Sending is not available yet in this build'});
}, [{turns: dump.turns, info: dump.info, live: dump.live}, dump.items.slice(shown).map(i => JSON.stringify(i)), shown > 0]);
await page.waitForTimeout(300);
for (const s of steps) {
  if (s.do === 'shot') await page.screenshot({path: `${out}/${s.name}.png`});
  else if (s.do === 'act') await page.evaluate(([k, t]) => yahuiChat.act(k, t), [s.kind, s.target]);
  else if (s.do === 'eval') log.push(JSON.stringify(await page.evaluate(s.js)));
  else if (s.do === 'scroll') await page.evaluate(dy => yahuiChat.scrollBy(dy), s.dy);
  else if (s.do === 'top') await page.evaluate(() => yahuiChat.scrollToTop());
  else if (s.do === 'latest') await page.evaluate(() => yahuiChat.jumpToLatest());
  else if (s.do === 'theme') await page.evaluate(t => yahuiChat.setTheme(t), s.t);
  else if (s.do === 'size') await page.setViewportSize({width: s.w, height: s.h});
  else if (s.do === 'click') await page.click(s.sel);
  else if (s.do === 'type') { await page.focus('#composer-input'); await page.keyboard.type(s.text); }
  else if (s.do === 'key') await page.keyboard.press(s.key);
  else if (s.do === 'debug') writeFileSync(`${out}/${s.name || 'debug'}.json`, await page.evaluate(() => yahuiChat.debug()));
  await page.waitForTimeout(s.ms || 150);
}
writeFileSync(`${out}/log.json`, JSON.stringify({log, errors}, null, 1));
await browser.close();
