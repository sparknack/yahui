// The file viewer page (Sources/ChatHost/Resources/Viewer) in Playwright,
// driven by a tiny fake host that keeps the page's host contract:
// it records what the page posts and answers `requestRead` from a table of
// files (meta, then the text in chunks, or a state, or an image URL).
// Chromium (Chrome) and WebKit when installed; the tests skip otherwise.
import {createRequire} from 'node:module';
import {existsSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
export const pagePath = resolve(here, '../../Sources/ChatHost/Resources/Viewer/index.html');
let playwright = null;
for (const m of ['playwright', '/opt/node-tools/node_modules/playwright', '/opt/node22/lib/node_modules/playwright']) {
  try { playwright = require(m); break; } catch { /* not installed */ }
}
const chrome = process.env.CHROME || '/usr/bin/google-chrome';
export const skip = playwright && existsSync(chrome) ? false : 'Playwright or Chrome not installed';
const hasWebKit = (() => { try { return !!playwright && existsSync(playwright.webkit.executablePath()); } catch { return false; } })();
export const engines = [['chromium', skip], ['webkit', hasWebKit ? false : 'Playwright WebKit not installed']];

// A whole engine skipped is a gap in the verification, not a pass: say so loudly.
for (const [engine, why] of [['Chromium', skip], ['WebKit', engines[1][1]]]) {
  if (why) console.error(`\n!!! PAGE TESTS: every ${engine} variant is SKIPPED (${why}). This is a gap: run them with that engine before a phone or Mac build (WebKit: PLAYWRIGHT_BROWSERS_PATH with a Playwright WebKit build).\n`);
}

/** The fake host, in the page (installed before the page's scripts run). */
function fakeHost() {
  const posted = [];
  const host = window.__host = {
    posted, files: {}, chunk: 64 * 1024, auto: true, reads: [], cancelled: [],
    /** Serves one read: meta, then chunks (one per task), or a state / an image. */
    diffs: {},
    /** Serves a diff tab's read: diffMeta, then each text side in chunks (characters). */
    async serveDiff(m) {
      const V = window.yahuiViewer, d = host.diffs[m.tabId] || host.diffs[m.path];
      if (!d) { V.fileState({tabId: m.tabId, readId: m.readId, state: 'notFound'}); return; }
      if (d.state) { V.fileState({tabId: m.tabId, readId: m.readId, state: d.state, detail: d.detail}); return; }
      const side = x => x == null ? {state: 'absent'} : typeof x === 'string' ? {state: 'text', size: new TextEncoder().encode(x).length} : x;
      V.diffMeta(Object.assign({tabId: m.tabId, readId: m.readId, section: 'unstaged', status: 'modified'}, d.meta || {}, {old: side(d.old), new: side(d.new)}));
      if (d.patch) V.diffPatch({tabId: m.tabId, available: true, submodule: d.submodule});
      for (const k of ['old', 'new']) {
        const text = d[k];
        if (typeof text !== 'string') continue;
        let i = 0;
        do {
          if (host.cancelled.includes(m.readId)) return;
          const j = Math.min(text.length, i + host.chunk);
          V.diffChunk({tabId: m.tabId, readId: m.readId, side: k, offset: i, text: text.slice(i, j), done: j >= text.length});
          i = j;
          await new Promise(r => setTimeout(r, d.slow || 0));
        } while (i < text.length);
      }
    },
    async serve(m) {
      if (m.diff) return host.serveDiff(m);
      const f = host.files[m.path];
      const V = window.yahuiViewer;
      if (!f) { V.fileState({tabId: m.tabId, readId: m.readId, state: 'notFound'}); return; }
      if (f.state) { V.fileState({tabId: m.tabId, readId: m.readId, state: f.state, detail: f.detail}); return; }
      // Audio or video: the facts only, no chunks (the host's player gets the bytes on its own).
      if (f.kind === 'media') { V.fileMeta({tabId: m.tabId, readId: m.readId, kind: 'media', mime: f.mime, size: f.size}); return; }
      const text = f.text || '';
      const size = f.size != null ? f.size : new TextEncoder().encode(text).length;
      V.fileMeta({tabId: m.tabId, readId: m.readId, size, mtime: 1, kind: f.kind || 'text', language: f.language, mime: f.mime});
      if (f.kind === 'image') { V.imageSource({tabId: m.tabId, readId: m.readId, url: f.url}); return; }
      if (f.kind && f.kind !== 'text') return;
      if (size > (m.maxBytes || Infinity)) return;
      let off = 0, i = 0;
      const enc = new TextEncoder();
      while (i < text.length || i === 0) {
        if (host.cancelled.includes(m.readId)) return;
        let j = Math.min(text.length, i + host.chunk);
        if (j < text.length && text.charCodeAt(j - 1) >= 0xd800 && text.charCodeAt(j - 1) < 0xdc00) j--;
        const part = text.slice(i, j);
        V.fileChunk({tabId: m.tabId, readId: m.readId, offset: off, text: part, done: j >= text.length});
        off += enc.encode(part).length; i = j;
        if (i >= text.length) break;
        if (f.slow) await new Promise(r => setTimeout(r, f.slow)); else await new Promise(r => setTimeout(r, 0));
      }
    },
  };
  window.webkit = {messageHandlers: {yahui: {postMessage: m => {
    posted.push(JSON.parse(JSON.stringify(m)));
    if (m.type === 'requestRead') { host.reads.push(m); if (host.auto) setTimeout(() => host.serve(m), 0); }
    if (m.type === 'cancelRead') host.cancelled.push(m.readId);
  }}}};
}

/** A browser of the engine (the page tests open one per test; the benchmark shares one). */
export function launch(engine) {
  return engine === 'webkit'
    ? playwright.webkit.launch()
    : playwright.chromium.launch({executablePath: chrome, args: ['--allow-file-access-from-files']});
}

/** Opens the page with `files` ({path: {text} | {state} | {kind:'image', url} | {kind:'binary', size} | {kind:'media', mime, size}}). */
export async function openViewer({engine = 'chromium', width = 900, height = 600, files = {}, diffs = {}, init = {theme: 'light', platform: 'mac', fontSize: 12, intents: ['openInTerminal', 'openExternal']}, touch = false, browser = null, page: pageFile = pagePath} = {}) {
  browser = browser || await launch(engine);
  const context = await browser.newContext({viewport: {width, height}, hasTouch: touch, isMobile: touch && engine === 'chromium'});
  const page = await context.newPage();
  const errors = [], remote = [];
  page.on('pageerror', e => errors.push(String(e)));
  page.on('console', m => { if (m.type() === 'error') errors.push(m.text()); });
  page.on('request', r => { if (!/^(file|data|blob|about):/.test(r.url())) remote.push(r.url()); });
  await page.addInitScript(fakeHost);
  await page.goto(pathToFileURL(pageFile).href);
  await page.evaluate(([f, i, d]) => { window.__host.files = f; window.__host.diffs = d; if (i) yahuiViewer.init(i); }, [files, init, diffs]);
  const frame = () => page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
  const dbg = async () => { await frame(); return JSON.parse(await page.evaluate(() => yahuiViewer.debug())); };
  const posted = type => page.evaluate(t => window.__host.posted.filter(m => !t || m.type === t), type);
  const open = (o) => page.evaluate(o => yahuiViewer.openFile(o), o);
  /** Waits until the active tab's read is done. */
  const loaded = async () => { await page.waitForFunction(() => { const d = JSON.parse(yahuiViewer.debug()); const t = d.tabs.find(x => x.id === d.active); return t && t.done && t.state !== 'loading'; }, null, {timeout: 20000}); return dbg(); };
  const openDiff = (o) => page.evaluate(o => yahuiViewer.openDiff(o), o);
  /** Waits until the active diff tab is drawn (or shows its screen). */
  const diffReady = async () => { await page.waitForFunction(() => { const d = JSON.parse(yahuiViewer.debug()); const t = d.tabs.find(x => x.id === d.active); return t && t.state === 'ready' && d.diff && (d.diff.layout || !d.diff.shown); }, null, {timeout: 20000}); return dbg(); };
  /** The `mediaFrame`s posted so far (without `type`). */
  const mediaFrames = async () => (await posted('mediaFrame')).map(({type, ...m}) => m);
  return {browser, context, page, errors, remote, frame, dbg, posted, open, loaded, openDiff, diffReady, mediaFrames};
}

/** n lines of numbered text. */
export function lines(n, f = i => `line ${i + 1} ` + 'x'.repeat(i % 50)) {
  const a = new Array(n);
  for (let i = 0; i < n; i++) a[i] = f(i);
  return a.join('\n') + '\n';
}
