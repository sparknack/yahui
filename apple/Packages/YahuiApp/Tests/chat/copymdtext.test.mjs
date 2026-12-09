// node --test apple/Packages/YahuiApp/Tests/chat/copymdtext.test.mjs
// Copying a selection as Markdown (copymd.js), the text helpers in plain node: drawn text escaped
// only where Markdown would read it as markup, so the chat's own renderer draws the same text again;
// `my_file` and a lone `$5` keep their spelling; a code span's and a code block's fence is longer
// than any backtick run inside. The walk over the page is checked in copymd.test.mjs.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';

const require = createRequire(import.meta.url);
globalThis.marked = require('../../Sources/ChatHost/Resources/Chat/vendor/marked.min.js');
globalThis.katex = require('../../Sources/ChatHost/Resources/Chat/vendor/katex/katex.min.js');
const R = require('../../Sources/ChatHost/Resources/Chat/render.js');
const C = require('../../Sources/ChatHost/Resources/Chat/copymd.js');

const ENT = {'&amp;': '&', '&lt;': '<', '&gt;': '>', '&quot;': '"'};
/** The text the chat's renderer draws for Markdown (tags removed, entities decoded, spaces collapsed). */
const drawn = md => R.mdBlocks(md).map(b => b.html).join(' ').replace(/<[^>]+>/g, '').replace(/&#(\d+);|&(amp|lt|gt|quot);/g, (m, n) => n ? String.fromCharCode(+n) : ENT[m]).replace(/\s+/g, ' ').trim();
const norm = s => s.replace(/\s+/g, ' ').trim();

test('kept as written where Markdown reads no markup', () => {
  assert.equal(C.escapeText('open my_file.txt now', true), 'open my_file.txt now');
  assert.equal(C.escapeText('it costs $5 today', true), 'it costs $5 today');
  assert.equal(C.escapeText('a [note] here', true), 'a [note] here');
  assert.equal(C.escapeText('2 < 3 & 4', true), '2 < 3 & 4');
});

test('escaped where it would be markup', () => {
  assert.equal(C.escapeText('a*b*c', true), 'a\\*b\\*c');
  assert.equal(C.escapeText('__init__', true), '\\_\\_init\\_\\_');
  assert.equal(C.escapeText('# not a heading', true), '\\# not a heading');
  assert.equal(C.escapeText('3. not a list', true), '3\\. not a list');
  assert.equal(C.escapeText('x\n- not an item', false), 'x\n\\- not an item');
  assert.equal(C.escapeText('[a](b)', true), '[a\\](b)');
  assert.equal(C.escapeText('$x$ and $y$', true), '\\$x\\$ and \\$y\\$');
  assert.equal(C.escapeText('<div> &amp;', true), '\\<div> &amp;amp;');
  assert.equal(C.escapeText('back\\slash \\* end\\', true), 'back\\slash \\\\\\* end\\\\');
  // Mid-line, a run's start is not a line's start.
  assert.equal(C.escapeText('- a', false), '- a');
});

test('escaped text is drawn as the text it came from (random strings)', () => {
  const alphabet = ['a', 'b', ' ', '_', '*', '`', '[', ']', '(', ')', '<', '>', '&', '#', '-', '+', '=', '1', '.', '!', '~', '|', '\\', '$', 'x', ':', '\n', 'amp;', 'é', '\t', '    ', 'www.', 'http://e.co', '@', '1)', '---'];
  let seed = 11;
  const rnd = n => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; };
  for (let k = 0; k < 20000; k++) {
    let s = '';
    for (let i = 1 + rnd(18); i > 0; i--) s += alphabet[rnd(alphabet.length)];
    // Drawn text never starts or ends a paragraph with spaces, and has no blank lines inside one.
    s = s.replace(/\n\s*\n/g, '\n').trim();
    if (!s) continue;
    const md = C.escapeText(s, true);
    assert.equal(drawn(md), norm(s), JSON.stringify({s, md}));
  }
});

test('code fences are longer than any backtick run inside', () => {
  assert.equal(C.codeSpan('a'), '`a`');
  assert.equal(C.codeSpan('a`b'), '``a`b``');
  assert.equal(C.codeSpan('`x'), '`` `x ``');
  assert.equal(C.fence('x\n', 'js'), '```js\nx\n```');
  assert.equal(C.fence('a ``` b', ''), '````\na ``` b\n````');
  for (const s of ['a`b', '``', 'x ` y', '`']) assert.equal(drawn(C.codeSpan(s)), norm(s), s);
});

test('the clipboard HTML: clean marks, raw HTML and unknown links as text, math as MathML', () => {
  const h = R.copyHtml('a **b** $x$ <script>x</script> [l](javascript:alert(1)) [w](https://e.com) ![p](https://e.com/p.png)');
  assert.match(h, /<strong>b<\/strong>/);
  assert.match(h, /<math[^>]*>[\s\S]*<annotation encoding="application\/x-tex">x<\/annotation>/);
  assert.match(h, /&lt;script&gt;/);
  assert.doesNotMatch(h, /javascript:|<img|class="(?!katex)|data-/);
  assert.match(h, /<a href="https:\/\/e.com">w<\/a>/);
  assert.match(h, /<a href="https:\/\/e.com\/p.png">p<\/a>/);
});
