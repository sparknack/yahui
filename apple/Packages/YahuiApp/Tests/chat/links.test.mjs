// node --test apple/Packages/YahuiApp/Tests/chat/links.test.mjs
// Links are links (they were not shown as links, file links above
// all): web links with a globe, local links (a file on the pane's machine:
// an absolute path, ~/, file:, a path relative to the session's folder)
// with a display; the full address on hover; a click opens a web link in
// the browser, a local file through the host when the machine is this Mac,
// else copies its path; the context menu starts with Copy Link Address.
// URLs a user typed are links too. Other schemes stay text.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
globalThis.marked = require('../../Sources/ChatHost/Resources/Chat/vendor/marked.min.js');
const R = require('../../Sources/ChatHost/Resources/Chat/render.js');

test('what is a link and of which kind', () => {
  assert.deepEqual(R.linkTarget('https://example.com/a?b=1'), {kind: 'web', url: 'https://example.com/a?b=1'});
  assert.equal(R.linkTarget('mailto:x@example.com').kind, 'web');
  assert.deepEqual(R.linkTarget('/Users/me/p/src/main.rs:12'), {kind: 'local', url: '/Users/me/p/src/main.rs:12', path: '/Users/me/p/src/main.rs:12'});
  assert.deepEqual(R.linkTarget('file:///tmp/a%20b.txt'), {kind: 'local', url: 'file:///tmp/a%20b.txt', path: '/tmp/a b.txt'});
  assert.equal(R.linkTarget('src/lib.rs').kind, 'local');
  assert.equal(R.linkTarget('~/notes.md').kind, 'local');
  for (const bad of ['javascript:alert(1)', 'data:text/html,x', 'vbscript:x', '#top', '']) assert.equal(R.linkTarget(bad), null, bad);
  const html = R.mdBlocks('[docs](https://example.com/d) [main.rs](/w/src/main.rs:3) [x](javascript:alert(1))')[0].html;
  assert.match(html, /<a href="https:\/\/example.com\/d" class="lk lk-web"[^>]*title="https:\/\/example.com\/d">docs<\/a>/);
  assert.match(html, /class="lk lk-local"[^>]*data-path="\/w\/src\/main.rs:3"[^>]*>main.rs<\/a>/);
  assert.doesNotMatch(html, /javascript:/i);
  // A user's plain text: URLs linked, trailing punctuation left out, the rest escaped.
  const u = R.linkifyText('see https://a.example/x). <b> and (https://b.example/y_(z))');
  assert.match(u, /href="https:\/\/a.example\/x"/);
  assert.match(u, /href="https:\/\/b.example\/y_\(z\)"/);
  assert.match(u, /&lt;b&gt;/);
});

const text = s => [{type: 'text', body: {text: s}}];
function conversation() {
  return {
    info: {cwd: '/w/proj'},
    items: [
      {id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', blocks: text('Look at https://example.org/issue/7 please')},
      {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, turn_id: 'T1', position: '512', revision: '1',
        blocks: text('See [the docs](https://example.com/docs), [main.rs](/w/proj/src/main.rs:12) and [lib](src/lib.rs#L4).')},
    ],
    turns: [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
  };
}

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: links shown with their icon, full address on hover, opened or copied, Copy Link Address first`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 900, height: 700});
    try {
      await load(t.page, conversation());
      const local = on => t.page.evaluate(on => yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'studio', home: '/w', markHtml: '', machineLocal: on}), on);
      await local(true);
      await t.frame();
      const links = await t.page.evaluate(() => [...document.querySelectorAll('a[data-link]')].map(a => {
        const c = getComputedStyle(a), b = getComputedStyle(a, '::before');
        return {text: a.textContent, kind: a.dataset.kind, title: a.title, color: c.color, underline: c.textDecorationLine,
          icon: (b.webkitMaskImage || b.maskImage || '').includes('svg'), iconW: parseFloat(b.width)};
      }));
      assert.deepEqual(links.map(l => [l.text, l.kind]), [['https://example.org/issue/7', 'web'], ['the docs', 'web'], ['main.rs', 'local'], ['lib', 'local']]);
      for (const l of links) {
        assert.equal(l.underline, 'underline', l.text);
        assert.notEqual(l.color, 'rgb(36, 36, 36)', `${l.text}: link colour, not the text's`);
        assert.ok(l.icon && l.iconW > 0, `${l.text}: an icon`);
      }
      assert.equal(links[1].title, 'https://example.com/docs');
      // Hover: a relative path shows its full path.
      await t.page.hover('a[data-path="src/lib.rs#L4"]');
      assert.equal(await t.page.getAttribute('a[data-path="src/lib.rs#L4"]', 'title'), '/w/proj/src/lib.rs:4');
      // Clicks.
      t.posted.length = 0;
      await t.page.click('text=the docs');
      await t.page.click('a[data-path="/w/proj/src/main.rs:12"]');
      await t.page.click('a[data-path="src/lib.rs#L4"]');
      const opens = () => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'openLink' || m.type === 'copy');
      assert.deepEqual(opens(), [
        {type: 'openLink', url: 'https://example.com/docs', kind: 'web'},
        {type: 'openLink', kind: 'local', url: 'file:///w/proj/src/main.rs', path: '/w/proj/src/main.rs', line: 12},
        {type: 'openLink', kind: 'local', url: 'file:///w/proj/src/lib.rs', path: '/w/proj/src/lib.rs', line: 4},
      ]);
      // A remote machine: the file is not here, its path is copied.
      await local(false);
      await t.frame();
      t.posted.length = 0;
      await t.page.click('a[data-path="/w/proj/src/main.rs:12"]');
      assert.deepEqual(opens(), [{type: 'copy', text: '/w/proj/src/main.rs'}]);
      // The context menu: Copy Link Address first.
      t.posted.length = 0;
      await t.page.click('text=the docs', {button: 'right'});
      const items = await t.page.$$eval('.lkm .r', rs => rs.map(r => r.textContent));
      assert.deepEqual(items, ['Copy Link Address', 'Open Link']);
      await t.page.click('.lkm .r >> nth=0');
      assert.equal(await t.page.locator('.lkm').count(), 0, 'closed after the choice');
      assert.deepEqual(opens(), [{type: 'copy', text: 'https://example.com/docs'}]);
      // A local link on a remote machine: copy only; Esc closes the menu.
      await t.page.click('a[data-path="/w/proj/src/main.rs:12"]', {button: 'right'});
      assert.deepEqual(await t.page.$$eval('.lkm .r', rs => rs.map(r => r.textContent)), ['Copy Link Address']);
      await t.page.keyboard.press('Escape');
      assert.equal(await t.page.locator('.lkm').count(), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
