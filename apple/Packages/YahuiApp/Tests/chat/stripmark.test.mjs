// node --test apple/Packages/YahuiApp/Tests/chat/stripmark.test.mjs
// The leading mark of a collapsed strip above the composer (background
// tasks: the spinner while a task runs, the green ✓ when none does) keeps
// its whole size however long the strip's detail (the task titles) is.
// It was a flex item that shrank with the detail, so a long list of titles
// squashed the spinner into a thin tilted ellipse and cut the ✓ to a green
// sliver at the pill's left edge.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const TITLES = ['npm run watch -- --project packages/web --mode development', 'cargo test --workspace --all-features -- --nocapture',
  'python3 scripts/long_benchmark.py --rounds 40 --out results/bench.json', 'tail -f logs/server.log | grep --line-buffered ERROR',
  'docker compose up --build api worker scheduler', 'make -C docs html SPHINXOPTS="-W --keep-going"', 'go test ./... -run TestIntegration -count=1'];
const task = (i, state) => ({id: 'bg' + i, kind: 'background_shell', state, title: TITLES[i], background: true, started_at: '2026-01-01T10:00:00Z'});
const live = states => ({activity: {state: 'working'}, requests: [], queue: [], schedules: [], settings: [], tasks: states.map((s, i) => task(i, s))});
const CASES = {
  // Some running, some finished: the spinner.
  running: ['running', 'completed', 'running', 'failed', 'completed', 'running', 'completed'],
  // None running (a failed and a stopped one among them): the ✓.
  done: ['completed', 'completed', 'failed', 'completed', 'stopped', 'completed', 'completed'],
};

for (const engine of ['chromium', 'webkit']) {
  for (const scheme of ['dark', 'light']) {
    for (const width of [800, 420]) {
      test(`${engine}, ${scheme}, ${width} px: the collapsed background strip's mark keeps its size`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
        const t = await openPage({engine, width});
        try {
          // The host sets both: the system appearance and the page's theme.
          await t.page.emulateMedia({colorScheme: scheme});
          await t.page.evaluate(s => yahuiChat.setTheme(s), scheme);
          const wrong = [];
          for (const [name, states] of Object.entries(CASES)) {
            await load(t.page, {items: [], turns: [], live: live(states), provider: 'claude', agentName: 'Claude Code'});
            await t.frame();
            const r = await t.page.evaluate(() => {
              const bar = document.querySelector('#dock-activity .tb[data-act="strip"]');
              const mark = bar && bar.firstElementChild;
              const icon = bar && bar.querySelector('.ki');
              const dt = bar && bar.querySelector('.dt');
              // Layout boxes (offset*: the spinner turns, so its bounding rect would follow the turn).
              return bar && {expanded: bar.getAttribute('aria-expanded'), text: bar.querySelector('b').textContent, cls: mark.className,
                w: mark.offsetWidth, h: mark.offsetHeight, right: mark.offsetLeft + mark.offsetWidth, clipped: mark.scrollWidth > mark.clientWidth,
                iconLeft: icon.offsetLeft, iconW: icon.offsetWidth, detailCut: dt.scrollWidth > dt.clientWidth};
            });
            assert.ok(r, `${name}: the background strip is drawn`);
            assert.equal(r.expanded, 'false', `${name}: collapsed`);
            assert.equal(r.text, '7 tasks');
            assert.ok(r.detailCut, `${name}: the titles are longer than the strip (the case that squeezed the mark)`);
            if (name === 'running') {
              assert.equal(r.cls, 'yx-spin', 'running: the spinner leads');
              // A ring: as wide as it is tall, at its full size.
              if (r.w !== r.h || r.w < 12) wrong.push(`running: the spinner is ${r.w} x ${r.h} px, not a full round ring`);
            } else {
              assert.equal(r.cls, 'ok', 'none running: the ✓ leads');
              // A text glyph: its whole width shown, not cut by its own box.
              if (r.clipped || r.w < 6) wrong.push(`none running: the ✓ is cut to ${r.w} px`);
            }
            if (r.iconW !== 13) wrong.push(`${name}: the icon is ${r.iconW} px`);
            if (r.right > r.iconLeft) wrong.push(`${name}: the mark overlaps the icon`);
          }
          assert.deepEqual(wrong, []);
          assert.deepEqual(t.errors, []);
        } finally { await t.browser.close(); }
      });
    }
  }
}
