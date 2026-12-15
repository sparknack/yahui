// node --test apple/Packages/YahuiApp/Tests/chat/popups.test.mjs
// The composer's popups (a chip's model/effort menu, the `/` menu) in the
// page (headless Chromium): they close on a press anywhere outside them, on
// Esc wherever the keyboard is, when the web view loses the keyboard and
// when native says a click landed elsewhere (`dismissPopups`); choosing still
// works; the pointer and the keyboard move one highlight.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip} from './pagekit.mjs';

const commands = {
  agent: 'pi', table_version: '1.6.1',
  commands: [
    {text: '/model', argument_hint: '<provider/model>', description: 'Select model', behavior: 'picker', origin: 'builtin', provenance: 't'},
    {text: '/compact', argument_hint: '[instructions]', description: 'Compact the context', behavior: 'plain', origin: 'builtin', provenance: 't'},
    {text: '/new', description: 'Start a new session', behavior: 'session_change', origin: 'builtin', provenance: 't'},
    {text: '/review', description: 'Review staged changes', behavior: 'plain', origin: 'user', provenance: 't'},
  ],
  settings: [
    {category: 'model', options: [{value: 'a', label: 'Model A'}, {value: 'b', label: 'Model B'}, {value: 'c', label: 'Model C'}], switch: 'command', terminal_command: '/model'},
    {category: 'effort', options: [{value: 'low'}, {value: 'medium'}, {value: 'high'}], switch: 'command', terminal_command: '/thinking'},
  ],
};

async function setUp(o) {
  const t = await openPage(o);
  const c = longConversation(12);
  c.info = {settings: [{category: 'model', value: 'a'}, {category: 'effort', value: 'low'}]};
  c.capabilities = {available: ['prompt.submit', 'agent.interrupt', 'setting.set'], unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(cmds => { yahuiChat.setComposer({mode: 'send', canSend: true}); yahuiChat.commands(cmds); }, commands);
  await t.frame();
  const menu = async () => (await t.dbg()).menu;
  const openChip = async cat => { await t.page.click(`#composer [data-chip="${cat}"]`); assert.equal((await menu()).chipMenu, cat, 'the chip opens its menu'); };
  const openSlash = async (word = '/') => { await t.page.fill('#composer-input', ''); await t.page.type('#composer-input', word); assert.equal((await menu()).open, true, 'typing / opens the menu'); };
  return Object.assign(t, {menu, openChip, openSlash});
}

test('a chip menu and the / menu close on a press outside them, and on Esc wherever the keyboard is', {skip}, async () => {
  const t = await setUp();
  const {page, menu, openChip, openSlash} = t;
  try {
    // Outside: the transcript.
    await openChip('model');
    await page.mouse.click(400, 120);
    assert.equal((await menu()).chipMenu, null, 'closed by a press on the transcript');
    // The other chip switches the menu; its own chip closes it again.
    await openChip('model');
    await page.click('#composer [data-chip="effort"]');
    assert.equal((await menu()).chipMenu, 'effort', 'the other chip opens its own menu');
    await page.click('#composer [data-chip="effort"]');
    assert.equal((await menu()).chipMenu, null, 'its chip closes it');
    // Esc with the keyboard on the page, not in the composer.
    await openChip('effort');
    await page.evaluate(() => document.activeElement && document.activeElement.blur());
    assert.notEqual((await t.dbg()).focus, 'composer-input');
    await page.keyboard.press('Escape');
    assert.equal((await menu()).chipMenu, null, 'Esc closes it with the keyboard outside the composer');
    // Esc with the keyboard in the composer.
    await openChip('effort');
    await page.focus('#composer-input');
    await page.keyboard.press('Escape');
    assert.equal((await menu()).chipMenu, null, 'Esc closes it from the composer');
    // Native: a click elsewhere in the window (pane header, another pane, the sidebar, a terminal).
    await openChip('model');
    assert.equal(await page.evaluate(() => yahuiChat.dismissPopups()), true);
    assert.equal((await menu()).chipMenu, null, 'closed by native');
    assert.equal(await page.evaluate(() => yahuiChat.dismissPopups()), false, 'nothing open: nothing to do');

    // The / menu: a press on the transcript, Esc away from the composer, native.
    await openSlash();
    await page.mouse.click(400, 120);
    assert.equal((await menu()).open, false, 'the / menu closes on a press outside it');
    // An accessibility press: a click with no pointer press before it.
    await openSlash('/k');
    await page.evaluate(() => document.querySelector('#rows').dispatchEvent(new MouseEvent('click', {bubbles: true})));
    assert.equal((await menu()).open, false, 'an accessibility press outside closes it too');
    await openSlash('/n');
    await page.evaluate(() => document.activeElement.blur());
    await page.keyboard.press('Escape');
    assert.equal((await menu()).open, false, 'Esc closes the / menu with the keyboard elsewhere');
    await openSlash('/r');
    await page.evaluate(() => yahuiChat.dismissPopups());
    assert.equal((await menu()).open, false);
    // Closed for that word only: typing on opens it again.
    await page.focus('#composer-input');
    await page.keyboard.type('e');
    assert.equal((await menu()).open, true, 'typing more opens it again');
    // Losing the keyboard (the web view resigns first responder: the window's blur).
    await page.evaluate(() => window.dispatchEvent(new Event('blur')));
    assert.equal((await menu()).open, false, 'the web view losing the keyboard closes it');
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

test('choosing still works, and the pointer and keys move one highlight', {skip}, async () => {
  const t = await setUp();
  const {page, menu, openChip, openSlash, posted} = t;
  try {
    await openChip('model');
    let menuSel = '#chipmenu';
    const on = () => page.evaluate(s => [...document.querySelectorAll(`${s} .r`)].map(r => r.classList.contains('on')), menuSel);
    assert.deepEqual(await on(), [true, false, false], 'the current value is highlighted');
    // Hover the third row: it is the one highlight.
    const box = async i => page.evaluate(([s, i]) => { const r = document.querySelectorAll(`${s} .r`)[i].getBoundingClientRect(); return {x: r.x + r.width / 2, y: r.y + r.height / 2}; }, [menuSel, i]);
    const hover = async i => { const b = await box(i); await page.mouse.move(b.x, b.y - 2); await page.mouse.move(b.x, b.y); };
    await hover(2);
    assert.deepEqual(await on(), [false, false, true], 'hover moves the highlight');
    const bg = await page.evaluate(() => getComputedStyle(document.querySelectorAll('#chipmenu .r')[2]).backgroundColor);
    assert.notEqual(bg, 'rgba(0, 0, 0, 0)', 'the hovered row is drawn highlighted');
    // A key moves on from where the pointer left it.
    await page.focus('#composer-input');
    await page.keyboard.press('ArrowUp');
    assert.deepEqual(await on(), [false, true, false], 'the keys move the same highlight');
    // Choosing by click still sends the setting and closes the menu.
    await hover(2);
    { const b = await box(2); await page.mouse.click(b.x, b.y); }
    assert.ok(posted.some(m => m.type === 'setSetting' && m.category === 'model' && m.value === 'c'), 'setSetting sent');
    assert.equal((await menu()).chipMenu, null);
    // The / menu: hover then click inserts the command.
    await page.evaluate(() => yahuiChat.settingResult({receipt: 'delivered'}));
    menuSel = '#cmdmenu';
    await openSlash();
    await hover(1);
    assert.equal((await menu()).sel, 1, 'hover selects the row');
    { const b = await box(1); await page.mouse.click(b.x, b.y); }
    assert.equal(await page.inputValue('#composer-input'), '/compact ');
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});
