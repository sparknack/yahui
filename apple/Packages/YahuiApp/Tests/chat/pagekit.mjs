// Shared set-up for the page tests that run the chat page in headless
// Chromium (Playwright and Chrome when installed; the tests skip otherwise).
import {createRequire} from 'node:module';
import {existsSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
export const pagePath = resolve(here, '../../Sources/ChatHost/Resources/Chat/index.html');
let playwright = null;
for (const m of ['playwright', '/opt/node-tools/node_modules/playwright', '/opt/node22/lib/node_modules/playwright']) {
  try { playwright = require(m); break; } catch { /* not installed */ }
}
const chrome = process.env.CHROME || '/usr/bin/google-chrome';
export const canRun = !!playwright && existsSync(chrome);
export const skip = canRun ? false : 'Playwright or Chrome not installed';

/** Playwright's WebKit (the engine of the Mac's and the iPhone's web views), when installed
 * (e.g. `PLAYWRIGHT_BROWSERS_PATH` naming a folder `playwright install webkit` filled). */
export const hasWebKit = (() => { try { return !!playwright && existsSync(playwright.webkit.executablePath()); } catch { return false; } })();
export const skipWebKit = hasWebKit ? false : 'Playwright WebKit not installed';

// A whole engine skipped is a gap in the verification, not a pass: say so loudly.
for (const [engine, why] of [['Chromium', skip], ['WebKit', skipWebKit]]) {
  if (why) console.error(`\n!!! PAGE TESTS: every ${engine} variant is SKIPPED (${why}). This is a gap: run them with that engine before a phone or Mac build (WebKit: PLAYWRIGHT_BROWSERS_PATH with a Playwright WebKit build).\n`);
}

/** Opens the page; `media` e.g. {reducedMotion: 'reduce'}; `engine` 'chromium' (default) or 'webkit';
 * `touch`: a touch device (hasTouch, isMobile where the engine has it); `timezoneId`: the page's time zone
 * (e.g. 'UTC', for a test that checks a clock time; default: the machine's). Returns {browser, page, errors, posted, frame, dbg}. */
export async function openPage({width = 800, height = 700, scale = 1, media, engine = 'chromium', touch = false, timezoneId} = {}) {
  const browser = engine === 'webkit'
    ? await playwright.webkit.launch()
    : await playwright.chromium.launch({executablePath: chrome, args: ['--allow-file-access-from-files'], ignoreDefaultArgs: ['--hide-scrollbars']});
  const context = await browser.newContext({viewport: {width, height}, deviceScaleFactor: scale, reducedMotion: (media && media.reducedMotion) || 'no-preference',
    hasTouch: touch, isMobile: touch && engine === 'chromium', ...(timezoneId ? {timezoneId} : {})});
  const page = await context.newPage();
  const errors = [], posted = [];
  page.on('pageerror', e => errors.push(String(e)));
  await page.exposeBinding('__native', (_src, m) => { posted.push(m); });
  await page.addInitScript(() => { window.webkit = {messageHandlers: {yahui: {postMessage: m => window.__native(m)}}}; });
  await page.goto(pathToFileURL(pagePath).href);
  const frame = () => page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
  const dbg = async () => { await frame(); return JSON.parse(await page.evaluate(() => yahuiChat.debug())); };
  return {browser, page, errors, posted, frame, dbg};
}

/** Loads a conversation: {items, turns, live?, info?, capabilities?, provider?, meta? (more of the page's meta, e.g. showHooks)}. */
export async function load(page, c) {
  await page.evaluate(c => {
    yahuiChat.setMeta(Object.assign({agentName: c.agentName || 'Codex', agentKind: c.provider || 'codex', provider: c.provider || 'codex', machine: 'm', home: '/h', markHtml: ''}, c.meta || {}));
    yahuiChat.reset({});
    yahuiChat.apply({header: {turns: c.turns, info: c.info || {}, live: c.live || null, capabilities: c.capabilities || {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
  }, c);
}

/** A conversation's first message, a prompt and its turn ({items, turns}): from it on, the conversation's requests
 *  are cards in the dock; before it they are drawn in the middle of the pane, as a launch's ask is. */
export function firstMessage() {
  return {items: [{id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', created_at: '2026-01-01T10:00:00Z', blocks: [{type: 'text', body: {text: 'hi'}}]}],
    turns: [{id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed'}]};
}

/** A long ended conversation (n turns of prompt, tool, answer). */
export function longConversation(n = 30) {
  const items = [], turns = [];
  let p = 0;
  const add = x => { p++; items.push(Object.assign({position: String(p * 256), revision: '1', created_at: '2026-01-01T10:00:00Z'}, x)); };
  const text = s => [{type: 'text', body: {text: s}}];
  for (let t = 0; t < n; t++) {
    const tid = 'T' + t;
    turns.push({id: tid, position: String((p + 1) * 256), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 3000});
    add({id: 'p' + t, kind: 'user_message', turn_id: tid, blocks: text('Prompt number ' + t)});
    add({id: 'c' + t, kind: 'tool_call', turn_id: tid, name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'k' + t, locations: [], display: {type: 'shell', command: 'ls ' + t, exit_code: 0}});
    add({id: 'a' + t, kind: 'assistant_message', turn_id: tid, phase: 'answer', blocks: text('Answer ' + t + '\n\n' + 'Some text. '.repeat(40))});
  }
  return {items, turns};
}
