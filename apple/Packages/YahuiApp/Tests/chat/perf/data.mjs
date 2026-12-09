// Constructed protocol data for the chat page's benchmarks (bench.mjs) and the perf guard
// (../perf.test.mjs). All text is made up. Deterministic: the same arguments give the same items.

const CWD = '/Users/example/project';

/** Markdown of about `size` characters: headings, lists, inline code, links, a table, a code block. */
export function markdown(i, size = 1200) {
  const parts = [
    `## Step ${i}: what changed\n`,
    `The change touches \`src/module${i % 17}.rs\` and [the notes](docs/notes-${i % 5}.md). It keeps the old behaviour for callers that pass **no options**, and *only* reads the file once.\n`,
    `- first point about item ${i}\n- second point with \`code\`\n- third point, see https://example.com/doc/${i}\n`,
    '```rust\nfn handle(x: u32) -> u32 {\n    let y = x * 2;\n    if y > 10 { y - 1 } else { y + 1 }\n}\n```\n',
    `| Case | Before | After |\n| --- | --- | --- |\n| a${i} | 1 | 2 |\n| b | 3 | 4 |\n`,
    `1. Run the tests.\n2. Read the output of step ${i}.\n3. Done.\n`,
    `> A quoted remark about ${i}, with an [inline link](https://example.com/${i}).\n`,
  ];
  let s = '';
  for (let k = 0; s.length < size; k++) s += parts[(i + k) % parts.length] + '\n';
  return s;
}

function lines(n, f) { const a = []; for (let k = 0; k < n; k++) a.push(f(k)); return a.join('\n'); }

export function diffText(n, i = 0) {
  let s = `--- a/src/file${i}.rs\n+++ b/src/file${i}.rs\n@@ -1,${n} +1,${n} @@\n`;
  for (let k = 0; k < n; k++) s += (k % 7 === 3 ? '-' : k % 7 === 4 ? '+' : ' ') + `    let value_${k} = compute(${k}, "text ${i}");\n`;
  return s;
}

/** One ended (or running) turn's items: prompt, thinking, commentary, `tools` calls, answer. */
function turnItems(t, tid, tools, add) {
  const text = s => [{type: 'text', body: {text: s}}];
  add({id: 'u' + t, kind: 'user_message', turn_id: tid, blocks: text(`Please look at part ${t} of the project and fix what is broken.\nKeep the API.`)});
  add({id: 'r' + t, kind: 'reasoning', turn_id: tid, visibility: 'full', duration_ms: 4000, body: {text: `Thinking about part ${t}.\nThe module reads the file twice.`}});
  add({id: 'm' + t, kind: 'assistant_message', turn_id: tid, phase: 'commentary', blocks: text(`I'll read the module for part ${t} first.`)});
  for (let k = 0; k < tools; k++) {
    const id = `c${t}_${k}`;
    const kind = k % 3;
    if (kind === 0) add({id, kind: 'tool_call', turn_id: tid, name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'k' + id, locations: [],
      display: {type: 'shell', command: `cargo test -p part${t} -- --nocapture`, exit_code: 0},
      output: {text: lines(30, j => `test part${t}::case_${j} ... ok`)}});
    else if (kind === 1) add({id, kind: 'tool_call', turn_id: tid, name: 'Edit', tool_kind: 'edit', state: 'succeeded', call_id: 'k' + id, locations: [],
      display: {type: 'diff', files: [{path: `${CWD}/src/part${t}.rs`, op: 'update', added: 3, removed: 3, diff: {text: diffText(20, t)}}]}});
    else add({id, kind: 'tool_call', turn_id: tid, name: 'Read', tool_kind: 'read', state: 'succeeded', call_id: 'k' + id, locations: [],
      display: {type: 'read', path: `${CWD}/src/part${t}.rs`, total_lines: 40}, output: {text: lines(40, j => `${j + 1}\tline ${j} of part ${t}`)}});
  }
  add({id: 'a' + t, kind: 'assistant_message', turn_id: tid, phase: 'answer', final: true, blocks: text(markdown(t))});
}

export const ITEMS_PER_TURN = 7;

/**
 * About `n` items in turns of 7 (prompt, thinking, commentary, 3 tools, answer).
 * `first`: the first turn's number (older pages have lower ones; positions follow it).
 * `running`: the last turn runs and its answer streams. Returns {items, turns}.
 */
export function conversation(n, {first = 0, running = false, tools = 3} = {}) {
  const items = [], turns = [];
  const count = Math.max(1, Math.ceil(n / (tools + 4)));
  for (let t = first; t < first + count; t++) {
    const tid = 'T' + t;
    const last = running && t === first + count - 1;
    let p = 0;
    const base = (t + 1) * 4096;
    const add = x => { items.push(Object.assign({position: String(base + (++p) * 16), revision: '1', created_at: '2026-01-01T10:00:00Z'}, x)); };
    turns.push(last
      ? {id: tid, position: String(base), revision: '1', state: 'running', outcome: null, duration_ms: null, started_at: '2026-01-01T10:00:00Z'}
      : {id: tid, position: String(base), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 63000});
    turnItems(t, tid, tools, add);
    if (last) { const a = items[items.length - 1]; a.streaming = true; delete a.final; a.blocks = [{type: 'text', body: {text: 'Starting.'}}]; }
  }
  return {items, turns};
}

export function header(c, extra) {
  return Object.assign({
    turns: c.turns,
    info: {cwd: CWD, settings: [{category: 'model', value: 'model-x'}, {category: 'effort', value: 'high'}], context: {used_tokens: 50000, window_tokens: 200000}},
    live: {activity: {state: 'idle'}, requests: [], queue: [], tasks: []},
    capabilities: {available: ['prompt.submit', 'agent.interrupt']},
    has_more: false, index_state: 'ready', generation: 'g1', title: 'Example',
  }, extra || {});
}

/** The JS the host evaluates for an apply (ChatWebView.push: header and items as JSON literals). */
export function applyJS(head, items, removed = []) {
  return `yahuiChat.apply({"header":${JSON.stringify(head)},"upserts":[${items.map(i => JSON.stringify(i)).join(',')}],"removed":${JSON.stringify(removed)}})`;
}

/** The host's batches: a full header with the first part, `{}` with the rest (Chat.swift refresh). */
export function applyBatches(head, items) {
  const out = [];
  if (items.length <= 1000) return [applyJS(head, items)];
  for (let i = 0; i < items.length; i += 1000) out.push(applyJS(i === 0 ? head : {}, items.slice(i, i + 1000)));
  return out;
}

export const META = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/Users/example', markHtml: ''};
