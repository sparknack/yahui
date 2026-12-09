// node --test apple/Packages/YahuiApp/Tests/chat/math.test.mjs
// Math in Markdown, drawn with KaTeX bundled in the page (vendor/katex/):
// `$$…$$` and `\[…\]` display, `\(…\)` and `$…$` inline. A `$…$` only with
// no space inside its dollars, on one line, and no digit after the closing
// one: prices and shell variables stay text. Never in code; `\$` is a dollar;
// `_` and `*` inside math are not emphasis; bad TeX is its source in the
// error colour. Display math scrolls sideways in its own box; colours follow
// the theme; copying a formula copies its TeX. Renderer checks in node; the
// page in Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
globalThis.marked = require('../../Sources/ChatHost/Resources/Chat/vendor/marked.min.js');
globalThis.katex = require('../../Sources/ChatHost/Resources/Chat/vendor/katex/katex.min.js');
const R = require('../../Sources/ChatHost/Resources/Chat/render.js');

const html = s => R.mdBlocks(s).map(b => b.html).join('');
/** The TeX of every formula in rendered HTML, `D:` for display math. */
const formulas = h => [...h.matchAll(/(<span class="math-d">)?<span class="katex(?:-display)?">(?:<span class="katex">)?<span class="katex-mathml">[\s\S]*?<annotation encoding="application\/x-tex">([^<]*)<\/annotation>/g)]
  .map(m => (m[1] ? 'D:' : '') + m[2].replace(/&amp;/g, '&'));
