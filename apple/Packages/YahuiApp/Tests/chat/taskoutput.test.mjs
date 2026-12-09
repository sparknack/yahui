// node --test apple/Packages/YahuiApp/Tests/chat/taskoutput.test.mjs
// Background tasks in the dock (`live.tasks`): a task's output file
// (`Task.output`) is an Output link on its row that reads the file into the
// viewer; a monitor's last event (`Task.last_event`) is the line under its
// title, and with one task the strip says it after the title. Constructed
// protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const ago = s => new Date(Date.now() - s * 1000).toISOString();
const dev = {id: 'bg2', kind: 'background_shell', state: 'running', title: 'make serve', started_at: ago(600), output: {id: 'task-out-1', version: '3', size: 26, mime: 'text/plain'}};
const ci = {id: 'mon1', kind: 'monitor', state: 'running', title: 'Watch CI', started_at: ago(900), last_event: 'check "build" passed'};
const live = tasks => ({activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks});
const posts = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m);

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: a task's output opens in the viewer; a monitor's last event is said`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: [], turns: [], live: live([ci])});
      await t.frame();
      const strip = t.page.locator('#dock-activity .tb[data-target="work"] .dt');
      assert.equal(await strip.textContent(), 'Watch CI · check "build" passed', 'one task: its last event after its title');

      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live([dev, ci]));
      await t.frame();
      assert.equal(await strip.textContent(), 'make serve', 'several: the first running one');
      await t.page.evaluate(() => yahuiChat.act('strip', 'work'));
      await t.frame();
      const rows = await t.page.locator('#dock-activity .sarow').evaluateAll(rs => rs.map(r => ({
        title: r.querySelector('b').textContent, sub: r.querySelector('small').textContent, tip: r.querySelector('small').title,
        out: r.querySelector('.sa-out') && r.querySelector('.sa-out').textContent,
      })));
      assert.deepEqual(rows, [
        {title: 'make serve', sub: 'Background shell', tip: 'Background shell', out: 'Output'},
        {title: 'Watch CI', sub: 'Monitor · check "build" passed', tip: 'Monitor · check "build" passed', out: null},
      ]);

      await t.page.locator('#dock-activity .sa-out').click();
      await t.frame();
      const reads = posts(t).filter(m => m.type === 'readContent');
      assert.equal(reads.length, 1);
      assert.equal(reads[0].id, 'task-out-1');
      assert.equal(reads[0].version, '3');
      assert.equal(await t.page.locator('#viewer').isHidden(), false, 'the viewer is open');
      assert.equal(await t.page.locator('#viewer .vw-hd b').textContent(), 'Output');
      await t.page.evaluate(req => yahuiChat.content(req, {text: 'ready on :3000\nGET / 200', nextOffset: 26, eof: true}), reads[0].req);
      await t.frame();
      assert.match(await t.page.locator('#viewer .vw-lines').textContent(), /ready on :3000[\s\S]*GET \/ 200/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
