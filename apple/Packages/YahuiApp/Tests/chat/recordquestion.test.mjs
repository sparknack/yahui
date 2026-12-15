// node --test apple/Packages/YahuiApp/Tests/chat/recordquestion.test.mjs
// A question only the record shows (03.03 §6): the terminal waits at a dialog the source cannot read,
// and the record's turn has one open question call. The request is of kind `question`, its questions
// from the record (one question: that question's options as the request's own; several: none), answered
// in the terminal (`unavailable: answer_in_terminal`, `unavailable_detail: unknown_dialog`, no
// `answer_by`). The card shows every question in the request's order, its header over its text and its
// choices with their descriptions to read (a question of several choices the same way), lined up with the
// reason; nothing that sends an answer, the reason in words and Open terminal. Long words wrap inside the card and many
// choices scroll inside it; light and dark draw it in the page's tokens. YAHUI_SHOTS=<dir> saves the card
// of several questions in each scheme and the page of the long question at each size. Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, firstMessage, skip, skipWebKit} from './pagekit.mjs';

const question = (i, header, text, options, multi = false) => ({id: `q${i}`, header, text, multi_select: multi, allows_text: true,
  options: options.map(([label, description], j) => ({id: `q${i}o${j}`, label, description}))});
const colour = question(0, 'Colour', 'Which colour should the banner use?', [['Red', 'Warm'], ['Green', 'Calm']]);
const output = question(0, 'Output', 'Where should verbose output go?', [['stderr', 'Keeps stdout clean for pipes'], ['stdout', 'Mixed with the normal output']]);
const levels = question(1, 'Levels', 'Should -v repeat for more detail?', [['No, one level', 'Only -v'], ['Yes, -vv adds debug output', '-v for steps, -vv for debug output']]);
const formats = question(2, 'Formats', 'Which formats should the log take?', [['JSON', 'One object per line'], ['Plain text', 'As the terminal shows it'], ['CSV', 'For a spreadsheet']], true);
const fromRecord = (questions, options) => ({id: 'rq_rec', kind: 'question', created_at: '2026-01-01T00:00:01Z', tool_call: 'tc:ask', blocking: true,
  options, questions, unavailable: 'answer_in_terminal', unavailable_detail: 'unknown_dialog'});
const one = fromRecord([colour], colour.options.map(o => Object.assign({kind: 'submit'}, o)));
const several = fromRecord([output, levels, formats], []);
// A long question and many choices: a word longer than the card, and a question of twelve choices.
const LONG = 'logs_folder_for_the_verbose_output_of_every_single_run_kept_for_a_week.log';
const long = fromRecord([
  question(0, 'Output', `Where should the output of ${LONG} go?`, [['stderr', 'Keeps stdout clean for pipes'], [LONG, `A file of its own: ${LONG}`]]),
  question(1, 'Level', 'How much should each run write?', Array.from({length: 12}, (_, j) => [`Level ${j + 1}`, `What level ${j + 1} adds, in one line`])),
  formats,
], []);
const live = r => ({activity: {state: 'waiting'}, requests: [r], queue: [], schedules: [], settings: [], tasks: []});
const caps = {available: [], unavailable: {'prompt.submit': 'at_terminal_prompt', 'request.answer': 'answer_in_terminal'}};
const conv = r => ({...firstMessage(), live: live(r), capabilities: caps, agentName: 'Claude Code', provider: 'claude'});
const posts = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m);
const answers = t => posts(t).filter(m => m.type === 'answer');
const SENDS = '[role="radio"], [role="checkbox"], .yx-choice, textarea, input, [data-act="pick"], [data-act="qpick"], [data-act="submit"], [data-act="answer"]';
const REASON = "Answer in the terminal: Yahui doesn't know this dialog";
const CARD = '#dock-activity .yx-card.req';

/** Each question block as drawn: [header, text, [[label, description], …]]. */
const blocks = card => card.locator('.yx-q').evaluateAll(bs => bs.map(b => {
  const lg = b.querySelector('.legend'), h = lg && lg.querySelector('.yq-h');
  return [h ? h.textContent : null, lg ? lg.lastChild.textContent : null,
    [...b.querySelectorAll('li')].map(l => [l.firstChild.textContent, l.querySelector('small') ? l.querySelector('small').textContent : null])];
}));
const drawn = q => [q.header, q.text, q.options.map(o => [o.label, o.description])];
/** How each block looks: its legend, header, list and description. */
const looks = card => card.locator('.yx-q').evaluateAll(bs => bs.map(b => {
  const s = (el, ...ks) => el ? ks.map(k => getComputedStyle(el)[k]).join(' ') : null;
  return {ro: b.classList.contains('ro'), legend: s(b.querySelector('.legend'), 'fontWeight', 'fontSize', 'color', 'marginBottom'),
    header: s(b.querySelector('.yq-h'), 'display', 'fontWeight', 'fontSize', 'color'),
    list: s(b.querySelector('ul'), 'listStyleType', 'paddingLeft', 'color', 'cursor'), choice: s(b.querySelector('li'), 'paddingTop', 'paddingBottom'),
    description: s(b.querySelector('li small'), 'display', 'fontSize', 'color')};
}));

