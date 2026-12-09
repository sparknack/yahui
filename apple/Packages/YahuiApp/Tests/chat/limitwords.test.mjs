// node --test apple/Packages/YahuiApp/Tests/chat/limitwords.test.mjs
// The usage-limit banner's words (render.js limitWords) by `auto_continue`:
// scheduled "continues automatically" (counting down to `continues_at` when
// the agent names it); unknown the reset only, nothing said about
// continuing; cancelled or absent (the agent never goes on by itself)
// "won't continue automatically". Plain node; the drawn banner:
// limitbanner.test.mjs.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';

const R = createRequire(import.meta.url)('../../Sources/ChatHost/Resources/Chat/render.js');

test('the limit words follow auto_continue', () => {
  const at = '2030-01-01T16:00:00Z', reset = '2030-01-01T15:00:00Z';
  const wont = 'won’t continue automatically';
  // scheduled: goes on by itself, at the time the agent names.
  assert.deepEqual(R.limitWords({auto_continue: 'scheduled', continues_at: at, resets_at: reset}), {until: at, lead: 'continues automatically', note: ''});
  // scheduled without a time: the reset, and that it goes on by itself.
  assert.deepEqual(R.limitWords({auto_continue: 'scheduled', resets_at: reset}), {until: reset, lead: 'resets', note: 'continues automatically'});
  assert.deepEqual(R.limitWords({auto_continue: 'scheduled'}), {until: null, lead: 'resets', note: 'continues automatically'});
  // unknown: the reset only, nothing about continuing.
  assert.deepEqual(R.limitWords({auto_continue: 'unknown', resets_at: reset}), {until: reset, lead: 'resets', note: ''});
  assert.deepEqual(R.limitWords({auto_continue: 'unknown'}), {until: null, lead: 'resets', note: ''});
  // A word this page does not know reads as unknown.
  assert.deepEqual(R.limitWords({auto_continue: 'later', resets_at: reset}), {until: reset, lead: 'resets', note: ''});
  // cancelled: won't.
  assert.deepEqual(R.limitWords({auto_continue: 'cancelled', resets_at: reset}), {until: reset, lead: 'resets', note: wont});
  assert.deepEqual(R.limitWords({auto_continue: 'cancelled'}), {until: null, lead: 'resets', note: wont});
  // absent: the agent never goes on by itself.
  assert.deepEqual(R.limitWords({resets_at: reset}), {until: reset, lead: 'resets', note: wont});
  // absent, no time: the source's message alone.
  assert.deepEqual(R.limitWords({message: 'x'}), {until: null, lead: 'resets', note: ''});
  // continues_at belongs to scheduled only.
  assert.deepEqual(R.limitWords({auto_continue: 'unknown', continues_at: at, resets_at: reset}), {until: reset, lead: 'resets', note: ''});
});
