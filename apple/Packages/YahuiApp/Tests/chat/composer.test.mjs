// node --test apple/Packages/YahuiApp/Tests/chat/composer.test.mjs
// The composer offers only what works: no "+" while the conversation takes
// no attachments (it did nothing when clicked; attachments.test.mjs
// has the rest). A long text without
// break points (a URL with a token) wraps and grows the box: never a
// horizontal scroll (one line was cut at both edges). On the Mac
// the text uses the box's full width; the controls (model, effort, usage,
// Send) sit at the bottom right on the text's last line while it ends before
// them, else on a row of their own (every line stopped at the
// controls' left edge).
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};

test('no "+" while the conversation takes no attachments; the message box and Send are there', {skip}, async () => {
  const t = await openPage();
  try {
    await load(t.page, longConversation(2));
    await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
    await t.frame();
    assert.equal(await t.page.locator('#composer .mc-add').isVisible(), false);
    assert.equal(await t.page.locator('#composer textarea').count(), 1);
    assert.equal(await t.page.locator('#composer-send').count(), 1);
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

async function setUp({engine = 'chromium', phone = false, width = 1000} = {}) {
  const t = await openPage(phone ? {width: 390, height: 800, engine, touch: true} : {width, height: 800, engine});
  if (phone) {
    // As ChatPhoneHost does: the phone layout and phone.css.
    await t.page.evaluate(() => new Promise(r => {
      document.getElementById('pane').classList.add('v-body', 'phone');
      document.documentElement.dataset.platform = 'phone';
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
    }));
  }
  const c = longConversation(2);
  c.info = {settings: [{category: 'model', value: 'gpt-5.5'}, {category: 'effort', value: 'high'}],
    context: {used_tokens: 50000, window_tokens: 200000}};
  c.capabilities = {available: ['prompt.submit', 'setting.set'], unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  const ta = t.page.locator('#composer-input');
  const set = async text => { await ta.fill(''); await ta.click(); if (text) await t.page.keyboard.insertText(text); await t.frame(); };
  const m = () => ta.evaluate(el => {
    const r = el.getBoundingClientRect(), box = el.closest('#composer'), b = box.getBoundingClientRect(), cs = getComputedStyle(el);
    const k = box.querySelector('.mc-ctl').getBoundingClientRect(), send = box.querySelector('#composer-send').getBoundingClientRect();
    // The real last line: a range over the last character.
    let last = null;
    if (el.value) {
      const d = document.createElement('div');
      for (const p of ['fontFamily', 'fontSize', 'fontWeight', 'fontStyle', 'letterSpacing', 'whiteSpace', 'overflowWrap', 'wordBreak', 'lineHeight']) d.style[p] = cs[p];
      d.style.cssText += `;position:absolute;left:0;top:0;visibility:hidden;width:${el.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight)}px`;
      d.textContent = el.value + '​'; document.body.appendChild(d);
      const rg = document.createRange(); rg.setStart(d.firstChild, el.value.length); rg.setEnd(d.firstChild, el.value.length + 1);
      last = rg.getBoundingClientRect().left - d.getBoundingClientRect().left; d.remove();
    }
    return {h: r.height, taLeft: r.left, taRight: r.right, textLeft: r.left + parseFloat(cs.paddingLeft), boxLeft: b.left, boxRight: b.right, boxBottom: b.bottom,
      boxH: b.height, ctlLeft: k.left, ctlTop: k.top, ctlBottom: k.bottom, sendRight: send.right, taBottom: r.bottom,
      sw: el.scrollWidth, cw: el.clientWidth, sh: el.scrollHeight, ch: el.clientHeight, sl: el.scrollLeft, max: parseFloat(cs.maxHeight),
      len: el.value.length, below: box.classList.contains('below'), last, lineH: parseFloat(cs.lineHeight)};
  });
  return Object.assign(t, {ta, set, m});
}

// 400 characters, no space: a URL whose query is one token-like run.
const LONG = 'https://example.com/callback?token=' + 'aZ09'.repeat(100).slice(0, 400 - 35);

async function longText(engine, phone) {
  const t = await setUp({engine, phone, width: 1400});
  try {
    await t.set('');
    const one = (await t.m()).h;
    await t.set(LONG);
    const m = await t.m(), msg = JSON.stringify({one, ...m});
    assert.equal(m.len, 400, msg);
    assert.ok(m.sw <= m.cw + 1 && m.sl === 0, 'no horizontal scroll: ' + msg);
    assert.ok(m.taLeft >= m.boxLeft - 0.5 && m.taRight <= m.boxRight + 0.5, 'the textarea stays inside the box: ' + msg);
    assert.ok(m.h > one * 1.5, 'the box grew to more lines: ' + msg);
    // Grown to the wrapped height (all of it, or its max height and then a vertical scroll).
    assert.ok(Math.abs(m.h - Math.min(m.sh, m.max)) <= 2 || (m.h >= m.max - 1 && m.sh > m.ch), 'auto-grow measured the wrapped text: ' + msg);
    // The controls on the last line only when it ends before them.
    if (!phone) assert.equal(m.below, m.textLeft + m.last > m.ctlLeft - 12, 'controls placed by the last line: ' + msg);
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
}

test('a 400-character text without break points wraps and grows the composer (Mac width)', {skip}, () => longText('chromium', false));
test('a 400-character text without break points wraps and grows the composer (phone)', {skip}, () => longText('chromium', true));
test('the same in WebKit (Mac width)', {skip: skip || skipWebKit}, () => longText('webkit', false));
test('the same in WebKit (phone)', {skip: skip || skipWebKit}, () => longText('webkit', true));

// Finds a text of repeated `unit`s whose one line ends just before (or just after) where the controls begin.
async function lineEndingAt(t, unit, room, side) {
  let n = 1;
  for (;;) {
    await t.set(unit.repeat(n));
    const m = await t.m();
    const end = m.textLeft + m.last;
    if (end > room) return side === 'over' ? m : (await (async () => { await t.set(unit.repeat(n - 1)); return t.m(); })());
    n++;
    if (n > 400) throw new Error('no end found');
  }
}

test('Mac: the text uses the full width; the controls share the last line only while it ends before them', {skip}, async () => {
  const t = await setUp({width: 1000});
  try {
    await t.set('');
    const empty = await t.m();
    const room = empty.ctlLeft - 12;   // the gap the page keeps before the controls
    // Short text: one line, the controls on it, the box the design's one-line height.
    await t.set('Hello');
    let m = await t.m();
    assert.equal(m.below, false, JSON.stringify(m));
    assert.ok(m.boxH <= 48, 'one line: ' + JSON.stringify(m));
    assert.ok(m.textLeft + m.last < m.ctlLeft, 'short text ends before the controls');
    // The text area runs to the box's right padding (not to the controls).
    assert.ok(m.taRight > m.ctlLeft + 40 && m.boxRight - m.taRight <= 13, 'full width: ' + JSON.stringify(m));
    // Just under: still one row.
    m = await lineEndingAt(t, 'word ', room, 'under');
    assert.equal(m.below, false, 'just under: controls on the same line ' + JSON.stringify(m));
    assert.ok(m.boxH <= 48, 'just under: one line ' + JSON.stringify(m));
    // Just over: one extra row under the text for the controls; still one line of text.
    m = await lineEndingAt(t, 'word ', room, 'over');
    assert.equal(m.below, true, 'just over: controls below ' + JSON.stringify(m));
    assert.ok(Math.abs(m.h - empty.h) <= 1, 'just over: the text is still one line (full width) ' + JSON.stringify(m));
    // Under the last line's box (the textarea's bottom padding, 7 px, is empty).
    assert.ok(m.ctlTop >= m.taBottom - 7 + 1, 'the controls sit under the text: ' + JSON.stringify(m));
    // Back under (delete): the extra row goes away.
    await t.ta.press('Backspace'); await t.ta.press('Backspace'); await t.ta.press('Backspace'); await t.ta.press('Backspace'); await t.ta.press('Backspace'); await t.ta.press('Backspace');
    await t.frame();
    m = await t.m();
    assert.equal(m.below, false, 'shorter again: the row goes away ' + JSON.stringify(m));
    // Several wrapped lines with a short last line: the controls on that line; the lines above use the full width.
    const words = 'lorem ipsum dolor sit amet '.repeat(12);
    await t.set(words + '\nshort');
    m = await t.m();
    assert.equal(m.below, false, 'short last line: controls inline ' + JSON.stringify(m));
    assert.ok(m.ctlBottom >= m.taBottom - 6 && m.ctlTop < m.taBottom, 'controls on the last line: ' + JSON.stringify(m));
    // An empty last line after Enter: controls inline on it.
    await t.set(words + '\n');
    m = await t.m();
    assert.equal(m.below, false, 'empty last line: controls inline ' + JSON.stringify(m));
    // CJK: a line of wide characters past the controls: below.
    m = await lineEndingAt(t, '雅', room, 'over');
    assert.equal(m.below, true, 'CJK over: below ' + JSON.stringify(m));
    m = await lineEndingAt(t, '雅', room, 'under');
    assert.equal(m.below, false, 'CJK under: inline ' + JSON.stringify(m));
    // The controls get wider (a longer model name): the same text moves below.
    m = await lineEndingAt(t, 'word ', room, 'under');
    await t.page.evaluate(() => yahuiChat.apply({header: {info: {settings: [{category: 'model', value: 'a-much-longer-model-name-than-before'}, {category: 'effort', value: 'high'}]}}, upserts: []}));
    await t.frame(); await t.frame();
    const wider = await t.m();
    if (wider.ctlLeft < m.ctlLeft - 1) assert.equal(wider.below, true, 'wider controls: below ' + JSON.stringify(wider));
    // The box narrows (pane resized): recomputed.
    await t.set('word '.repeat(10));
    await t.page.setViewportSize({width: 420, height: 800});
    await t.frame(); await t.frame();
    m = await t.m();
    assert.ok(m.sw <= m.cw + 1, 'narrow: no horizontal scroll');
    assert.equal(m.below, m.textLeft + m.last > m.ctlLeft - 12, 'narrow: recomputed ' + JSON.stringify(m));
    // At max height (scrolling): the controls keep their own row.
    await t.page.setViewportSize({width: 1000, height: 800});
    await t.set('line\n'.repeat(30) + 'x');
    m = await t.m();
    assert.ok(m.h <= 201 && m.sh > m.ch, 'max height then scroll ' + JSON.stringify(m));
    assert.equal(m.below, true, 'scrolling: controls below ' + JSON.stringify(m));
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

test('Mac: the caret stays where it was when the controls move below', {skip}, async () => {
  const t = await setUp({width: 1000});
  try {
    await t.set('');
    const room = (await t.m()).ctlLeft - 8;
    await lineEndingAt(t, 'word ', room, 'under');
    await t.page.keyboard.type('more words');
    await t.frame();
    const s = await t.ta.evaluate(el => ({start: el.selectionStart, len: el.value.length, top: el.scrollTop}));
    assert.equal(s.start, s.len, 'the caret at the end');
    assert.equal(s.top, 0, 'no scroll jump');
    assert.equal((await t.m()).below, true);
  } finally { await t.browser.close(); }
});

test('phone: the text keeps its own row with the controls under it', {skip}, async () => {
  const t = await setUp({phone: true});
  try {
    await t.set('Hi');
    const m = await t.m();
    assert.ok(m.ctlTop >= m.taBottom - 1 || m.below === false, JSON.stringify(m));
    const send = await t.page.locator('#composer-send').boundingBox(), ta = await t.ta.boundingBox();
    assert.ok(send.y >= ta.y + ta.height - 1, 'Send under the text on the phone: ' + JSON.stringify({send, ta}));
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

// Earlier bugs: the empty composer was twice the one-line height (its state class `empty` took the
// design's empty-conversation padding); a pane shown again flashed a composer several hundred pixels
// tall (measured while it had no width); the one-line composer felt cramped (now 46-47px, more room
// for the controls).
for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: empty is the one-line height; hidden, zero width and shown again: no change at any frame`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 700, height: 800});
    try {
      await load(t.page, Object.assign(longConversation(2), {info: {settings: [{category: 'model', value: 'gpt-5.5-codex'}, {category: 'effort', value: 'medium'}], context: {used_tokens: 5000, window_tokens: 200000}}}));
      await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
      await t.frame(); await t.frame();
      const h = () => t.page.evaluate(() => Math.round(document.getElementById('composer').getBoundingClientRect().height));
      const empty = await h();
      await t.page.fill('#composer-input', 'x');
      await t.frame();
      const one = await h();
      assert.equal(empty, one, 'empty and one character: the same height');
      assert.ok(one >= 44 && one <= 48, `one line ${one}px`);
      await t.page.fill('#composer-input', '');
      await t.frame();
      assert.equal(await t.page.evaluate(() => document.getElementById('composer').classList.contains('empty')), false, 'not the design\'s .empty');
      // The controls: room before the box's edge and between them.
      const k = await t.page.evaluate(() => { const b = document.getElementById('composer').getBoundingClientRect(), c = document.querySelector('#composer .mc-ctl').getBoundingClientRect();
        return {right: b.right - c.right, gap: parseFloat(getComputedStyle(document.querySelector('#composer .mc-ctl')).columnGap)}; });
      assert.ok(k.right >= 9 && k.gap >= 10, JSON.stringify(k));
      for (const [hide, show] of [['display', 'none'], ['width', '0px']]) {
        // Hidden (another workspace or tab in front); a patch redraws the composer meanwhile; shown again.
        await t.page.evaluate(([p, v, c]) => { document.getElementById('pane').style[p] = v; yahuiChat.setComposer(c); }, [hide, show, SEND]);
        await t.frame(); await t.frame();
        await t.page.evaluate(p => {
          document.getElementById('pane').style[p] = '';
          window.__h = [];
          const b = document.getElementById('composer');
          const tick = () => { window.__h.push(Math.round(b.getBoundingClientRect().height)); if (window.__h.length < 8) requestAnimationFrame(tick); };
          tick();
        }, hide);
        for (let i = 0; i < 10; i++) await t.frame();
        const hs = await t.page.evaluate(() => window.__h);
        assert.deepEqual([...new Set(hs)], [empty], `${hide}: heights from the first frame shown ${hs}`);
      }
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
