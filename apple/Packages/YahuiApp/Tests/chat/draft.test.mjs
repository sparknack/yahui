// node --test apple/Packages/YahuiApp/Tests/chat/draft.test.mjs
// "The input box in the terminal has text you haven't sent" follows the
// capability (the source reads the terminal's input box again while a
// draft is there and while the agent waits for input): gone once the draft
// is deleted in the terminal, back when text is typed again. A send refused
// for it ("Not sent" in the composer, "Not delivered" under a message in the
// transcript) is dismissed once the terminal no longer shows it. Made-up
// composer states, headless Chromium.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {existsSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const pagePath = resolve(here, '../../Sources/ChatHost/Resources/Chat/index.html');
let playwright = null;
for (const m of ['playwright', '/opt/node22/lib/node_modules/playwright']) { try { playwright = require(m); break; } catch { /* not installed */ } }
const chrome = process.env.CHROME || '/usr/bin/google-chrome';
const canRun = !!playwright && existsSync(chrome);

const WORDS = "Codex's input box in the terminal has text you haven't sent";
const draft = {mode: 'send', canSend: false, sendReason: 'draft_present', canStop: false, stopReason: 'not_working'};
const empty = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};

async function open(browser) {
  const page = await browser.newPage({viewport: {width: 900, height: 700}});
  const errors = [];
  page.on('pageerror', e => errors.push(String(e)));
  await page.addInitScript(() => { window.__posts = []; window.webkit = {messageHandlers: {yahui: {postMessage: m => window.__posts.push(m)}}}; });
  await page.goto(pathToFileURL(pagePath).href);
  await page.evaluate(() => {
    yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''});
    yahuiChat.reset({});
    yahuiChat.apply({header: {turns: [], info: {}, live: null, capabilities: {}, has_more: false}, upserts: []});
  });
  const tray = () => page.evaluate(() => document.querySelector('#tray').innerText);
  const posts = () => page.evaluate(() => window.__posts.map(m => typeof m === 'string' ? JSON.parse(m) : m));
  const composer = c => page.evaluate(c => yahuiChat.setComposer(c), c);
  return {page, errors, tray, posts, composer};
}

test('the notice follows the terminal: gone after the draft is deleted, back when typed again',
  {skip: canRun ? false : 'Playwright or Chrome not installed'}, async () => {
    const browser = await playwright.chromium.launch({executablePath: chrome, args: ['--allow-file-access-from-files']});
    try {
      const {errors, tray, composer} = await open(browser);
      await composer(draft);
      assert.match(await tray(), new RegExp(WORDS));
      await composer(empty);
      assert.doesNotMatch(await tray(), /haven't sent/);
      await composer(draft);
      assert.match(await tray(), new RegExp(WORDS));
      await composer(empty);
      assert.equal((await tray()).trim(), '');
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  });

test('a send refused for the draft is dismissed once the draft is gone (not before the screen said so)',
  {skip: canRun ? false : 'Playwright or Chrome not installed'}, async () => {
    const browser = await playwright.chromium.launch({executablePath: chrome, args: ['--allow-file-access-from-files']});
    try {
      const {page, errors, tray, posts, composer} = await open(browser);
      await composer(empty);
      const status = () => page.evaluate(() => { const s = document.querySelector('#composer-st'); return s && !s.hidden ? s.innerText.replace(/\s+/g, ' ').trim() : ''; });
      const under = () => page.evaluate(() => [...document.querySelectorAll('#rows .unkb')].map(e => e.innerText.replace(/\s+/g, ' ').trim()));
      const frame = () => page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      const dismissed = async () => (await posts()).filter(m => m.type === 'dismiss').map(m => m.commandId);
      // The composer's send refused before the capabilities name the draft: said in the composer, its entry let go.
      await page.fill('#composer-input', 'hello');
      await page.press('#composer-input', 'Enter');
      const refused = {command_id: 'cmd1', kind: 'prompt.submit', text: 'hello', receipt: 'refused', reason: 'draft_present', message: 'the input box holds a draft'};
      await page.evaluate(r => { yahuiChat.setOutbox([r]); yahuiChat.sendResult({receipt: 'refused', reason: 'draft_present', message: 'x', commandId: 'cmd1'}); }, refused);
      assert.match(await status(), /^Not sent · /);
      assert.deepEqual(await dismissed(), ['cmd1']);
      await page.evaluate(() => yahuiChat.setOutbox([]));
      // The capabilities say so: the notice says it, once.
      await composer(draft);
      assert.equal(await status(), '');
      assert.match(await tray(), new RegExp(WORDS));
      // Deleted in the terminal: the notice and the refusal go.
      await composer(empty);
      assert.equal((await tray()).trim(), '');
      assert.equal(await status(), '');
      assert.equal(await page.$eval('#composer-input', ta => ta.value), 'hello', 'the text is the user\'s again');
      // A message in the transcript refused for it: dismissed once, when the terminal no longer shows it.
      const other = Object.assign({}, refused, {command_id: 'cmd2', text: 'another'});
      await page.evaluate(r => yahuiChat.setOutbox([r]), other);
      await frame();
      assert.match((await under()).join(), /^Not delivered/);
      await composer(draft);
      await composer(empty);
      await frame();
      assert.deepEqual(await under(), []);
      await page.evaluate(r => yahuiChat.setOutbox([r]), other);
      await frame();
      assert.deepEqual(await under(), []);
      assert.deepEqual(await dismissed(), ['cmd1', 'cmd2']);
      // Another refusal for another reason stays until dismissed by hand.
      await page.evaluate(() => yahuiChat.setOutbox([{command_id: 'cmd3', kind: 'prompt.submit', text: 'x', receipt: 'refused', reason: 'text_too_large'}]));
      await composer(draft);
      await composer(empty);
      await frame();
      assert.match((await under()).join(), /^Not delivered/);
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  });
