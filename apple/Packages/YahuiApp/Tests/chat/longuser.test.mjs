// node --test apple/Packages/YahuiApp/Tests/chat/longuser.test.mjs
// A long user message (more than 20 lines) shows its first lines and
// "Show all N lines"; expanded, all of it and "Show less", which returns to
// the preview; it expands again. A long message written in Markdown
// (headings, lists, fenced code, tables, emphasis, math) is drawn as an
// answer is, preview included; a plain one stays plain text, and so does a
// short one. The Markdown check in node; the page in Chromium and WebKit.
// CONSTRUCTED data.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const R = require('../../Sources/ChatHost/Resources/Chat/render.js');

test('which user texts are Markdown', () => {
  const md = [
    '# Plan\nDo it.', 'Intro\n## Steps', '- one\n- two', '1. first\n2. second', '* a\n  * b',
    '```js\nlet x = 1;\n```', '~~~\ncode\n~~~', '| a | b |\n|---|:-:|\n| 1 | 2 |', 'a | b\n--- | ---',
    'this is **important**', 'an *emphasised* word', 'very __strong__ here', 'some _soft_ words',
    'where $x_1 + y$ holds', '$$\nE = mc^2\n$$', 'see \\(a^2\\) and', 'and \\[b\\]',
  ];
  for (const s of md) assert.equal(R.looksLikeMarkdown(s), true, JSON.stringify(s));
  const plain = [
    'line 1 of the prompt\nline 2 of the prompt', 'It costs $5 and $10.', 'echo $HOME', 'snake_case_name and other_name',
    '5 * 3 * 2 = 30', 'a*b*c', '- just one dash item', 'Hashtag #1 is here', '#nospace', 'price \\$5$ maybe', '```\nnot closed',
    'path a|b|c', '',
  ];
  for (const s of plain) assert.equal(R.looksLikeMarkdown(s), false, JSON.stringify(s));
});

const LINES = Array.from({length: 30}, (_, i) => `line ${i + 1} of the prompt`);
const MD = ['## Plan', '', 'Do **these**, where $a_i$ is the step:', '', '1. read', '2. write', '3. test', '', '| step | time |', '|---|---|', '| read | 1 |',
  '', '```sh', 'echo $HOME', '```', '', ...Array.from({length: 12}, (_, i) => `Note ${i + 1}.`), '', '$$', 'x^2 + y^2 = z^2', '$$', '', 'The end of the plan.'];
const text = s => [{type: 'text', body: {text: s}}];

function conversation() {
  const turns = [{id: 'T0', position: '256', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 3000}];
  const at = (id, p, x) => Object.assign({id, turn_id: 'T0', position: String(p * 256), revision: '1', created_at: '2026-01-01T10:00:00Z'}, x);
  const items = [
    at('u0', 1, {kind: 'user_message', blocks: text(LINES.join('\n'))}),
    at('a0', 2, {kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Read it.')}),
    at('u1', 3, {kind: 'user_message', blocks: text(MD.join('\n'))}),
    at('u2', 4, {kind: 'user_message', blocks: text('A short one with **stars** and $x$.')}),
  ];
  return {items, turns, provider: 'claude', agentName: 'Claude Code'};
}

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: a long user message expands, collapses back to its preview, and expands again`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 700});
    try {
      await load(t.page, conversation());
      await t.frame();
      const state = () => t.page.evaluate(() => {
        const u = document.querySelector('.row[data-key="u0"] .node-user');
        const b = u.querySelector('.more-l');
        return {preview: !!u.querySelector('.longp'), text: u.querySelector('.plain-text').textContent,
          button: b && b.textContent, expanded: b && b.getAttribute('aria-expanded')};
      });
      const preview = await state();
      assert.equal(preview.preview, true, 'collapsed: the preview');
      assert.doesNotMatch(preview.text, /line 30 of/);
      assert.equal(preview.button, 'Show all 30 lines');
      assert.equal(preview.expanded, 'false');

      await t.page.click('.row[data-key="u0"] .more-l');
      await t.frame();
      const open = await state();
      assert.equal(open.preview, false, 'expanded: no preview clamp');
      assert.match(open.text, /line 30 of the prompt/);
      assert.equal(open.button, 'Show less');
      assert.equal(open.expanded, 'true');

      await t.page.click('.row[data-key="u0"] .more-l');
      await t.frame();
      assert.deepEqual(await state(), preview, 'collapsed again: the same preview');

      await t.page.click('.row[data-key="u0"] .more-l');
      await t.frame();
      assert.deepEqual(await state(), open, 'expanded again');
      assert.equal(await t.page.locator('.row[data-key="u0"] .user-md').count(), 0, 'plain text stays plain');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a long Markdown user message is drawn as Markdown, preview, expanded and collapsed; a short one stays plain`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 700});
    try {
      await load(t.page, conversation());
      await t.frame();
      const state = () => t.page.evaluate(() => {
        const u = document.querySelector('.row[data-key="u1"] .node-user');
        const b = u.querySelector('.more-l'), m = u.querySelector('.user-md');
        return {md: !!m, preview: !!(m && m.classList.contains('longp')), plain: !!u.querySelector('.plain-text'),
          h2: !!u.querySelector('h2'), strong: u.querySelector('strong') && u.querySelector('strong').textContent,
          ol: u.querySelectorAll('ol > li').length, table: !!u.querySelector('.md-tbl table'), code: u.querySelector('.cb code') && u.querySelector('.cb code').textContent,
          math: u.querySelectorAll('.katex').length, display: u.querySelectorAll('.math-d .katex-display').length,
          end: /The end of the plan/.test(u.textContent), button: b && b.textContent, expanded: b && b.getAttribute('aria-expanded')};
      });
      const preview = await state();
      assert.deepEqual(preview, {md: true, preview: true, plain: false, h2: true, strong: 'these', ol: 3, table: false, code: null, math: 1, display: 0,
        end: false, button: `Show all ${MD.length} lines`, expanded: 'false'}, 'collapsed: the first lines, as Markdown');

      await t.page.click('.row[data-key="u1"] .more-l');
      await t.frame();
      const open = await state();
      assert.deepEqual(open, {md: true, preview: false, plain: false, h2: true, strong: 'these', ol: 3, table: true, code: 'echo $HOME', math: 2, display: 1,
        end: true, button: 'Show less', expanded: 'true'}, 'expanded: all of it, as Markdown');

      await t.page.click('.row[data-key="u1"] .more-l');
      await t.frame();
      assert.deepEqual(await state(), preview, 'collapsed again');
      await t.page.click('.row[data-key="u1"] .more-l');
      await t.frame();
      assert.deepEqual(await state(), open, 'expanded again');

      // A short message is never Markdown.
      const short = await t.page.evaluate(() => {
        const u = document.querySelector('.row[data-key="u2"] .node-user');
        return {plain: u.querySelector('.plain-text').textContent, md: !!u.querySelector('.user-md, strong, .katex')};
      });
      assert.deepEqual(short, {plain: 'A short one with **stars** and $x$.', md: false});
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
