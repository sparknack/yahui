// A conversation with every status mark the chat draws: tool calls in each
// state (in one open fold), a running fold, streaming thinking, hooks,
// notices, turn outcomes, the dock's strips and banner, a queue.
const now = Date.now();
const iso = ms => new Date(now - ms).toISOString();
const text = s => [{type: 'text', body: {text: s}}];
const STATES = ['preparing', 'running', 'succeeded', 'failed', 'rejected', 'interrupted', 'cancelled', 'unknown'];

export function statesConversation() {
  const items = [], turns = [];
  let p = 0;
  const add = x => { p++; const it = Object.assign({position: String(p * 256), revision: '1', created_at: iso(60000)}, x); items.push(it); return it; };
  // T0: ended, failed outcome, hook outcomes, a finished background task.
  turns.push({id: 'T0', position: '0', revision: '1', state: 'ended', outcome: 'failed', duration_ms: 5000, error: {category: 'provider'}});
  add({id: 'u0', kind: 'user_message', turn_id: 'T0', blocks: text('Run the tests')});
  add({id: 'h-pass', kind: 'hook', turn_id: 'T0', event: 'PreToolUse', name: 'lint', outcome: 'passed'});
  add({id: 'h-fail', kind: 'hook', turn_id: 'T0', event: 'PostToolUse', name: 'check', outcome: 'failed', exit_code: 1});
  add({id: 'n-warn', kind: 'notice', turn_id: 'T0', level: 'warning', text: 'Slow network'});
  add({id: 'n-err', kind: 'notice', turn_id: 'T0', level: 'error', text: 'API Error'});
  add({id: 'tn-ok', kind: 'task_notice', turn_id: 'T0', state: 'completed', title: 'Build'});
  add({id: 'tn-bad', kind: 'task_notice', turn_id: 'T0', state: 'failed', title: 'Deploy'});
  // T1: running; one open fold with a tool in every state, then streaming thinking, a running hook.
  turns.push({id: 'T1', position: String((p + 1) * 256), revision: '1', state: 'running', started_at: iso(41000)});
  add({id: 'u1', kind: 'user_message', turn_id: 'T1', blocks: text('Why does the reader stall?')});
  for (const s of STATES) {
    add({id: 'tool-' + s, kind: 'tool_call', turn_id: 'T1', name: 'Bash', tool_kind: 'execute', state: s, call_id: 'c-' + s, locations: [],
      started_at: iso(4000), display: {type: 'shell', command: 'run_command ' + s, exit_code: s === 'failed' ? 1 : s === 'succeeded' ? 0 : null}});
  }
  add({id: 'th', kind: 'reasoning', turn_id: 'T1', visibility: 'full', streaming: true, created_at: iso(8000), body: {text: 'The cache key must include the epoch'}});
  add({id: 'h-run', kind: 'hook', turn_id: 'T1', event: 'PreToolUse', name: 'guard', outcome: 'running'});
  add({id: 'tool-ask', kind: 'tool_call', turn_id: 'T1', name: 'Bash', tool_kind: 'execute', state: 'running', call_id: 'c-ask', locations: [], started_at: iso(2000), display: {type: 'shell', command: 'make proto'}});
  add({id: 'tool-last', kind: 'tool_call', turn_id: 'T1', name: 'Grep', tool_kind: 'search', state: 'running', call_id: 'c-last', locations: [], started_at: iso(1000), display: {type: 'search', pattern: 'fetchHistoryPage'}});
  const live = {
    activity: {state: 'working', since: iso(41000)},
    requests: [{id: 'r1', kind: 'permission', tool_call: 'tool-ask', title: 'Run make proto', options: [{id: 'y', label: 'Allow', kind: 'allow_once'}, {id: 'n', label: 'Deny', kind: 'reject_once'}], subject: {command: 'make proto'}}],
    queue: [{id: 'q1', delivery: 'queued', text: {text: 'then run the linters'}}],
    tasks: [
      {id: 'sa1', kind: 'subagent', title: 'Explore reader', state: 'running'},
      {id: 'sa2', kind: 'subagent', title: 'Explore cache', state: 'completed'},
      {id: 'sa3', kind: 'subagent', title: 'Explore pages', state: 'failed'},
      {id: 'bg1', kind: 'background', title: 'npm run watch', state: 'running'},
    ],
  };
  // Hook events drawn (Show hook events; off by default): their marks are among the states.
  return {items, turns, live, capabilities: {available: ['prompt.submit', 'agent.interrupt', 'request.answer'], unavailable: {}}, meta: {showHooks: true}};
}

export const TOOL_STATES = STATES;
