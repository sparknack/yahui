// node --test apple/Packages/YahuiApp/Tests/chat/fieldclaims.test.mjs
// Every protocol field that reaches the page is claimed shown / control /
// unused (protocol/agent-field-claims.json), and every shown or control
// field is consumed by the page (AGENTS.md, section 3).
// The goal bug: live.goal reached projection.js and nothing drew it.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { check, extractTypes, reachableFields, referenced } from '../../../../../scripts/check-agent-field-claims.mjs';

const CHAT = new URL('../../Sources/ChatHost/Resources/Chat/', import.meta.url);

test('every field that reaches the page is claimed, and every shown/control claim is consumed', () => {
  const { errors, gaps } = check();
  assert.deepEqual(errors, []);
  // Known gaps are listed, not failed; they are the next goal-like bugs.
  if (gaps.length) console.log(`${gaps.length} known gaps (node scripts/check-agent-field-claims.mjs)`);
});

test('fields the page draws are not listed as gaps: a turn\'s usage and cost, schedules, tool images, questions answered together, the context breakdown', () => {
  // Schedules (schedules.test.mjs) were drawn while their claims still said "drawn nowhere"; a turn's usage and
  // cost: usage.test.mjs; a tool result's images: toolimages.test.mjs; `answer_by: questions`: severalquestions.test.mjs;
  // the context breakdown: contextbreakdown.test.mjs (its names collide with other fields', so the check could not clear them).
  // (The session's totals and the rate-limit windows are not drawn in the pane: usage.test.mjs, usagemeter.test.mjs.)
  const { gaps } = check();
  const drawn = ['Turn.usage ', 'Usage.', 'Cost.', 'Schedule.', 'ToolCall.images ', 'Request.answer_by ', 'Request.types_text ', 'ContextUsage.breakdown ', 'ContextBreakdown', 'ContextCategory.', 'ContextEntry.'];
  assert.deepEqual(gaps.filter(g => drawn.some(d => g.startsWith(d))), []);
});

test('a field only projection.js reads fails its shown claim (the goal bug)', () => {
  // The page before the goal pin: projection.js put live.goal in the dock, chat.js never read it.
  const chat = readFileSync(new URL('chat.js', CHAT), 'utf8').replace(/goal|objective|tokens_used|token_budget|time_used_s/gi, 'zz');
  const { errors } = check({ sources: { 'chat.js': chat } });
  assert.ok(errors.some(e => e.startsWith('LiveState.goal: claimed shown')), errors.join('\n'));
  assert.ok(errors.some(e => e.startsWith('Goal.objective: claimed shown')), errors.join('\n'));
});

test('fields are read with their serde wire names', () => {
  const claims = JSON.parse(readFileSync(new URL('../../../../../protocol/agent-field-claims.json', import.meta.url), 'utf8'));
  const { fields } = reachableFields(extractTypes(claims.sources), claims.roots);
  for (const k of ['AssistantMessage.final', 'ToolCall.tool_kind', 'ItemBody.kind', 'Block.mention.path', 'ToolDisplay.shell.command', 'OutboxRecord.receipt'])
    assert.ok(fields.has(k), k);
  // Renamed and flattened: not under their Rust names.
  for (const k of ['AssistantMessage.final_answer', 'ToolCall.kind', 'Item.body']) assert.ok(!fields.has(k), k);
});

test('the reference heuristic: properties, keys and quoted words, not prose', () => {
  assert.ok(referenced('const g = live.goal;', 'goal'));
  assert.ok(referenced("x['goal']", 'goal'));
  assert.ok(referenced('{ goal: 1 }', 'goal'));
  assert.ok(referenced('const { goal, x } = live;', 'goal'));
  assert.ok(!referenced('const goalie = 1; let goal2;', 'goal'));
});
