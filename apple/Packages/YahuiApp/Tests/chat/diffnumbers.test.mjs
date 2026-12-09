// node --test apple/Packages/YahuiApp/Tests/chat/diffnumbers.test.mjs
// Line numbers of a diff (FileChange.diff, 03.03 §5): only from a hunk header
// that gives them. A hunk without them (`@@` alone or with its context, as
// Codex's apply_patch writes it and as the source writes an edit whose place
// in the file the record does not give) and lines before any header are drawn
// without numbers, never counted from 0. Shown on the request card (a pending
// edit) at 320 px. Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
const ago = s => new Date(Date.now() - s * 1000).toISOString();

function edit(op, diff) {
  const path = '/Users/example/demo/notes/cli.py';
  const items = [
    {id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', created_at: ago(5), blocks: text('Add a flag')},
    {id: 'c1', kind: 'tool_call', turn_id: 'T1', position: '512', revision: '1', name: 'edit', tool_kind: 'edit', state: 'running', call_id: 'c1', locations: [],
      display: {type: 'diff', files: [{path, op, added: (diff.match(/^\+(?!\+\+)/mg) || []).length, removed: (diff.match(/^-(?!--)/mg) || []).length, diff: {text: diff}}]}},
  ];
  const request = {id: 'rq1', kind: 'permission', title: 'Pending edit', tool_call: 'c1', subject: {paths: [path]},
    options: [{id: 'o1', label: 'Yes', kind: 'allow_once'}, {id: 'o2', label: 'No', kind: 'reject_once'}]};
  return {items, turns: [{id: 'T1', position: '256', revision: '1', state: 'running', started_at: ago(5)}],
    live: {activity: {state: 'working', since: ago(5)}, requests: [request], queue: [], schedules: [], settings: [], tasks: []},
    capabilities: {available: ['request.answer'], unavailable: {'prompt.submit': 'request_pending'}}};
}

/** The card's diff rows: [kind, old number, new number, text]; a hunk row: ['hunk', its text]. */
const rows = page => page.evaluate(() => [...document.querySelectorAll('#dock-activity .yx-card.req .yx-diff tr')].map(tr =>
  tr.classList.contains('hunk') ? ['hunk', tr.textContent] : [tr.className || 'ctx', ...[...tr.cells].filter((c, i) => i !== 2).map(c => c.textContent)]));

const H = '--- a/Users/example/demo/notes/cli.py\n+++ b/Users/example/demo/notes/cli.py\n';

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: diff line numbers come only from a hunk header that gives them`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 320, height: 800});
    try {
      const show = async (op, diff) => { await load(t.page, edit(op, diff)); await t.frame(); return rows(t.page); };

      // Lines with no header at all: no numbers (they were 0, 1, 2…).
      assert.deepEqual(await show('add', '+day,week,done\n+2026-11-16,47,3\n'),
        [['hunk', 'New file'], ['add', '', '', 'day,week,done'], ['add', '', '', '2026-11-16,47,3']]);
      // A new file with its header: numbered from 1.
      assert.deepEqual(await show('add', '@@ -0,0 +1,2 @@\n+day,week,done\n+2026-11-16,47,3\n'),
        [['hunk', 'New file'], ['hunk', '@@ -0,0 +1,2 @@'], ['add', '', '1', 'day,week,done'], ['add', '', '2', '2026-11-16,47,3']]);
      // An edit whose place the record does not give: `@@` alone, no numbers and no empty hunk row.
      assert.deepEqual(await show('modify', H + '@@\n+    parser.add_option("-v")\n'),
        [['add', '', '', '    parser.add_option("-v")']]);
      // The place given: the file's own numbers.
      assert.deepEqual(await show('modify', H + '@@ -8,1 +8,2 @@\n     parser.add_option("--limit")\n+    parser.add_option("-v")\n'),
        [['hunk', '@@ -8,1 +8,2 @@'], ['ctx', '8', '8', '    parser.add_option("--limit")'], ['add', '', '9', '    parser.add_option("-v")']]);
      // apply_patch hunks: their context shown, no numbers; a later bare `@@` still separates.
      assert.deepEqual(await show('modify', '@@ def main\n-x\n+y\n@@\n z\n'),
        [['hunk', 'def main'], ['del', '', '', 'x'], ['add', '', '', 'y'], ['hunk', '⋯'], ['ctx', '', '', 'z']]);
      // A numbered hunk after an unnumbered one is numbered again.
      assert.deepEqual(await show('modify', '@@\n+a\n@@ -3,0 +4,1 @@\n+b\n'),
        [['add', '', '', 'a'], ['hunk', '@@ -3,0 +4,1 @@'], ['add', '', '4', 'b']]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