/** The card answered in the terminal: nothing on it sends an answer (a click anywhere on it sends none),
 * its reason in words without a code, and Open terminal, which opens the terminal. */
async function inTerminal(t, card) {
  assert.equal(await card.count(), 1);
  assert.match(await card.getAttribute('class'), /\bro\b/, 'drawn flat, as a card answered in the terminal');
  assert.match(await card.locator('.yx-kicker').innerText(), /Claude Code is asking/);
  assert.equal(await card.locator(SENDS).count(), 0, 'no control that answers');
  assert.deepEqual(await card.locator('button').evaluateAll(bs => bs.map(b => b.dataset.act)), ['open-terminal'], 'its only button opens the terminal');
  assert.equal(await card.locator('.ronote .tx').innerText(), REASON);
  assert.equal(await card.locator('.ronote .code').count(), 0, 'a reason with words of its own: no code');
  const left = await card.evaluate(c => { const x = el => el.getBoundingClientRect().left; return {reason: x(c.querySelector('.ronote')), questions: [...c.querySelectorAll('.yx-q')].map(x)}; });
  assert.ok(left.questions.length > 0 && left.questions.every(q => Math.abs(q - left.reason) < 0.6), `the questions line up with the reason: ${JSON.stringify(left)}`);
  for (const el of await card.locator('.yx-q, .yx-q li, .ronote .tx, .yx-kicker').all()) await el.click();
  await t.frame();
  assert.equal(answers(t).length, 0, 'a click on the card sends no answer');
  await card.locator('[data-act="open-terminal"]').click();
  await t.frame();
  assert.equal(posts(t).filter(m => m.type === 'openTerminal').length, 1);
  assert.equal(answers(t).length, 0);
}

