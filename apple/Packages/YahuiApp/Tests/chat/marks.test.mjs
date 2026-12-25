// node --test apple/Packages/YahuiApp/Tests/chat/marks.test.mjs
// The agent's mark in the chat's empty state ("Codex / No messages yet.") for
// every agent with a mark, light and dark. A blank tile once showed for a
// mark drawn as a CSS mask naming a file under ../Brands/, and WebKit
// fetches mask images in CORS mode, which fails for file: URLs (the tests
// passed in Chromium only because they allow file access). The marks are now
// data: URLs (ChatMeta.markHtml); this page runs WITHOUT file access, as the
// app's web view does. Codex and OpenCode have their own light and dark
// versions as pictures; Pi is a mask in the text colour.
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';
import {createRequire} from 'node:module';
import {pagePath, skip, hasWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const brands = resolve(here, '../../Sources/ProviderMarks/Resources/Brands');
const swift = readFileSync(resolve(here, '../../Sources/ChatHost/ChatWebView.swift'), 'utf8');
const data = n => 'data:image/png;base64,' + readFileSync(resolve(brands, n + '.png')).toString('base64');

// As ChatMeta.markHtml builds them.
const img = (n, cls = '') => `<img${cls ? ` class="${cls}"` : ''} src="${data(n)}" alt="">`;
const mask = n => `<span class="mk" style="display:block;width:18px;height:18px;background:var(--text);-webkit-mask:url('${data(n)}') center/contain no-repeat;mask:url('${data(n)}') center/contain no-repeat"></span>`;
const MARKS = {
  claude: ['Claude Code', img('claude')], codex: ['Codex', img('codex-light', 'mk-light') + img('codex-dark', 'mk-dark')], pi: ['Pi', mask('pi')],
  opencode: ['OpenCode', img('opencode-light', 'mk-light') + img('opencode-dark', 'mk-dark')],
  omp: ['oh-my-pi', img('omp')], agy: ['Antigravity', img('agy')],
};

test('the page marks name no file (CSS masks of file: URLs draw nothing in WebKit)', () => {
  const fn = swift.slice(swift.indexOf('static func markHtml'), swift.indexOf('public static func json'));
  assert.ok(fn.includes('dataURL'), 'marks come from AgentBrandIcon.dataURL');
  assert.doesNotMatch(fn, /\.\.\/Brands\//, 'no ../Brands/ path in the page marks');
  for (const k of Object.keys(MARKS)) assert.match(fn, new RegExp(`case "${k}"`), `a mark for ${k}`);
  assert.match(fn, /case "codex": return img\("codex-light", "mk-light"\) \+ img\("codex-dark", "mk-dark"\)/, 'Codex: its two versions as pictures');
});

for (const engine of ['chromium', ...(hasWebKit ? ['webkit'] : [])])
test(`the empty state shows the agent's mark in its tile, for every agent, light and dark (${engine})`, {skip}, async () => {
  let playwright;
  for (const m of ['playwright', '/opt/node-tools/node_modules/playwright', '/opt/node22/lib/node_modules/playwright']) { try { playwright = require(m); break; } catch { /* next */ } }
  // No --allow-file-access-from-files: the app's web view has no such allowance.
  const browser = engine === 'webkit' ? await playwright.webkit.launch()
    : await playwright.chromium.launch({executablePath: process.env.CHROME || '/usr/bin/google-chrome'});
  try {
    for (const scheme of ['light', 'dark']) {
      const page = await browser.newPage({viewport: {width: 700, height: 500}, colorScheme: scheme});
      const errors = [];
      page.on('pageerror', e => errors.push(String(e)));
      await page.addInitScript(() => { window.webkit = {messageHandlers: {yahui: {postMessage: () => {}}}}; });
      await page.goto(pathToFileURL(pagePath).href);
      for (const [kind, [name, markHtml]] of Object.entries(MARKS)) {
        await page.evaluate(([kind, name, markHtml]) => {
          yahuiChat.setMeta({agentName: name, agentKind: kind, provider: kind, machine: 'm', home: '/h', markHtml});
          yahuiChat.reset({});
          yahuiChat.apply({header: {turns: [], info: {}, live: null, capabilities: {}, has_more: false}, upserts: []});
        }, [kind, name, markHtml]);
        await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
        const m = await page.evaluate(() => {
          const tile = document.querySelector('.empty .mk2');
          const shown = tile ? [...tile.children].filter(e => getComputedStyle(e).display !== 'none') : [];
          return {tile: !!tile, shown: shown.map(e => {
            const r = e.getBoundingClientRect(), cs = getComputedStyle(e);
            return {tag: e.tagName, cls: e.className, w: r.width, h: r.height, loaded: e.tagName === 'IMG' ? e.complete && e.naturalWidth > 0 : null,
                    mask: e.tagName === 'IMG' ? null : (cs.webkitMaskImage || cs.maskImage || ''), bg: cs.backgroundColor};
          })};
        });
        const where = `${kind} (${scheme}): ${JSON.stringify(m).slice(0, 300)}`;
        assert.ok(m.tile, where);
        assert.equal(m.shown.length, 1, 'one mark shows in the tile: ' + where);
        const s = m.shown[0];
        assert.ok(s.w >= 16 && s.h >= 16, 'the mark has its size: ' + where);
        if (s.tag === 'IMG') assert.ok(s.loaded, 'the image loads: ' + where);
        else {
          assert.match(s.mask, /^url\("data:image\/png/, 'the mask is a data: URL: ' + where);
          assert.notEqual(s.bg, 'rgba(0, 0, 0, 0)', 'the mask is painted in the text colour: ' + where);
        }
        if (kind === 'opencode' || kind === 'codex') assert.equal(s.cls, scheme === 'dark' ? 'mk-dark' : 'mk-light', 'the version for the theme: ' + where);
        if (kind === 'codex') assert.equal(s.tag, 'IMG', 'Codex\'s mark is a picture in its own colours, not a mask: ' + where);
      }
      assert.deepEqual(errors, []);
      await page.close();
    }
  } finally { await browser.close(); }
});