/** The text outside formulas, tags removed. */
const plain = h => h.replace(/<span class="katex[\s\S]*?<\/annotation>[\s\S]*?(?=<\/p>|$)/g, '[math]').replace(/<[^>]+>/g, '');

test('inline and display math become formulas', () => {
  assert.deepEqual(formulas(html('Euler: $e^{i\\pi} + 1 = 0$ and \\(a^2\\).')), ['e^{i\\pi} + 1 = 0', 'a^2']);
  assert.deepEqual(formulas(html('$$\n\\int_0^1 x\\,dx\n$$')), ['D:\\int_0^1 x\\,dx']);
  assert.deepEqual(formulas(html('Text \\[x = y\\] more')), ['D:x = y']);
  assert.deepEqual(formulas(html('In a line $$a+b$$ too')), ['D:a+b']);
  // A display block whose lines look like Markdown (a list item, a heading) stays one formula.
  const aligned = 'So:\n$$\n\\begin{aligned}\na &= b \\\\\n- c &= d\n\\end{aligned}\n$$\nafter';
  assert.deepEqual(formulas(html(aligned)), ['D:\\begin{aligned}\na &= b \\\\\n- c &= d\n\\end{aligned}']);
  assert.match(html(aligned), /<p>after<\/p>/);
  // In a list and a table cell.
  assert.deepEqual(formulas(html('- one $x_1$\n- two $x_2$')), ['x_1', 'x_2']);
  assert.deepEqual(formulas(html('| a | b |\n|---|---|\n| $\\alpha$ | 2 |')), ['\\alpha']);
});

test('prices, shell variables, code and escaped dollars stay text', () => {
  for (const s of ['It costs $5 and $10 today', 'echo $HOME', 'from $ 5 to $ 6', 'a $x $ b', 'total $3$4', 'one $a\nb$ two', '$$ $$', 'cd $HOME/$USER now', 'export PATH=$PATH:$HOME/bin', 'a $x$_y']) {
    assert.deepEqual(formulas(html(s)), [], s);
  }
  assert.equal(plain(html('It costs $5 and $10 today')), 'It costs $5 and $10 today\n');
  assert.equal(plain(html('echo $HOME')), 'echo $HOME\n');
  assert.equal(plain(html('cd $HOME/$USER and $PATH:$HOME')), 'cd $HOME/$USER and $PATH:$HOME\n');
  // Code spans and code blocks.
  const code = html('Run `echo $x$` or `\\(y\\)`.\n\n```sh\necho "$a$" $$b$$\n```\n\n    $$c$$');
  assert.deepEqual(formulas(code), []);
  assert.match(code, /<code>echo \$x\$<\/code>/);
  assert.match(code, /echo &quot;\$a\$&quot; \$\$b\$\$/);
  assert.match(code, /<pre><code>\$\$c\$\$/);
  // An escaped dollar is a dollar; the math after it is still math.
  assert.equal(plain(html('Pay \\$5 and \\$6')), 'Pay $5 and $6\n');
  assert.deepEqual(formulas(html('\\$x$ and $y$')), ['y']);
});

test('underscores and asterisks inside math are not emphasis', () => {
  const a = html('$a_1 + b_1$ and $c_2$ and $x*y*z$');
  assert.deepEqual(formulas(a), ['a_1 + b_1', 'c_2', 'x*y*z']);
  assert.doesNotMatch(a, /<em>|<strong>/);
  // Emphasis around math ends at its own delimiter, not one inside the math.
  const b = html('_see $a_{i}$ here_ and *also $p*q$ there*');
  assert.deepEqual(formulas(b), ['a_{i}', 'p*q']);
  assert.match(b, /<em>see <span class="katex">[\s\S]*<\/span> here<\/em>/);
  assert.match(b, /<em>also <span class="katex">[\s\S]*<\/span> there<\/em>/);
});

test('bad TeX shows its source in the error style', () => {
  const h = html('Broken: $\\frac{1$ and $$\\begin{x}$$');
  const errs = [...h.matchAll(/<span class="katex-error"[^>]*style="color:var\(--danger\)"[^>]*>([^<]*)<\/span>/g)].map(m => m[1]);
  assert.deepEqual(errs, ['\\frac{1', '\\begin{x}']);
});

const text = s => [{type: 'text', body: {text: s}}];
const turns = [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}];
const answer = (id, s, pos) => ({id, kind: 'assistant_message', phase: 'answer', final: true, turn_id: 'T1', position: String(pos), revision: '1', blocks: text(s)});
const WIDE = Array.from({length: 40}, (_, i) => `x_{${i}}`).join(' + ');

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: math drawn by KaTeX offline, text stays text, errors marked, display math scrolls in its box, theme colours, TeX copied`,
    {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
      const t = await openPage({engine, width: 600});
      const remote = [];
      t.page.on('request', r => { if (!/^(file|data|blob|about):/.test(r.url())) remote.push(r.url()); });
      try {
        await load(t.page, {turns, items: [
          answer('a1', 'Inline $a_1 + b_1$ here.\n\n$$\n\\sum_{k=1}^{n} k = \\frac{n(n+1)}{2}\n$$', 256),
          answer('a2', 'It costs $5 and $10; see `$HOME` and $HOME, $HOME/$USER and $PATH:$HOME.\n\n```\necho $$x$$\n```\n\nPay \\$7.', 512),
          answer('a3', 'Bad: $\\frac{1$', 768),
          answer('a4', `$$${WIDE}$$`, 1024),
        ]});
        await t.frame();
        const row = k => `.row[data-key="${k}"]`;
        // Inline and display math.
        assert.equal(await t.page.locator(`${row('a1')} .katex`).count(), 2);
        assert.equal(await t.page.locator(`${row('a1')} .math-d .katex-display`).count(), 1);
        assert.equal(await t.page.locator(`${row('a1')} em`).count(), 0, 'no emphasis from underscores');
        // KaTeX's fonts load from the bundle.
        await t.page.evaluate(() => document.fonts.ready);
        assert.equal(await t.page.evaluate(() => document.fonts.check('16px KaTeX_Main')), true, 'KaTeX_Main loaded');
        // Not math.
        assert.equal(await t.page.locator(`${row('a2')} .katex`).count(), 0);
        const a2 = await t.page.textContent(row('a2'));
        for (const s of ['It costs $5 and $10', '$HOME', '$HOME/$USER', '$PATH:$HOME', 'echo $$x$$', 'Pay $7.']) assert.ok(a2.includes(s), s);
        // Bad TeX: its source, in the danger colour.
        const err = await t.page.evaluate(sel => {
          const e = document.querySelector(sel + ' .katex-error');
          const probe = document.createElement('span');
          probe.style.color = 'var(--danger)';
          document.body.appendChild(probe);
          const want = getComputedStyle(probe).color;
          probe.remove();
          return e && {text: e.textContent, color: getComputedStyle(e).color, want};
        }, row('a3'));
        assert.equal(err.text, '\\frac{1');
        assert.equal(err.color, err.want);
        // A wide formula scrolls inside its own box; the message and the page do not widen.
        const wide = await t.page.evaluate(sel => {
          const box = document.querySelector(sel + ' .math-d'), msg = document.querySelector(sel + ' .ans');
          return {scrolls: box.scrollWidth > box.clientWidth + 10, overflow: getComputedStyle(box).overflowX,
            inMsg: box.getBoundingClientRect().right <= msg.getBoundingClientRect().right + 1,
            page: document.documentElement.scrollWidth <= innerWidth};
        }, row('a4'));
        assert.deepEqual(wide, {scrolls: true, overflow: 'auto', inMsg: true, page: true});
        // Colours follow the theme: the formula is in the message's text colour, light and dark.
        for (const theme of ['light', 'dark']) {
          await t.page.evaluate(th => yahuiChat.setTheme(th), theme);
          await t.frame();
          const c = await t.page.evaluate(sel => ({k: getComputedStyle(document.querySelector(sel + ' .katex')).color, m: getComputedStyle(document.querySelector(sel + ' .ans')).color}), row('a1'));
          assert.equal(c.k, c.m, theme);
        }
        // Copying a selected formula copies its TeX.
        const copied = await t.page.evaluate(sel => {
          const k = document.querySelector(sel + ' .katex');
          const r = document.createRange();
          r.selectNode(k);
          getSelection().removeAllRanges();
          getSelection().addRange(r);
          const dt = new DataTransfer();
          k.dispatchEvent(new ClipboardEvent('copy', {clipboardData: dt, bubbles: true, cancelable: true}));
          return dt.getData('text/plain');
        }, row('a1'));
        assert.equal(copied, '$a_1 + b_1$');
        assert.deepEqual(remote, [], 'no network');
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
}