for (const engine of ['chromium', 'webkit']) {
  const skipped = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: one question: its header, text and choices to read, no answer that sends, the reason, Open terminal`, {skip: skipped}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conv(one));
      await t.frame();
      const card = t.page.locator(CARD);
      assert.deepEqual(await blocks(card), [drawn(colour)]);
      await inTerminal(t, card);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: several questions: each in the request's order, drawn as the one question is, several choices the same way; no answer that sends, the reason, Open terminal`, {skip: skipped}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conv(one));
      await t.frame();
      const [oneLook] = await looks(t.page.locator(CARD));
      await load(t.page, conv(several));
      await t.frame();
      const card = t.page.locator(CARD);
      assert.deepEqual(await blocks(card), [output, levels, formats].map(drawn));
      assert.deepEqual(await looks(card), [oneLook, oneLook, oneLook], 'every block looks as the one question does');
      assert.equal(oneLook.ro, true);
      assert.equal(await card.locator('fieldset, [role="radiogroup"]').count(), 0, 'lists to read, not the form');
      await inTerminal(t, card);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  for (const [width, height] of [[320, 600], [800, 480]]) {
    test(`${engine}: ${width} × ${height}: a long question and many choices: the words wrap inside the card, the questions scroll, the reason and Open terminal stay on the screen`, {skip: skipped}, async () => {
      const t = await openPage({engine, width, height});
      try {
        await load(t.page, conv(long));
        await t.frame();
        if (process.env.YAHUI_SHOTS) await t.page.screenshot({path: `${process.env.YAHUI_SHOTS}/record-questions-${engine}-${width}x${height}.png`});
        const m = await t.page.evaluate(sel => {
          const card = document.querySelector(sel), c = card.getBoundingClientRect(), cs = getComputedStyle(card);
          const inner = c.right - parseFloat(cs.borderRightWidth) - parseFloat(cs.paddingRight) + 0.5;
          // Nothing past the card's inner edge, and no text wider than its own box (cut by the scrolling list).
          const over = [...card.querySelectorAll('.yx-q, .legend, li, li small')].filter(x => x.getBoundingClientRect().right > inner || x.scrollWidth > x.clientWidth + 1).map(x => x.className || x.tagName);
          const box = el => { const r = el.getBoundingClientRect(); return {top: r.top, bottom: r.bottom, left: r.left, right: r.right}; };
          const list = card.querySelector('.yq-all'), ls = getComputedStyle(list), first = card.querySelectorAll('.yx-q')[0].querySelectorAll('li');
          return {over, scroll: card.scrollWidth - card.clientWidth, short: first[0].getBoundingClientRect().height, long: first[1].getBoundingClientRect().height,
            list: {client: list.clientHeight, scroll: list.scrollHeight, content: list.clientHeight - parseFloat(ls.paddingTop) - parseFloat(ls.paddingBottom), sideways: list.scrollWidth - list.clientWidth}, h: innerHeight, w: innerWidth,
            card: box(card), kicker: box(card.querySelector('.yx-kicker')), term: box(card.querySelector('[data-act="open-terminal"]')), note: box(card.querySelector('.ronote'))};
        }, CARD);
        assert.deepEqual(m.over, [], JSON.stringify(m));
        assert.ok(m.scroll <= 1 && m.list.sideways <= 1, `nothing wider than the card or its list: ${JSON.stringify(m)}`);
        if (width < 400) assert.ok(m.long > m.short, `the long label wraps: ${JSON.stringify(m)}`);
        assert.ok(m.list.scroll > m.list.client && m.list.content <= m.h / 2 + 0.5,`the questions scroll inside the card past half the pane: ${JSON.stringify(m)}`);
        assert.ok(m.card.left >= 0 && m.card.right <= m.w + 0.5, `the card fits the pane: ${JSON.stringify(m)}`);
        assert.ok(m.kicker.top >= 0 && m.note.bottom <= m.h, `the kicker and the reason on the screen: ${JSON.stringify(m)}`);
        assert.ok(m.term.left >= m.card.left && m.term.right <= m.card.right && m.term.top >= 0 && m.term.bottom <= m.h, `Open terminal whole: ${JSON.stringify(m)}`);
        // The last choice is reached by scrolling the questions.
        const last = t.page.locator(`${CARD} .yx-q`).last().locator('li').last();
        await last.scrollIntoViewIfNeeded();
        const l = await last.evaluate(x => { const r = x.getBoundingClientRect(), a = x.closest('.yq-all').getBoundingClientRect(); return {top: r.top, bottom: r.bottom, listTop: a.top, listBottom: a.bottom}; });
        assert.ok(l.top >= l.listTop - 0.5 && l.bottom <= l.listBottom + 0.5, JSON.stringify(l));
        assert.equal(await last.innerText(), 'CSV\nFor a spreadsheet');
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  test(`${engine}: light and dark: the card of several questions in the page's tokens`, {skip: skipped}, async () => {
    // Tall enough that the questions do not scroll.
    const t = await openPage({engine, width: 640, height: 1100});
    const shots = process.env.YAHUI_SHOTS;
    try {
      const seen = {};
      for (const scheme of ['light', 'dark']) {
        // The host sets both: the system appearance and the page's theme.
        await t.page.emulateMedia({colorScheme: scheme});
        await t.page.evaluate(s => yahuiChat.setTheme(s), scheme);
        await load(t.page, conv(several));
        await t.frame();
        const card = t.page.locator(CARD);
        const m = await card.evaluate(c => {
          // A token as the page resolves it in the card.
          const token = name => { const p = document.createElement('i'); p.style.color = `var(${name})`; c.appendChild(p); const v = getComputedStyle(p).color; p.remove(); return v; };
          const st = (el, k) => getComputedStyle(el)[k];
          return {text: token('--text'), secondary: token('--secondary'), line: token('--line'),
            legend: [...c.querySelectorAll('.yx-q .legend')].map(x => st(x, 'color')), header: [...c.querySelectorAll('.yq-h')].map(x => st(x, 'color')),
            choices: [...c.querySelectorAll('.yx-ro-opts li, .yx-ro-opts li small')].map(x => st(x, 'color')),
            rule: [...c.querySelectorAll('.yx-q + .yx-q')].map(x => st(x, 'borderTopColor')), reason: st(c.querySelector('.ronote'), 'color'), border: st(c, 'borderTopStyle'),
            scrolls: c.querySelector('.yq-all').scrollHeight > c.querySelector('.yq-all').clientHeight};
        });
        assert.equal(m.scrolls, false);
        assert.ok(m.legend.length === 3 && m.legend.every(x => x === m.text), `the questions in --text: ${JSON.stringify(m)}`);
        assert.ok(m.header.length === 3 && m.header.every(x => x === m.secondary), `the headers in --secondary: ${JSON.stringify(m)}`);
        assert.ok(m.choices.length === 14 && m.choices.every(x => x === m.secondary), `the choices and their descriptions in --secondary: ${JSON.stringify(m)}`);
        assert.ok(m.rule.length === 2 && m.rule.every(x => x === m.line), `the line between questions in --line: ${JSON.stringify(m)}`);
        assert.equal(m.reason, m.secondary);
        assert.equal(m.border, 'dashed');
        seen[scheme] = m;
        if (shots) await card.screenshot({path: `${shots}/record-questions-${engine}-${scheme}.png`});
      }
      assert.notEqual(seen.light.text, seen.dark.text, 'the dark tokens are not the light ones');
      assert.notEqual(seen.light.secondary, seen.dark.secondary);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
