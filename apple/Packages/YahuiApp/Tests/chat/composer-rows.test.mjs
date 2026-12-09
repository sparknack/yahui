// node --test apple/Packages/YahuiApp/Tests/chat/composer-rows.test.mjs
// The Mac composer's rows (two lines with the controls on the last one
// made the box shorter than one line with the controls on their own row, the controls crammed against
// the text and the border, and the text's left inset differed). The box is counted in rows: a text
// line is a row, and the controls on their own row are one more; the controls always sit in a row of
// the same height with the same bottom and right insets, so equal rows mean equal heights and typing
// forward never makes the box shorter. YAHUI_SHOTS=<dir> saves a screenshot of each state.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};

async function setUp(engine, width) {
  const t = await openPage({width, height: 700, engine});
  const c = longConversation(2);
  c.info = {settings: [{category: 'model', value: 'gpt-5.5'}, {category: 'effort', value: 'high'}],
    context: {used_tokens: 50000, window_tokens: 200000}};
  c.capabilities = {available: ['prompt.submit', 'setting.set'], unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  return t;
}

async function measure(t, text) {
  const ta = t.page.locator('#composer-input');
  await ta.fill('');
  await ta.click();
  if (text) await t.page.keyboard.insertText(text);
  return geometry(t);
}

// The composer as it is now, after the page has settled.
async function geometry(t) {
  await t.frame();
  await t.frame();
  return t.page.locator('#composer-input').evaluate(el => {
    const box = el.closest('#composer'), b = box.getBoundingClientRect(), cs = getComputedStyle(el);
    const k = box.querySelector('.mc-ctl').getBoundingClientRect(), s = box.querySelector('#composer-send').getBoundingClientRect();
    const r = el.getBoundingClientRect(), lh = parseFloat(cs.lineHeight);
    const lines = Math.round((el.scrollHeight - parseFloat(cs.paddingTop) - parseFloat(cs.paddingBottom)) / lh);
    // The last text line's box (inside the textarea's content box).
    const lastTop = r.top + parseFloat(cs.paddingTop) + (lines - 1) * lh;
    return {boxH: b.height, taH: r.height, lines, below: box.classList.contains('below'), textLeft: r.left + parseFloat(cs.paddingLeft) - b.left,
      ctlBottomInset: b.bottom - k.bottom, ctlRightInset: b.right - k.right, sendRightInset: b.right - s.right, sendBottomInset: b.bottom - s.bottom,
      ctlH: k.height, ctlTop: k.top - b.top, lastTop: lastTop - b.top, lastBottom: lastTop + lh - b.top, lh};
  });
}

// Text of n characters of a word ("aaaa bbbb …") so lines break at spaces.
const words = n => Array.from({length: n}, (_, i) => 'abcdefgh'[i % 8]).join('').replace(/(.{7})./g, '$1 ');

async function rows(engine, width = 700) {
  const t = await setUp(engine, width);
  const shots = process.env.YAHUI_SHOTS;
  try {
    // The longest text that ends before the controls on one line, and the next characters.
    let n = 10;
    for (;;) { const m = await measure(t, words(n + 10)); if (m.below || m.lines > 1) break; n += 10; }
    for (;;) { const m = await measure(t, words(n + 1)); if (m.below || m.lines > 1) break; n += 1; }
    const per = await (async () => { let k = n; for (;;) { const m = await measure(t, words(k + 10)); if (m.lines > 1) return k; k += 10; } })();
    const states = {};
    const take = async (name, text) => {
      states[name] = await measure(t, text);
      if (shots) await t.page.locator('#composer').screenshot({path: `${shots}/composer-${engine}-${name}.png`});
    };
    await take('1-short', 'Fix the tests');
    await take('1-over', words(n + 4));
    // Characters appended one by one across 1-over → 2 lines: the height never goes down.
    let prev = states['1-over'].boxH, k = n + 4, two = null;
    for (; k < per * 2 + 40; k++) {
      const m = await measure(t, words(k));
      assert.ok(m.boxH >= prev - 0.5, `typing forward made the box shorter at ${k}: ${prev} → ${m.boxH} ${JSON.stringify(m)}`);
      prev = m.boxH;
      if (m.lines === 2 && !m.below) { two = k; break; }
    }
    assert.ok(two, 'reached two lines with the controls on the last');
    await take('2-short-last', words(two + 3));
    let long2 = two;
    for (;;) { const m = await measure(t, words(long2 + 1)); if (m.lines !== 2) break; long2 += 1; if (m.below) break; }
    await take('2-long-last', words(long2));
    let three = long2;
    for (;;) { const m = await measure(t, words(three + 1)); three += 1; if (m.lines === 3 && !m.below) break; }
    await take('3-short-last', words(three + 2));
    const msg = JSON.stringify(states, null, 1);
    const s = states;
    assert.equal([s['1-short'].below, s['1-over'].below, s['2-short-last'].below, s['2-long-last'].below, s['3-short-last'].below].join(),
      'false,true,false,true,false', msg);
    const rowsOf = m => m.lines + (m.below ? 1 : 0);
    for (const [name, m] of Object.entries(s)) {
      // The same insets everywhere: text left, controls bottom and right, Send inside with margin.
      assert.ok(Math.abs(m.textLeft - s['1-short'].textLeft) < 0.5, `${name}: text inset ${m.textLeft} ${msg}`);
      assert.ok(Math.abs(m.ctlBottomInset - s['1-short'].ctlBottomInset) < 0.5, `${name}: controls' bottom inset ${msg}`);
      assert.ok(Math.abs(m.ctlRightInset - s['1-short'].ctlRightInset) < 0.5, `${name}: controls' right inset ${msg}`);
      assert.ok(m.sendRightInset >= 8 && m.sendBottomInset >= 8, `${name}: Send inside with margin ${msg}`);
      // The controls never overlap a text line other than the one they share.
      if (m.below) assert.ok(m.ctlTop >= m.lastBottom - 0.5, `${name}: controls under the text ${msg}`);
      else assert.ok(m.ctlTop >= m.lastTop - (m.ctlH - m.lh) / 2 - 1.5, `${name}: controls centred on the last line ${msg}`);
    }
    // Equal rows, equal heights; from two rows on, one more row is one text line more (the first
    // extra row, the controls', is --mc-ctl-row).
    const step = s['1-short'].lh;
    assert.ok(Math.abs(s['1-over'].boxH - s['2-short-last'].boxH) < 0.5, `two rows each ${msg}`);
    assert.ok(Math.abs(s['2-long-last'].boxH - s['3-short-last'].boxH) < 0.5, `three rows each ${msg}`);
    assert.ok(Math.abs(s['3-short-last'].boxH - s['2-short-last'].boxH - step) < 0.5, `one row step ${msg}`);
    assert.equal(rowsOf(s['1-over']), 2, msg);
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
}

test('Mac composer: rows, equal heights for equal rows, constant insets, never shorter while typing forward', {skip}, () => rows('chromium'));
test('the same in WebKit', {skip: skip || skipWebKit}, () => rows('webkit'));
test('the same in a narrow pane', {skip}, () => rows('chromium', 460));

// A space typed at the end of a second line that fills the box to its edge hangs on that line: the
// textarea keeps two lines, and the controls stay below them (they were moved onto the second line, over
// its text, and the box got shorter). At 700 px the line is full; at 701 px it has room for the space
// (no wrap either way). A visible character after the space is a real third line: the text grows by one.
async function trailingSpace(engine, width) {
  const t = await setUp(engine, width);
  try {
    await t.page.evaluate(() => yahuiChat.setAttachments({chips: [], policy: {maxBytes: 20971520, maxCount: 10}}));
    const before = await measure(t, 'abcdefg '.repeat(22) + 'abcde');
    await t.page.keyboard.press('Space');
    const after = await geometry(t);
    const msg = JSON.stringify({before, after});
    assert.equal(before.lines, 2, msg);
    assert.equal(before.below, true, msg);
    assert.equal(after.lines, 2, msg);
    assert.equal(after.below, true, msg);
    assert.ok(after.ctlTop >= after.lastBottom - 0.5, `controls under the text ${msg}`);
    assert.ok(after.boxH >= before.boxH - 0.5, `a space made the box shorter ${msg}`);
    if (width === 700) {
      await t.page.keyboard.type('x');
      const third = await geometry(t);
      const m = JSON.stringify({after, third});
      assert.equal(third.lines, 3, m);
      assert.ok(Math.abs(third.taH - after.taH - third.lh) < 0.5, `a third line grows the text by a line ${m}`);
      assert.ok(third.boxH >= after.boxH - 0.5, `a third line made the box shorter ${m}`);
      if (third.below) assert.ok(third.ctlTop >= third.lastBottom - 0.5, `controls under the text ${m}`);
    }
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
}

test('Mac composer: a space hanging at the end of a full second line keeps the controls below', {skip}, () => trailingSpace('chromium', 700));
test('a space hanging at the end of a full second line, WebKit', {skip: skip || skipWebKit}, () => trailingSpace('webkit', 700));
test('a space with room on the line (701 px), Chromium', {skip}, () => trailingSpace('chromium', 701));
test('a space with room on the line (701 px), WebKit', {skip: skip || skipWebKit}, () => trailingSpace('webkit', 701));
