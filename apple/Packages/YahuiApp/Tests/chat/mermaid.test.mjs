// node --test apple/Packages/YahuiApp/Tests/chat/mermaid.test.mjs
// Fenced `mermaid` blocks are drawn as diagrams with Mermaid bundled in the
// page (vendor/mermaid.min.js): loaded only when a conversation has one, no
// network, in the page's theme (drawn again when it changes), with the
// source a click away; a block that does not parse shows its source as a
// code block; a block still being written stays code. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
const answer = (id, s, pos, extra) => Object.assign({id, kind: 'assistant_message', phase: 'answer', turn_id: 'T1', position: String(pos), revision: '1', blocks: text(s)}, extra);
const turns = [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}];
const GOOD = 'Here:\n\n```mermaid\ngraph TD\n  Alpha --> Beta\n```\n';
const BAD = 'Broken:\n\n```mermaid\ngraph TD\n  Alpha --> --> ((\n```\n';

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: diagrams drawn offline and only when needed, in the theme, with their source; failures and unfinished blocks stay code`,
    {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
      const t = await openPage({engine});
      const remote = [];
      t.page.on('request', r => { if (!/^(file|data|blob|about):/.test(r.url())) remote.push(r.url()); });
      try {
        // No diagram: Mermaid is not loaded.
        await load(t.page, {items: [answer('a0', 'Plain text, `code`.\n\n```js\nlet x = 1;\n```', 256)], turns});
        await t.frame(); await t.frame();
        assert.equal(await t.page.evaluate(() => !!window.mermaid || !!document.querySelector('script[src*="mermaid"]')), false, 'not loaded without a diagram');
        // A diagram arrives.
        await t.page.evaluate(x => yahuiChat.apply({upserts: [JSON.stringify(x)]}), answer('a1', GOOD, 512));
        await t.page.waitForSelector('.row[data-key="a1"] .mmd[data-state="ok"] svg', {timeout: 15000});
        const svgText = await t.page.textContent('.row[data-key="a1"] .mmd-d svg');
        assert.match(svgText, /Alpha/);
        assert.match(svgText, /Beta/);
        // The source: hidden, then shown with Copy.
        assert.equal(await t.page.isVisible('.row[data-key="a1"] .mmd-src'), false);
        await t.page.click('.row[data-key="a1"] [data-act="mmd-source"]');
        assert.equal(await t.page.isVisible('.row[data-key="a1"] .mmd-src'), true);
        assert.match(await t.page.textContent('.row[data-key="a1"] .mmd-src code'), /Alpha --> Beta/);
        assert.equal(await t.page.locator('.row[data-key="a1"] .mmd-src .cb-copy').count(), 1);
        // The theme: drawn again in the dark theme's colours.
        const light = await t.page.innerHTML('.row[data-key="a1"] .mmd-d');
        await t.page.evaluate(() => yahuiChat.setTheme('dark'));
        await t.page.waitForFunction(() => { const e = document.querySelector('.row[data-key="a1"] .mmd'); return e && e.dataset.state === 'ok'; });
        await t.page.waitForFunction(l => document.querySelector('.row[data-key="a1"] .mmd-d').innerHTML !== l, light, {timeout: 15000});
        // A block that does not parse: its source as a code block, nothing left behind.
        await t.page.evaluate(x => yahuiChat.apply({upserts: [JSON.stringify(x)]}), answer('a2', BAD, 768));
        await t.page.waitForFunction(() => { const r = document.querySelector('.row[data-key="a2"]'); return r && !r.querySelector('.mmd') && r.querySelector('.cb code'); }, null, {timeout: 15000});
        assert.match(await t.page.textContent('.row[data-key="a2"] .cb code'), /Alpha --> -->/);
        assert.equal(await t.page.evaluate(() => [...document.body.children].filter(e => /^d?mmd\d+/.test(e.id)).length), 0);
        // Still being written (no closing fence): code, not a diagram.
        await t.page.evaluate(x => yahuiChat.apply({upserts: [JSON.stringify(x)]}), answer('a3', 'Drawing:\n\n```mermaid\ngraph TD\n  A --> B', 1024, {streaming: true}));
        await t.frame(); await t.frame();
        assert.equal(await t.page.locator('.row[data-key="a3"] .mmd').count(), 0);
        assert.equal(await t.page.locator('.row[data-key="a3"] .cb code').count(), 1);
        assert.deepEqual(remote, [], 'no network');
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
}
