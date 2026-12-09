// node --test apple/Packages/YahuiApp/Tests/chat/sessionlinks.test.mjs
// The session's links (`info.links`, `SessionLink`: such as the pull request
// the session opened) in the composer's controls, before the chips: the
// source's label, else its kind in words; web links only, opened like any
// link (the host opens the URL). Gone when the source drops them. In a narrow
// pane the link's mark alone (the label stays for screen readers). Two or
// more: one chip with their count ("7 PRs" when all are pull requests, else
// "3 links"); its popover lists them, each opened like any link. The popover
// opens on hover (a short delay before it closes, so the pointer can move
// into it), on a click or a tap, and by keyboard; Esc and a press outside
// close it. The message box keeps its width however many links there are.
// Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const links = [
  {kind: 'pull_request', url: 'https://git.example.com/example/proj/pull/123', label: '#123'},
  {kind: 'pull_request', url: 'https://example.com/review/7'},
  {kind: 'doc', url: 'file:///Users/example/notes.md', label: 'Notes'},
  {kind: 'other', url: 'javascript:alert(1)', label: 'Bad'},
];
const posts = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m);
async function setUp(engine, width, info, {phone = false} = {}) {
  const t = await openPage({engine, width, height: 700, touch: phone});
  if (phone) {
    await t.page.evaluate(() => new Promise(r => {
      document.getElementById('pane').classList.add('v-body', 'phone');
      document.documentElement.dataset.platform = 'phone';
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
    }));
  }
  await load(t.page, {items: [], turns: [], info, capabilities: {available: ['prompt.submit'], unavailable: {}}});
  await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, canStop: false, sendReason: null, stopReason: ''}));
  await t.frame();
  return t;
}
const drawn = t => t.page.evaluate(() => [...document.querySelectorAll('#composer .mc-links a')].map(a => ({text: a.textContent, link: a.dataset.link, kind: a.dataset.kind})));

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: the session's web links sit before the chips and open in the browser`, {skip: sk}, async () => {
    const t = await setUp(engine, 800, {settings: [{category: 'model', value: 'm1', label: 'Model One'}], links: [links[1]]});
    try {
      assert.deepEqual(await drawn(t), [{text: 'Pull request', link: 'https://example.com/review/7', kind: 'web'}], 'no label: its kind in words');
      await t.page.evaluate(l => yahuiChat.apply({header: {info: {settings: [{category: 'model', value: 'm1', label: 'Model One'}], links: l}}}), [links[0], links[2], links[3]]);
      await t.frame();
      assert.deepEqual(await drawn(t), [{text: '#123', link: 'https://git.example.com/example/proj/pull/123', kind: 'web'}], 'web links only: one, inline');
      assert.equal(await t.page.locator('#composer .lk-sum').count(), 0, 'one link: no summary chip');
      const order = await t.page.evaluate(() => [...document.querySelector('#composer .mc-ctl').children].map(c => c.className));
      assert.ok(order.indexOf('mc-links') >= 0 && order.indexOf('mc-links') < order.indexOf('chips-c'), order.join(' '));
      const box = await t.page.locator('#composer .mc-links a').first().boundingBox();
      assert.ok(box && box.width > 20 && box.height > 0, 'drawn: ' + JSON.stringify(box));

      await t.page.locator('#composer .mc-links a').first().click();
      await t.frame();
      assert.deepEqual(posts(t).filter(m => m.type === 'openLink'), [{type: 'openLink', url: 'https://git.example.com/example/proj/pull/123', kind: 'web'}]);

      // The source drops them: gone.
      await t.page.evaluate(() => yahuiChat.apply({header: {info: {settings: [{category: 'model', value: 'm1', label: 'Model One'}]}}}));
      await t.frame();
      assert.deepEqual(await drawn(t), []);
      assert.equal(await t.page.locator('#composer .mc-links').isHidden(), true);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a narrow pane draws the link's mark; its label stays readable to screen readers`, {skip: sk}, async () => {
    const t = await setUp(engine, 320, {links: links.slice(0, 1)});
    try {
      const r = await t.page.evaluate(() => {
        const a = document.querySelector('#composer .mc-links a'), lt = a.querySelector('.lt');
        return {w: a.getBoundingClientRect().width, ltw: lt.getBoundingClientRect().width, text: a.textContent};
      });
      assert.ok(r.w > 0 && r.w < 20, 'the mark alone: ' + r.w);
      assert.ok(r.ltw <= 1, 'the label not drawn: ' + r.ltw);
      assert.equal(r.text, '#123');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// ---------------------------------------------------------------------------
// Two or more links: one chip, its popover.

const prs = n => Array.from({length: n}, (_, i) => ({kind: 'pull_request', url: `https://git.example.com/example/proj/pull/${56430 + i}`, label: '#' + (56430 + i)}));
const CHIP = '#composer .mc-links .lk-sum';
const POP = '.lks';
const popRows = t => t.page.$$eval(`${POP} [data-link]`, as => as.map(a => a.textContent.trim()));
const popOpen = t => t.page.locator(POP).count().then(n => n === 1);
const wait = ms => new Promise(r => setTimeout(r, ms));
const FULL_INFO = {settings: [{category: 'model', value: 'Model-Y'}, {category: 'effort', value: 'high'}], context: {used_tokens: 157000, window_tokens: 272000},
  rate_limits: [{window: '300m', used_percent: 37, resets_at: '2030-01-01T16:00:00Z', observed_at: '2030-01-01T10:00:00Z'}]};

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: seven pull requests: one chip "7 PRs"; its popover lists every one and opens it`, {skip: sk}, async () => {
    const t = await setUp(engine, 1000, {links: prs(7)});
    try {
      assert.deepEqual(await drawn(t), [], 'no inline links');
      assert.equal(await t.page.locator(CHIP).count(), 1);
      assert.equal((await t.page.textContent(CHIP)).trim(), '7 PRs');
      assert.equal(await t.page.getAttribute(CHIP, 'aria-expanded'), 'false');
      await t.page.click(CHIP);
      await t.frame();
      assert.equal(await popOpen(t), true);
      assert.equal(await t.page.getAttribute(CHIP, 'aria-expanded'), 'true');
      assert.deepEqual(await popRows(t), prs(7).map(l => l.label));
      // Above the chip, inside the window.
      const [chip, pop] = [await t.page.locator(CHIP).boundingBox(), await t.page.locator(POP).boundingBox()];
      assert.ok(pop.y + pop.height <= chip.y + 1 && pop.x >= 0 && pop.x + pop.width <= 1000, JSON.stringify({chip, pop}));
      await t.page.click(`${POP} [data-link]:nth-child(3)`);
      await t.frame();
      assert.deepEqual(posts(t).filter(m => m.type === 'openLink'), [{type: 'openLink', url: 'https://git.example.com/example/proj/pull/56432', kind: 'web'}]);
      assert.equal(await popOpen(t), false, 'a link opened: the popover closes');
      // Mixed kinds: "links"; a link without a label shows its address.
      await t.page.evaluate(l => yahuiChat.apply({header: {info: {links: l}}}), [...prs(2), {kind: 'issue', url: 'https://git.example.com/example/proj/issues/9'}, links[2]]);
      await t.frame();
      assert.equal((await t.page.textContent(CHIP)).trim(), '3 links');
      await t.page.click(CHIP);
      await t.frame();
      assert.deepEqual(await popRows(t), ['#56430', '#56431', 'git.example.com/example/proj/issues/9']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the popover opens on hover and stays while the pointer moves into it; a click opens it too and keeps it`, {skip: sk}, async () => {
    const t = await setUp(engine, 1000, {links: prs(7)});
    try {
      const away = await t.page.locator('#composer-input').boundingBox();
      await t.page.hover(CHIP);
      await t.frame();
      assert.equal(await popOpen(t), true, 'hover opens it');
      // Into the popover (through the gap between them): it stays.
      const row = await t.page.locator(`${POP} [data-link]`).first().boundingBox();
      await t.page.mouse.move(row.x + 10, row.y + row.height / 2, {steps: 4});
      await wait(600);
      assert.equal(await popOpen(t), true, 'the pointer in it: it stays');
      // Out of both: it closes after the delay.
      await t.page.mouse.move(away.x + 20, away.y + away.height / 2, {steps: 4});
      await wait(600);
      assert.equal(await popOpen(t), false, 'the pointer left: it closes');
      // A click: open, and it stays when the pointer leaves; a second click closes it.
      await t.page.click(CHIP);
      await t.page.mouse.move(away.x + 20, away.y + away.height / 2, {steps: 4});
      await wait(600);
      assert.equal(await popOpen(t), true, 'opened by a click: it stays');
      await t.page.click(CHIP);
      await t.frame();
      assert.equal(await popOpen(t), false, 'a second click closes it');
      // A press outside closes it.
      await t.page.click(CHIP);
      await t.page.mouse.click(away.x + 20, away.y + away.height / 2);
      await t.frame();
      assert.equal(await popOpen(t), false, 'a press outside closes it');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: phone: a tap opens the popover, a tap on a link opens it`, {skip: sk}, async () => {
    const t = await setUp(engine, 390, {links: prs(7)}, {phone: true});
    try {
      await t.page.tap(CHIP);
      await t.frame();
      assert.equal(await popOpen(t), true, 'a tap opens it');
      await t.page.tap(`${POP} [data-link]:nth-child(2)`);
      await t.frame();
      assert.deepEqual(posts(t).filter(m => m.type === 'openLink'), [{type: 'openLink', url: 'https://git.example.com/example/proj/pull/56431', kind: 'web'}]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: keyboard: Enter opens the popover on its first link, arrows move, Esc closes it back to the chip`, {skip: sk}, async () => {
    const t = await setUp(engine, 1000, {links: prs(3)});
    try {
      const focused = () => t.page.evaluate(() => { const a = document.activeElement; return a.closest('.lks') ? a.textContent.trim() : a.classList.contains('lk-sum') ? 'chip' : a.id || a.tagName; });
      await t.page.focus(CHIP);
      await t.page.keyboard.press('Enter');
      await t.frame();
      assert.equal(await popOpen(t), true);
      assert.equal(await focused(), '#56430');
      await t.page.keyboard.press('ArrowDown');
      assert.equal(await focused(), '#56431');
      await t.page.keyboard.press('ArrowUp');
      await t.page.keyboard.press('ArrowUp');
      assert.equal(await focused(), '#56432', 'wraps');
      await t.page.keyboard.press('Escape');
      await t.frame();
      assert.equal(await popOpen(t), false, 'Esc closes it');
      assert.equal(await focused(), 'chip', 'the keyboard is back on the chip');
      // Space opens it too; Enter on a link opens that link.
      await t.page.keyboard.press(' ');
      await t.frame();
      await t.page.keyboard.press('ArrowDown');
      await t.page.keyboard.press('Enter');
      await t.frame();
      assert.deepEqual(posts(t).filter(m => m.type === 'openLink'), [{type: 'openLink', url: 'https://git.example.com/example/proj/pull/56431', kind: 'web'}]);
      assert.equal(await popOpen(t), false);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // Seven links leave the message box the room one link does: in a narrow pane, a middle one, a wide one
  // and on the phone; the chip is whole and the controls stay inside the composer.
  for (const [width, phone] of [[320, false], [480, false], [1000, false], [390, true]]) {
    test(`${engine}: ${phone ? 'phone' : width + ' px'}: seven links leave the message box its width`, {skip: sk}, async () => {
      const t = await setUp(engine, width, {...FULL_INFO, links: prs(1)}, {phone});
      try {
        const facts = () => t.page.evaluate(() => {
          const ta = document.getElementById('composer-input'), cs = getComputedStyle(ta), box = ta.closest('#composer');
          const ctl = box.querySelector('.mc-ctl'), lk = box.querySelector('.mc-links');
          return {room: ta.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight), linksWhole: lk.scrollWidth <= lk.clientWidth + 1,
            ctlInside: ctl.getBoundingClientRect().right <= box.getBoundingClientRect().right + 0.5};
        });
        await t.frame();
        const one = await facts();
        await t.page.evaluate(l => yahuiChat.apply({header: {info: l}}), {...FULL_INFO, links: prs(7)});
        await t.frame(); await t.frame();
        const seven = await facts();
        const msg = JSON.stringify({one, seven});
        assert.ok(seven.room >= one.room - 0.5, 'the box keeps its room: ' + msg);
        assert.ok(seven.linksWhole && seven.ctlInside, 'the chip whole, the controls inside: ' + msg);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}
