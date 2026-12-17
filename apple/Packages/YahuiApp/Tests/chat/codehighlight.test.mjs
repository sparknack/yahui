import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {readFileSync} from 'node:fs';
import vm from 'node:vm';
const require = createRequire(import.meta.url);
const base = '../../Sources/ChatHost/Resources/Chat/';
globalThis.marked = require(base + 'vendor/marked.min.js');
vm.runInThisContext(readFileSync(new URL(base + 'vendor/highlight.min.js', import.meta.url), 'utf8'));
const R = require(base + 'render.js');
const render = (language, code) => R.mdBlocks('```' + language + '\n' + code + '\n```').map(b => b.html).join('');

test('explicit language and its aliases receive syntax spans', () => {
  for (const lang of ['javascript', 'js', 'JavaScript']) assert.match(render(lang, 'const answer = 42;'), /hljs-keyword/);
  assert.match(render('python', 'def hello(name):\n    return "Hi " + name'), /hljs-keyword/);
});
test('missing, plain text and unknown languages never trigger detection', () => {
  for (const lang of ['', 'text', 'plaintext', 'not-a-language', 'html-preview']) assert.doesNotMatch(render(lang, 'const answer = 42;'), /hljs-/);
});
test('markup in code stays escaped, including fallback and long blocks', () => {
  const code = '<script>alert("x")</script>';
  for (const lang of ['html', '', 'unknown']) assert.doesNotMatch(render(lang, code), /<script>/);
  const long = 'const x = 1;\n'.repeat(3000);
  assert.doesNotMatch(render('js', long), /hljs-/);
  assert.match(render('js', long), /const x = 1/);
});
test('unfinished fences and a missing highlighter remain renderable', () => {
  assert.match(R.mdBlocks('```python\ndef foo(').map(b => b.html).join(''), /hljs-keyword/);
  const library = globalThis.YahuiCode;
  try {
    globalThis.YahuiCode = undefined;
    assert.match(render('python', 'print("<safe>")'), /&lt;safe&gt;/);
  } finally { globalThis.YahuiCode = library; }
});
