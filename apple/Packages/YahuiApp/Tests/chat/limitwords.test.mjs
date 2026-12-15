// node --test apple/Packages/YahuiApp/Tests/chat/limitwords.test.mjs
// The usage-limit banner's words (render.js limitWords) by `auto_continue`
// and the time now: scheduled "continues automatically" (counting down to
// `continues_at` when the agent names it), "about to continue" once that
// time has passed (with that time: a clock set back before it brings the
// countdown back); awaiting_user: the limit has reset and the agent waits
// for the user; unknown (or a word this page does not know) the reset only,
// nothing said about continuing; cancelled or absent (the agent never goes
// on by itself) "won't continue automatically". Plain node; the drawn
// banner: limitbanner.test.mjs.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';

const R = createRequire(import.meta.url)('../../Sources/ChatHost/Resources/Chat/render.js');

const at = '2030-01-01T16:00:00Z', reset = '2030-01-01T15:00:00Z';
const before = Date.parse('2030-01-01T14:00:00Z'), after = Date.parse('2030-01-01T16:00:01Z');
const wont = 'won’t continue automatically';

test('the limit words follow auto_continue', () => {
  const w = l => R.limitWords(l, before);
  // scheduled: goes on by itself, at the time the agent names; the words change when that time comes.
  assert.deepEqual(w({auto_continue: 'scheduled', continues_at: at, resets_at: reset}), {until: at, lead: 'continues automatically', note: '', changes: true});
  // scheduled without a time: the reset, and that it goes on by itself; the words change when the reset comes.
  assert.deepEqual(w({auto_continue: 'scheduled', resets_at: reset}), {until: reset, lead: 'resets', note: 'continues automatically', changes: true});
  assert.deepEqual(w({auto_continue: 'scheduled'}), {until: null, lead: '', note: 'continues automatically', changes: false});
  // unknown: the reset only, nothing about continuing.
  assert.deepEqual(w({auto_continue: 'unknown', resets_at: reset}), {until: reset, lead: 'resets', note: '', changes: false});
  assert.deepEqual(w({auto_continue: 'unknown'}), {until: null, lead: '', note: '', changes: false});
  // cancelled: won't.
  assert.deepEqual(w({auto_continue: 'cancelled', resets_at: reset}), {until: reset, lead: 'resets', note: wont, changes: false});
  assert.deepEqual(w({auto_continue: 'cancelled'}), {until: null, lead: '', note: wont, changes: false});
  // absent: the agent never goes on by itself.
  assert.deepEqual(w({resets_at: reset}), {until: reset, lead: 'resets', note: wont, changes: false});
  // absent, no time: the source's message alone.
  assert.deepEqual(w({message: 'x'}), {until: null, lead: '', note: '', changes: false});
  // continues_at belongs to scheduled only.
  assert.deepEqual(w({auto_continue: 'unknown', continues_at: at, resets_at: reset}), {until: reset, lead: 'resets', note: '', changes: false});
});

test('scheduled, once continues_at has passed: about to continue, no countdown; the time that passed with it', () => {
  // `passed`: the device's clock set back before it, the banner is drawn again (the countdown comes back).
  const about = {until: null, lead: 'about to continue', note: '', changes: false, passed: at};
  assert.deepEqual(R.limitWords({auto_continue: 'scheduled', continues_at: at, resets_at: reset}, after), about);
  // The moment itself counts as passed (the countdown reads 0:00).
  assert.deepEqual(R.limitWords({auto_continue: 'scheduled', continues_at: at}, Date.parse(at)), about);
  // A second before, still the countdown.
  assert.equal(R.limitWords({auto_continue: 'scheduled', continues_at: at}, Date.parse(at) - 1000).until, at);
  // Only scheduled's own time: another value with a passed continues_at says nothing about continuing.
  assert.deepEqual(R.limitWords({auto_continue: 'unknown', continues_at: at, resets_at: reset}, after), {until: reset, lead: 'resets', note: '', changes: false});
});

test('scheduled with no time of its own: about to continue once the reset has passed', () => {
  const about = {until: null, lead: 'about to continue', note: '', changes: false, passed: reset};
  // Before the reset: the countdown to it, and its end changes the words.
  assert.deepEqual(R.limitWords({auto_continue: 'scheduled', resets_at: reset}, Date.parse(reset) - 1000),
    {until: reset, lead: 'resets', note: 'continues automatically', changes: true});
  assert.deepEqual(R.limitWords({auto_continue: 'scheduled', resets_at: reset}, Date.parse(reset)), about);
  // No time at all: nothing to pass.
  assert.deepEqual(R.limitWords({auto_continue: 'scheduled'}, after), {until: null, lead: '', note: 'continues automatically', changes: false});
});

test('awaiting_user: the limit has reset and the agent waits for the user, no countdown', () => {
  const waits = {until: null, lead: 'has reset', note: 'waiting for you to continue', changes: false};
  assert.deepEqual(R.limitWords({auto_continue: 'awaiting_user', resets_at: reset, message: 'x'}, after), waits);
  assert.deepEqual(R.limitWords({auto_continue: 'awaiting_user'}, before), waits);
  // Nothing names a key or an agent.
  assert.doesNotMatch(waits.lead + ' ' + waits.note, /enter|key|press|claude|codex/i);
});

test('a value this page does not know reads as unknown', () => {
  for (const now of [before, after]) {
    assert.deepEqual(R.limitWords({auto_continue: 'later', resets_at: reset}, now), {until: reset, lead: 'resets', note: '', changes: false});
    assert.deepEqual(R.limitWords({auto_continue: 'later', continues_at: at, resets_at: reset}, now), {until: reset, lead: 'resets', note: '', changes: false});
    assert.deepEqual(R.limitWords({auto_continue: 'later'}, now), {until: null, lead: '', note: '', changes: false});
  }
});
