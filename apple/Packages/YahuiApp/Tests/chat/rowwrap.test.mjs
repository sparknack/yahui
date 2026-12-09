// node --test apple/Packages/YahuiApp/Tests/chat/rowwrap.test.mjs
// The conversation's one-line rows (a task's notice, a turn's origin, a
// command, a setting change, a request's record, a status notice), the lines
// under a sent message and the tray's receipt rows stay inside
// the column however long their words: a long
// path and its arguments wrap, breaking inside the path; the mark stays on the
// first line; the time stays at the right edge the other rows' times have.
// In a wide pane and a narrow one. Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

// A task's title as a background command gives it: an absolute script path and its arguments.
const PATH = '/Users/example/projects/demo/scripts/very-long-directory-name/another-long-directory/run-the-nightly-integration-suite.sh';
const CMDLINE = PATH + ' --config=/Users/example/projects/demo/config/integration.yaml --shard=3';
const text = s => [{type: 'text', body: {text: s}}];

function conversation() {
  let p = 0;
  const at = (turn, x) => Object.assign({position: String(++p * 256), revision: '1', created_at: '2026-01-01T10:00:00Z'}, turn ? {turn_id: turn} : {}, x);
  const items = [
    at('T1', {id: 'u1', kind: 'user_message', blocks: text('Run the suite in the background')}),
    at('T1', {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Started.')}),
    // The row under test: the task failed; its title is the command line.
    at('T2', {id: 'n2', kind: 'task_notice', task_id: 'bg1', state: 'failed', title: CMDLINE}),
    at('T2', {id: 'a2', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('The run failed.')}),
    // Its neighbour: a short notice.
    at('T3', {id: 'n3', kind: 'task_notice', task_id: 'bg2', state: 'completed', title: 'make build', summary: {text: 'Built ' + PATH}}),
    at('T3', {id: 'a3', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Built.')}),
    at(null, {id: 'cmd', kind: 'command', name: '!', shell: true, args: CMDLINE}),
    at(null, {id: 'cfg', kind: 'config_change', category: 'model', value: PATH, previous: PATH}),
    at(null, {id: 'rr', kind: 'request_record', request_kind: 'permission', title: CMDLINE, decision: {outcome: 'allowed', label: PATH}}),
    at(null, {id: 'nt', kind: 'notice', level: 'warning', text: 'Could not read ' + PATH}),
  ];
  const turn = (id, origin, n) => ({id, position: String(n * 256), revision: '1', state: 'ended', outcome: 'completed', origin, started_at: '2026-01-01T10:00:00Z'});
  const turns = [
    turn('T1', {kind: 'prompt', item_id: 'u1'}, 1),
    turn('T2', {kind: 'schedule', label: PATH}, 3),
    // A word the page does not know: its label is the line's head.
    turn('T3', {kind: 'webhook', label: CMDLINE}, 5),
  ];
  return {items, turns};
}

/** Every row's box against the column, its time's right edge, the task notice's mark and height. */
const facts = page => page.evaluate(() => {
  const col = document.querySelector('#rows').getBoundingClientRect();
  const tray = document.querySelector('#tray').getBoundingClientRect();
  const one = (e, box) => {
    const b = e.getBoundingClientRect(), t = e.querySelector(':scope > .t');
    return {cls: e.className, text: e.textContent.slice(0, 60), inside: b.left >= box.left - 0.5 && b.right <= box.right + 0.5,
      fits: e.scrollWidth <= e.clientWidth + 1, tRight: t ? t.getBoundingClientRect().right : null, top: b.top, h: b.height};
  };
  const rows = [...document.querySelectorAll('#rows .nl, #rows .yx-notice')].map(e => one(e, col));
  const receipts = [...document.querySelectorAll('#tray .unkb')].map(e => one(e, tray));
  const sent = [...document.querySelectorAll('#rows .unkb')].map(e => one(e, col));
  const notice = document.querySelector('#rows .row[data-key="n2"] .nl') || [...document.querySelectorAll('#rows .nl')].find(n => n.textContent.includes('failed'));
  const ob = notice.getBoundingClientRect(), ic = notice.querySelector('.ic').getBoundingClientRect();
  return {col: {left: col.left, right: col.right}, rows, receipts, sent, notice: {h: ob.height, icTop: ic.top - ob.top, icBottom: ic.bottom - ob.top}};
});

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;
  for (const width of [900, 320]) {
    test(`${engine}: ${width} px: a long path wraps inside the column; the mark on the first line; the times at one right edge`, {skip: sk}, async () => {
      const t = await openPage({engine, width, height: 2000});
      try {
        await load(t.page, conversation());
        // Lines under sent messages and receipt rows in the tray with a long unbroken word.
        await t.page.evaluate(([w, p]) => yahuiChat.setOutbox([
          {command_id: 'c1', kind: 'prompt.submit', text: w, receipt: 'refused', reason: 'other', message: 'Could not write ' + p},
          {command_id: 'c2', kind: 'prompt.submit', text: w, receipt: 'delivered', unconfirmed: 'source_lost'},
          {command_id: 's1', kind: 'agent.interrupt', receipt: 'refused', reason: 'other', message: 'Could not write ' + p},
          {command_id: 'e1', kind: 'agent.edit_queued', receipt: 'pending', unconfirmed: 'source_lost'},
        ]), [PATH, PATH]);
        await t.frame(); await t.frame();
        const f = await facts(t.page);
        assert.ok(f.rows.length >= 8, 'the rows drawn: ' + f.rows.length);
        for (const r of f.rows) assert.ok(r.inside && r.fits, `inside the column: ${JSON.stringify(r)} col ${JSON.stringify(f.col)}`);
        assert.ok(f.receipts.length >= 2, 'the receipt rows drawn');
        for (const r of f.receipts) assert.ok(r.inside && r.fits, `inside the tray: ${JSON.stringify(r)}`);
        assert.equal(f.sent.length, 2, 'the lines under the sent messages drawn');
        for (const r of f.sent) assert.ok(r.inside && r.fits, `inside the column: ${JSON.stringify(r)} col ${JSON.stringify(f.col)}`);
        // The times: one right edge (the neighbouring notice's).
        const edges = f.rows.filter(r => r.tRight != null).map(r => Math.round(r.tRight));
        assert.ok(edges.length >= 7, 'times drawn: ' + edges.length);
        assert.ok(edges.every(x => Math.abs(x - edges[0]) <= 1), 'one right edge: ' + edges.join(' '));
        assert.ok(Math.abs(edges[0] - f.col.right) <= 1, `at the column's right edge: ${edges[0]} vs ${f.col.right}`);
        // That row wraps (more than one line) and its ✕ stays on the first line.
        assert.ok(f.notice.h > 30, 'the failed notice wraps: ' + JSON.stringify(f.notice));
        assert.ok(f.notice.icTop >= 0 && f.notice.icBottom <= 22, 'its mark on the first line: ' + JSON.stringify(f.notice));
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}
