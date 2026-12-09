/* Chat projection: the conversation (items, turns, live state) as the rows
 * the transcript draws, and the dock above the composer. Pure functions, no
 * DOM: tested with node (Tests/chat/projection.test.mjs) and kept apart from
 * the view so it can move into the Rust client library with the rest of the
 * platform-independent app logic (docs/00-design-decisions.md, 实现).
 *
 * Rules (design: Work fold, Turn outcome, Streaming answer, Context
 * compaction, Above the composer; 03.03 §3–§7):
 * - A turn that has ended keeps its prompt(s), one work fold for everything
 *   it did (tools, thinking, working messages) and its final answer; events
 *   (notices, hooks, commands, compaction …) stay in place, never folded.
 * - A running turn shows work message · fold · work message · fold: each run
 *   of consecutive tool calls and thinking is one fold. While the agent
 *   works there is one live step: a running call, or "Thinking" in the
 *   last fold when nothing of it runs (thinking is a step
 *   like a call; only an assistant message ends a fold).
 * - Endings: interrupted, failed and other non-normal outcomes get a marker
 *   line after the turn; an answer's own ending is drawn under the answer.
 * - A blocked hook whose `target` is an assistant message (a Stop hook that
 *   sent the agent on) makes that message interim work, never the answer.
 * - Turns before the newest compaction are dimmed.
 * - Work still running is never folded away: a tool
 *   running in the conversation's last turn, or any call whose launched
 *   task (background command, sub-agent) still runs, is live. A turn with
 *   live work is drawn as running whatever its record says (a reply before
 *   it is interim); its folds say "Working" and list the live calls under
 *   the summary, also collapsed. The terminal's own status (working) keeps
 *   a working row after an ended last turn: the record cannot always tell.
 * - A surface view (03.03 §8.1) carries each run of work as one `work` item
 *   (its counts) and only some members beside it (live calls, the thinking
 *   step, as heads): the `work` item is part of its fold like a member, the
 *   fold's counts come from it, and the members it spans are drawn once
 *   loaded (`loadNeeds`: an open fold reads them, an open row its whole item).
 */
(function (root) {
  'use strict';

  /** Decimal position compare (positions are non-negative integers as strings). */
  function cmpPos(a, b) {
    if (a.length !== b.length) return a.length - b.length;
    return a < b ? -1 : a > b ? 1 : 0;
  }
  function cmpItem(a, b) {
    return cmpPos(a.position, b.position) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
  }

  /** Binary insertion index of `it` in the sorted array `arr`. */
  function insertionIndex(arr, it) {
    let lo = 0, hi = arr.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (cmpItem(arr[mid], it) < 0) lo = mid + 1; else hi = mid;
    }
    return lo;
  }

  // Work a turn's fold holds: tools, thinking, and the messages between
  // agents of a multi-agent tree (a sub-agent's progress and result, a
  // message to a sub-agent) — part of the work, not rows of their own.
  // A `work` item (surface view) stands for a run of them until its members are loaded.
  const WORK = new Set(['tool_call', 'reasoning', 'peer_message', 'work']);

  // Items Yahui has no way to draw (Settings › Appearance › Chat, "Show items
  // Yahui can't display", off by default): an agent record the source does
  // not map (`unsupported`, encrypted or not), records that exist but cannot
  // be shown (`gap`), thinking that is encrypted (nothing to show, ever) and
  // an item kind this page does not know. Hidden at display time only: the
  // store keeps them, so the setting takes effect at once. Requests, errors,
  // notices, outcomes and "answer in the terminal" states are never covered.
  const KINDS = new Set(['user_message', 'assistant_message', 'reasoning', 'tool_call', 'compaction', 'command', 'hook', 'config_change',
    'notice', 'recap', 'peer_message', 'task_notice', 'request_record', 'boundary', 'gap', 'unsupported', 'work']);
  function isUnrenderable(it) {
    return it.kind === 'unsupported' || it.kind === 'gap' || !KINDS.has(it.kind)
      || (it.kind === 'reasoning' && it.visibility === 'encrypted');
  }
  // Hook events (Settings › Chat › "Show hook events", off by default): `hook` items are left
  // out at display time like the placeholders above; the store keeps them. A hidden blocked hook
  // still makes the answer it interrupted interim (its group keeps it aside, `quiet`).
  function isHook(it) { return it.kind === 'hook'; }
  const RUN = new Set(['running', 'preparing']);
  // Task states in three groups (03.03 §7.1): finished, no follow-up (`no_follow_up`: it may have ended,
  // nothing says so), and running (every other word, `waiting_background` and words this page does not know too).
  const TASK_DONE = new Set(['completed', 'failed', 'stopped', 'interrupted']);
  /** A task that has ended. */
  function taskDone(t) { return TASK_DONE.has(t.state); }
  /** A sub-agent that waited on its own background work and has said nothing since: not running, not finished. */
  function taskQuiet(t) { return t.state === 'no_follow_up'; }
  /** A running task: counted in "M running" and the tasks button; its launch row stays live. */
  function taskRuns(t) { return !taskDone(t) && !taskQuiet(t); }
  /** A task its strip offers to dismiss: a finished one, or one with no follow-up. */
  function taskDismissable(t) { return !taskRuns(t); }
  // A task's kind in words (`Task.kind`, as the source gives it); a word this page does not know, as it is.
  const TASK_KINDS = { subagent: 'Sub-agent', background_agent: 'Background agent', background_shell: 'Background shell', monitor: 'Monitor', workflow: 'Workflow' };
  function taskKind(t) {
    const k = t && t.kind;
    if (!k) return 'Task';
    if (Object.prototype.hasOwnProperty.call(TASK_KINDS, k)) return TASK_KINDS[k];
    const w = String(k).replace(/_/g, ' ');
    return w.charAt(0).toUpperCase() + w.slice(1);
  }
  /** Tool items whose launched task still runs: launched_by → task. */
  function runningLaunches(live) {
    const m = new Map();
    for (const t of (live && live.tasks) || []) if (t.launched_by && taskRuns(t)) m.set(t.launched_by, t);
    return m;
  }
  function isAnswerCandidate(it) {
    return it.kind === 'assistant_message' && it.phase !== 'commentary';
  }

  /** Ids of a turn's assistant messages a blocked hook interrupted (`hook.target`: a Stop
   * hook that sent the agent on): interim text, never the turn's answer. */
  function continuedAnswers(items) {
    const ids = new Set();
    for (const h of items) if (h.kind === 'hook' && h.outcome === 'blocked' && h.target) ids.add(h.target);
    const out = new Set();
    for (const it of items) if (it.kind === 'assistant_message' && ids.has(it.id)) out.add(it.id);
    return out;
  }

  function fmtDur(ms) {
    if (ms == null) return null;
    if (ms < 1000) return '<1s';
    const s = Math.round(ms / 1000);
    if (s < 60) return s + 's';
    const m = Math.floor(s / 60), r = s % 60;
    if (m < 60) return m + 'm ' + String(r).padStart(2, '0') + 's';
    const h = Math.floor(m / 60);
    if (h < 24) return h + 'h ' + String(m % 60).padStart(2, '0') + 'm';
    return Math.floor(h / 24) + 'd ' + (h % 24) + 'h';
  }

  function diffCounts(items) {
    let add = 0, del = 0, files = new Set(), any = false;
    for (const it of items) {
      if (it.kind !== 'tool_call' || !it.display || it.display.type !== 'diff') continue;
      for (const f of it.display.files || []) {
        any = true;
        files.add(f.path);
        add += f.added || 0;
        del += f.removed || 0;
      }
    }
    return any ? { add, del, files: files.size } : null;
  }

  /** Whether `m` is a member of the run `w` (a `work` item): its turn, between its first and last position. */
  function inRun(w, m) {
    return m.kind !== 'work' && w.turn_id === m.turn_id && cmpPos(w.position, m.position) <= 0 && cmpPos(m.position, w.last_position) <= 0;
  }
  /** A fold's `work` items and the members no `work` item counts (all of them in the full view). */
  function splitRuns(items) {
    const works = items.filter(i => i.kind === 'work');
    return { works, loose: works.length ? items.filter(i => i.kind !== 'work' && !works.some(w => inRun(w, i))) : items };
  }

  /** The fold's summary line (design: "Worked for 1m 02s · 5 tools · edited 2 files" · +12 −3). A `work`
   *  item gives its run's counts (`tool_calls`, `messages`, `files_changed`, `added_lines`, `removed_lines`),
   *  whether its members are loaded or not; members outside any run are counted one by one. */
  function foldSummary(items, turn, running) {
    const { works, loose } = splitRuns(items);
    const sum = k => works.reduce((a, w) => a + (w[k] || 0), 0);
    const tools = loose.filter(i => i.kind === 'tool_call');
    const msgs = loose.filter(i => i.kind === 'peer_message').length + sum('messages');
    let d = diffCounts(loose);
    if (works.some(w => w.files_changed != null || w.added_lines != null || w.removed_lines != null)) {
      d = { add: (d ? d.add : 0) + sum('added_lines'), del: (d ? d.del : 0) + sum('removed_lines'), files: (d ? d.files : 0) + sum('files_changed') };
    }
    const s = turn && turn.summary;
    const files = s && s.files_changed != null ? s.files_changed : d ? d.files : 0;
    const add = s && s.added_lines != null ? s.added_lines : d ? d.add : null;
    const del = s && s.removed_lines != null ? s.removed_lines : d ? d.del : null;
    const parts = [];
    const n = tools.length + sum('tool_calls');
    const dur = turn && turn.duration_ms != null && !running ? fmtDur(turn.duration_ms) : null;
    const count = n === 1 ? '1 tool' : n + ' tools';
    if (running) parts.push('Working' + (turn && turn.started_at ? ' for {elapsed}' : ''));
    else parts.push(dur ? 'Worked for ' + dur : 'Worked');
    if (n) parts.push(count);
    if (msgs) parts.push(msgs === 1 ? '1 message' : msgs + ' messages');
    if (files) parts.push('edited ' + (files === 1 ? '1 file' : files + ' files'));
    // The turn's usage once it has ended (sources add to it at every step), like its duration: a
    // running turn's folds of finished work are not running themselves.
    const usage = turn && turn.usage && !running && turn.state !== 'running' ? turn.usage : null;
    return { text: parts.join(' · '), tools: n, messages: msgs, add, del, startedAt: turn && turn.started_at, usage };
  }

  /**
   * The shown items (all, or without the unrenderable ones and the hook events, as `show` says) in
   * groups by turn, keeping timeline order: consecutive items of one turn; an item without a turn
   * is a group of its own. Each group: {turnId, items, quiet (hidden hook events of its turn met
   * while it is the current group), start (its first item's index in `all`), compaction (the id of
   * its newest compaction or null), memo (its rows, project)}. With `memo` (the caller's, kept across
   * calls) the groups before the first item that changed are kept as they were (the same objects,
   * their rows with them): a change at the end groups the end again, not the whole conversation.
   */
  function groupItems(all, show, hooks, memo) {
    const prev = memo && memo.prev && memo.prev.show === show && memo.prev.hooks === hooks ? memo.prev : null;
    let keep = 0, from = 0;
    const old = prev ? prev.groups : [];
    if (prev) {
      const src = prev.src, n = Math.min(src.length, all.length);
      let d = 0;
      while (d < n && src[d] === all[d]) d++;
      // Groups that start before the first change are kept, except the last of them (it may go on).
      let lo = 0, hi = old.length;
      while (lo < hi) { const mid = (lo + hi) >> 1; if (old[mid].start < d) lo = mid + 1; else hi = mid; }
      keep = Math.max(0, lo - 1);
      from = keep ? old[keep].start : 0;
    }
    const groups = old.slice(0, keep);
    // The groups projected again find their rows by their first item (checked against their items).
    const before = new Map();
    for (let i = keep; i < old.length; i++) before.set(old[i].items[0].id, old[i]);
    let cur = null;
    for (let i = from; i < all.length; i++) {
      const it = all[i];
      if (!show && isUnrenderable(it)) continue;
      const t = it.turn_id || null;
      if (!hooks && isHook(it)) {
        if (cur && t !== null && cur.turnId === t) cur.quiet.push(it);
        continue;
      }
      if (!cur || cur.turnId !== t || t === null) {
        cur = { turnId: t, items: [], quiet: [], start: i, compaction: null, memo: null };
        groups.push(cur);
      }
      cur.items.push(it);
      if (it.kind === 'compaction') cur.compaction = it.id;
    }
    for (let i = keep; i < groups.length; i++) {
      const g = groups[i], o = before.get(g.items[0].id);
      if (o && o.memo && sameItems(o.items, g.items) && sameItems(o.quiet, g.quiet)) g.memo = o.memo;
    }
    if (memo) memo.prev = { show, hooks, src: all.slice(), groups };
    return groups;
  }
  function sameItems(a, b) {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
    return true;
  }

  /**
   * Rows for a conversation.
   * state: {items: sorted Item[], turns: {id: Turn}, live?, info?, agentName?,
   *         hasMore, loadingEarlier, startedAt?, showUnrenderable?, showHooks?}
   * Returns {rows, dock, hidden}: `hidden` counts the items left out
   * (isUnrenderable, unless showUnrenderable; hook events, unless showHooks). A hidden item leaves nothing
   * behind: no row, no group of its own, and turns or folds it split stay one.
   */
  function project(state) {
    const all = state.items || [];
    const show = !!state.showUnrenderable, hooks = !!state.showHooks;
    const memo = state.memo || null;
    const groups = groupItems(all, show, hooks, memo);
    let shown = 0;
    for (const g of groups) shown += g.items.length;
    const hidden = all.length - shown;
    const first = groups.length ? groups[0].items[0] : null;
    const turns = state.turns || {};
    const live = state.live || null;
    const rows = [];
    const activity = live && live.activity ? live.activity : null;
    // Compacting is working too: the working row says it.
    const compacting = !!(activity && activity.state === 'compacting');
    const working = compacting || !!(activity && activity.state === 'working');
    // The source's own words for what it does now ("Bash go test"; `activity.label`), one line:
    // the working row says them instead of its own guess.
    const said = activity && activity.label ? String(activity.label).split('\n')[0].trim() || null : null;

    // Messages this client sent that the record does not show yet: a user message each.
    const sent = (state.sent || []).map(sentRow);

    // Top of the list (P0-16).
    if (state.hasMore || state.loadingEarlier) rows.push({ key: 'top', type: 'top', ver: state.loadingEarlier ? 'loading' : 'more', loading: !!state.loadingEarlier });
    else if (shown) rows.push({ key: 'top', type: 'top', ver: 'start' + (first.created_at || ''), start: first.created_at || null });

    if (!shown) {
      // Not loaded yet (no snapshot since the page was reset: a pane shown for the first time, a slow
      // machine, a reconnect): loading, never "No messages yet". Failed to load: said.
      if (state.loaded === false) {
        rows.push(state.loadError ? { key: 'loadfail', type: 'loadfail', ver: state.loadError, reason: state.loadError } : { key: 'loading', type: 'loading', ver: 'loading' });
        return { rows, dock: dock(state, rows), hidden };
      }
      if (sent.length) rows.push(...sent);
      // Nothing to draw (or only hidden items, with no earlier page to load).
      else if (!state.hasMore && !state.loadingEarlier || !all.length) {
        rows.push({ key: 'empty', type: 'empty', ver: JSON.stringify([state.info && state.info.cwd, state.info && state.info.branch, activity && activity.state]) });
      }
      return { rows, dock: dock(state, rows), hidden };
    }

    // The newest compaction dims what came before it.
    let compactionId = null;
    for (let i = groups.length - 1; i >= 0 && compactionId == null; i--) compactionId = groups[i].compaction;
    let dim = compactionId != null;

    let lastTurnId = null;
    for (let i = groups.length - 1; i >= 0 && !lastTurnId; i--) lastTurnId = groups[i].turnId;
    // Live work: running calls of the last turn (a call of an older turn
    // left running is a record that never said how it ended), and every
    // call whose launched task still runs.
    const launches = runningLaunches(live);
    const isLive = it => it.kind === 'tool_call' && (launches.has(it.id) || (RUN.has(it.state) && !!it.turn_id && it.turn_id === lastTurnId));

    // A group's rows depend on its items (each upsert is a new object), its turn (id and revision:
    // a turn that changes gets a new revision, 03.03 §8), whether rows are dimmed where it starts,
    // whether it holds the newest compaction and the calls whose launched task runs; the last
    // turn's groups also on the live state, so they are always projected again. The rest keep the
    // rows they had (`g.memo`, with `state.memo` the groups live across calls) while all of that
    // is the same: a change projects only the groups it touches.
    const launchSig = memo && launches.size ? [...launches.keys()].sort().join(' ') : '';

    let push = r => { if (dim) r.dim = true; rows.push(r); }, projected = 0;
    const into = out => r => { if (dim) r.dim = true; out.push(r); };
    // A turn's opening (its origin line) goes with its first group only.
    const seenTurns = new Set();

    for (const g of groups) {
      const turn = g.turnId ? turns[g.turnId] : null;
      const first = !!g.turnId && !seenTurns.has(g.turnId);
      if (g.turnId) seenTurns.add(g.turnId);
      const memoable = memo && !(g.turnId && g.turnId === lastTurnId);
      let groupRows = null;
      const turnKey = turn ? turn.id + '@' + turn.revision : '', cKey = g.compaction === compactionId ? compactionId : null;
      if (memoable) {
        const m = g.memo;
        if (m && m.turnKey === turnKey && m.dim === dim && m.cKey === cKey && m.launchSig === launchSig && m.first === first) {
          for (const r of m.rows) rows.push(r);
          dim = m.dimOut;
          continue;
        }
        groupRows = [];
        push = into(groupRows);
      }
      projected++;
      const dimIn = dim;
      projectGroup(g, turn, first);
      if (memoable) {
        for (const r of groupRows) rows.push(r);
        g.memo = { turnKey, dim: dimIn, cKey, launchSig, first, rows: groupRows, dimOut: dim };
        push = into(rows);
      } else g.memo = null;
    }
    // `projected`: the groups projected afresh this time (the perf guard counts them).
    if (memo) memo.projected = projected;

    function projectGroup(g, turn, first) {
      // A turn that started without the user (03.03 §5, P1-19): its origin opens it.
      const line = first ? originLine(turn) : null;
      if (line) push({ key: 'origin:' + turn.id, type: 'origin', ver: JSON.stringify([turn.origin, turn.started_at || null]), turn, line });
      const recordRunning = !!(turn && turn.state === 'running');
      const isLast = g.turnId && g.turnId === lastTurnId;
      const gi = g.items;
      const liveWork = !!turn && gi.some(isLive);
      // Work still running keeps the turn running, whatever its record says.
      const running = recordRunning || liveWork;

      // The final answer of a turn: the one the agent's record marks as
      // final (`final`: Codex final_answer, Claude Code end_turn, opencode /
      // pi stop), wherever later records of the turn fall (a background
      // command ending after the reply); without a mark, the last answer
      // after the last tool.
      // An answer a blocked hook interrupted (a Stop hook: `hook.target` names
      // it) is interim: the agent goes on, it is never the turn's answer.
      // A hidden hook event (showHooks off) still does: the group keeps it aside.
      const continued = continuedAnswers(g.quiet.length ? gi.concat(g.quiet) : gi);
      const candidate = it => isAnswerCandidate(it) && !continued.has(it.id);
      let lastTool = -1;
      // A run's `work` item with calls stands for its last call (`last_position`: no other item of the turn is inside a run).
      gi.forEach((it, i) => { if (it.kind === 'tool_call' || (it.kind === 'work' && it.tool_calls)) lastTool = i; });
      let answerIdx = -1;
      for (let i = gi.length - 1; i >= 0; i--) if (candidate(gi[i]) && gi[i].final) { answerIdx = i; break; }
      const marked = answerIdx >= 0;
      if (!marked) for (let i = gi.length - 1; i > lastTool; i--) if (candidate(gi[i])) { answerIdx = i; break; }

      // Thinking is work like tools ("Thought" folded into Worked):
      // an ended turn with any work has its one fold, also without tools.
      const hasWork = gi.some(it => WORK.has(it.kind));
      if (!running && turn && hasWork) {
        // One fold for the whole turn's work (design: "Done: fold + answer"),
        // work recorded after a marked answer included: the fold goes above
        // the answer, the answer stays the turn's last word.
        const work = gi.filter((it, i) => i !== answerIdx && (WORK.has(it.kind) || it.kind === 'assistant_message'));
        // What the turn changed (P1-07): one row under the answer (or after the turn's rows without one).
        const changes = changesRow(gi, turn);
        let placed = false;
        for (let i = 0; i < gi.length; i++) {
          const it = gi[i];
          if (it.id === compactionId) dim = false;
          if (i === answerIdx) {
            if (!placed && work.length) { placed = true; push(foldRow(work, turn, false, null, false, null, true)); }
            push(itemRow(it, turn, { final: true }));
            if (changes) push(changes);
            continue;
          }
          if (WORK.has(it.kind) || it.kind === 'assistant_message') {
            if (!placed) {
              placed = true;
              push(foldRow(work, turn, false, null, false, null, true));
            }
            continue;
          }
          push(itemRow(it, turn));
        }
        if (changes && answerIdx < 0) push(changes);
      } else {
        // Running (or no tools): runs of tool calls fold; the rest are rows.
        let run = [];
        let thinkingStep = false;
        const flush = tail => {
          const live = running && run.some(t => isLive(t) || (recordRunning && RUN.has(t.state)));
          // Thinking is a step of the fold like a running tool: only an assistant message
          // ends a fold. The agent works on after this run, the last turn's last run, and nothing
          // of it runs (a thinking block last, with or without text, or nothing recorded since the
          // call returned): the fold stays Working with one live row, "Thinking" (and the block's
          // title when it has one).
          // The last member (a run's `work` item is not a step; the member it last spans is carried while the turn runs).
          const last = lastMember(run);
          const thinking = !!tail && !live && !!last && recordRunning && isLast && working && !compacting
            ? (last.kind === 'reasoning' ? last : true) : null;
          // A turn kept running by live work: a fold of ended work has no duration of its own.
          if (run.length) push(foldRow(run, turn, live || !!thinking, isLive, !recordRunning, thinking));
          if (thinking) thinkingStep = true;
          run = [];
        };
        // Work recorded after a marked answer is drawn above it (with the
        // run of tools right before it, when there is one): the answer stays last.
        let order = gi.map((_, i) => i);
        if (marked) {
          const late = order.filter(i => i > answerIdx && (gi[i].kind === 'tool_call' || gi[i].kind === 'reasoning' || gi[i].kind === 'work' || (gi[i].kind === 'peer_message' && g.turnId)));
          if (late.length) {
            const rest = order.filter(i => !late.includes(i));
            const at = rest.indexOf(answerIdx);
            order = [...rest.slice(0, at), ...late, ...rest.slice(at)];
          }
        }
        for (const i of order) {
          const it = gi[i];
          if (it.id === compactionId) dim = false;
          if (it.kind === 'tool_call' || it.kind === 'reasoning' || it.kind === 'work' || (it.kind === 'peer_message' && g.turnId)) { run.push(it); continue; }
          flush();
          const ends = !running && i === answerIdx;
          push(itemRow(it, turn, { final: ends, work: it.kind === 'assistant_message' && ((running && it.phase === 'commentary') || continued.has(it.id)),
                                   usage: ends && turn && !hasWork ? turn.usage : null }));
        }
        flush(true);
        // Working with no tool running: the same block with the spinner (Work fold, "Working, no tool yet").
        if (recordRunning && isLast && working) {
          const last = lastMember(gi);
          const toolRunning = last && last.kind === 'tool_call' && (last.state === 'running' || last.state === 'preparing');
          if (compacting && !isCompactingItem(last)) push(compactingRow('working:' + g.turnId, activity.since));
          else if (!toolRunning && !compacting && !thinkingStep) {
            const writing = last && last.kind === 'assistant_message' && last.phase !== 'commentary';
            // From every item of the turn: hidden thinking is still thinking.
            const onlyPrompt = gi.every(x => x.kind === 'user_message') && (!hidden || all.filter(x => x.turn_id === g.turnId).every(x => x.kind === 'user_message'));
            const label = writing ? 'Writing…' : onlyPrompt ? 'Waiting for ' + (state.agentName || 'the agent') + '…' : said || 'Thinking…';
            push({ key: 'working:' + g.turnId, type: 'working', ver: (writing ? 'w' : onlyPrompt ? 'p' : 't') + (turn.started_at || '') + label, label,
                   writing, waiting: onlyPrompt, since: activity.since || turn.started_at || null });
          }
        }
      }
      // The record says the turn ended, nothing of it runs, but the terminal
      // says the agent works (Codex background terminals, a command a stop
      // left running, work the record does not show): still working.
      if (!running && isLast && working && turn && turn.state !== 'running') {
        if (compacting) { if (!isCompactingItem(gi[gi.length - 1])) push(Object.assign(compactingRow('working:' + g.turnId, activity.since), { after: true })); }
        else push({ key: 'working:' + g.turnId, type: 'working', ver: 'a' + (activity.since || '') + (said || ''), label: said || 'Working…', writing: false, waiting: false, since: activity.since || null, after: true });
      }
      // Turn endings that are not an answer's own (Turn outcome).
      if (turn && turn.state === 'ended' && turn.outcome && turn.outcome !== 'completed' && !liveWork) {
        const answerEnded = answerIdx >= 0 && gi[answerIdx].ending;
        if (!(answerEnded && (turn.outcome === 'truncated' || turn.outcome === 'refused'))) {
          push({ key: 'outcome:' + turn.id, type: 'outcome', ver: turn.revision, turn });
        }
      }
    }
    // After everything recorded, before the working row.
    if (sent.length) {
      let at = rows.length;
      while (at > 0 && rows[at - 1].type === 'working') at--;
      rows.splice(at, 0, ...sent);
    }
    const d = dock(state, rows);
    // The terminal's working after an ended last turn is live work outside the last turn (the source
    // says working while its records say work runs): the work strip says it; no second, wordless "Working…".
    const out = liveOutsideLast(rows, lastTurnId) ? rows.filter(r => !(r.type === 'working' && r.after)) : rows;
    return { rows: out, dock: d, hidden };
  }

  /** A fold outside the last turn lists live work. Outside the last turn a call is live only while
   *  the task it launched runs (`isLive`), so that work is a task of the work strip. */
  function liveOutsideLast(rows, lastTurnId) {
    return rows.some(r => r.type === 'fold' && r.running && r.turn && r.turn.id !== lastTurnId && (r.live || []).length);
  }

  /**
   * Where an entry of this client's outbox is drawn:
   * - 'composer': the composer's own send; its text stays there, read-only, until it is delivered or refused;
   * - 'tray': a delivered prompt the agent holds (`held`: the outbox's `queue`, or the agent's queue
   *   showing it), or a stop, steer, edit or setting whose result is unknown, unconfirmed or refused
   *   (an answer: unknown or unconfirmed; its card says a refusal);
   * - 'transcript': any other prompt, a user message until the record shows it, with what is known under it;
   * - null: not drawn (a stop, steer, edit, answer or setting on its way or delivered).
   */
  function sendPlace(o, own, held) {
    if (own) return 'composer';
    if (o.kind !== 'prompt.submit') return o.unconfirmed || o.receipt === 'unknown' || (o.receipt === 'refused' && o.kind !== 'request.answer') ? 'tray' : null;
    return held && o.receipt === 'delivered' && !o.unconfirmed ? 'tray' : 'transcript';
  }
  /** A send drawn in the transcript ({id, text, state, note?, atts?}): a user message keyed by its command, its
   *  text and then its attachments (`atts`: the blocks its record will carry, 01.07 "Shown at once"). */
  function sentRow(s) {
    const id = 'sent:' + s.id;
    return { key: id, type: 'user', ver: 's' + JSON.stringify(s), sent: s,
             item: { id, kind: 'user_message', blocks: [...(s.text ? [{ type: 'text', body: { text: s.text } }] : []), ...(s.atts || [])] } };
  }

  // What started a turn (`turn.origin`, 03.03 §5). A prompt, a queued message or an unknown start
  // shows itself (the user's message, or nothing to say); the rest open the turn with a line (its
  // mark and words, the source's label after them), as does any other word the source gives with
  // its own label (the label is then the line).
  const ORIGIN_WORDS = { schedule: ['◷', 'Scheduled run'], background_task: ['↳', 'Started by a background task'], peer: ['✉', 'Message from another session'],
    hook: ['↻', 'Started by a hook'], goal: ['◎', 'Continuing the goal'], limit_reset: ['↻', 'Continued after the limit reset'],
    // A `!` command the user ran in the agent: the turn holds that command's row, no model call.
    shell: ['!', 'You ran a shell command'] };
  const ORIGIN_QUIET = new Set(['prompt', 'queued', 'unknown']);
  function originLine(turn) {
    const o = turn && turn.origin;
    if (!o || ORIGIN_QUIET.has(o.kind)) return null;
    const w = Object.prototype.hasOwnProperty.call(ORIGIN_WORDS, o.kind) ? ORIGIN_WORDS[o.kind] : null;
    if (w) return { mark: w[0], head: w[1], label: o.label || '' };
    return o.label ? { mark: '▸', head: o.label, label: '' } : null;
  }

  // A compaction while it runs is the working row (spinner, "Compacting context…"); once done, a divider.
  const isCompactingItem = it => !!it && it.kind === 'compaction' && it.state === 'running';
  function compactingRow(key, since) {
    return { key, type: 'working', ver: 'k' + (since || ''), label: 'Compacting context…', compacting: true, writing: false, waiting: false, since: since || null };
  }

  /** The last item that is not a run's `work` item (a run's `work` item sorts beside its first member). */
  function lastMember(items) {
    for (let i = items.length - 1; i >= 0; i--) if (items[i].kind !== 'work') return items[i];
    return items[items.length - 1];
  }

  function itemRow(it, turn, opt) {
    opt = opt || {};
    if (isCompactingItem(it)) return compactingRow(it.id, it.created_at);
    const type = it.kind === 'user_message' ? 'user'
      : it.kind === 'assistant_message' ? 'answer'
      : it.kind === 'reasoning' ? 'thinking'
      : it.kind === 'tool_call' ? 'fold'
      : it.kind;
    if (type === 'fold') return foldRow([it], turn, RUN.has(it.state));
    // `usage`: the answer ends a turn without work, so no Worked line gives the turn's usage; its footer does.
    const usage = opt.usage || null;
    return { key: it.id, type, ver: it.revision + (opt.final ? 'f' : '') + (opt.work ? 'w' : '') + (usage ? 'u' + turn.revision : ''), item: it, final: !!opt.final, work: !!opt.work, turn: turn || null, usage };
  }

  /**
   * What an ended turn changed (design P1-07), or null: the totals from `turn.summary` (the
   * core's counts) when it gives them, else summed from the edits; the files from the turn's
   * edit tools (their diff displays), in first-touched order, each with the edits that name it
   * (`parts`: item id and file index) for its inline diff. Nothing is made up: a summary
   * without edits on record gives the counts and no list.
   */
  function changesRow(items, turn) {
    const byPath = new Map();
    const ids = [];
    for (const it of items) {
      if (it.kind !== 'tool_call' || !it.display || it.display.type !== 'diff') continue;
      ids.push(it.id + '@' + it.revision);
      (it.display.files || []).forEach((f, idx) => {
        let e = byPath.get(f.path);
        if (!e) byPath.set(f.path, e = { path: f.path, status: 'M', move_to: null, added: 0, removed: 0, parts: [] });
        // The file's first edit decides added; a later delete or move says what became of it.
        if (!e.parts.length && f.op === 'add') e.status = 'A';
        if (f.op === 'delete') e.status = 'D';
        if (f.op === 'move') { e.status = 'R'; e.move_to = f.move_to || null; }
        e.added += f.added || 0;
        e.removed += f.removed || 0;
        e.parts.push({ id: it.id, idx });
      });
    }
    const files = [...byPath.values()];
    const s = (turn && turn.summary) || {};
    const n = s.files_changed != null ? s.files_changed : files.length;
    if (!n) return null;
    const sum = k => files.reduce((a, f) => a + f[k], 0);
    return { key: 'changes:' + turn.id, type: 'changes', ver: turn.revision + ':' + ids.join(','), turn, files, files_changed: n,
             add: s.added_lines != null ? s.added_lines : sum('added'), del: s.removed_lines != null ? s.removed_lines : sum('removed') };
  }

  // Live calls listed under a collapsed fold's summary (then "+N more running").
  const LIVE_ROWS = 3;

  /** `thinking`: the fold's live step is the agent thinking (no live call; see project): the
   * thinking item it shows, or true (none recorded yet); null otherwise. `whole`: the fold is the
   * ended turn's one fold, so the turn's totals (`turn.summary`) are its own; a section of a turn
   * (a run between messages) counts only its members' edits. */
  function foldRow(members, turn, running, isLive, partial, thinking, whole) {
    // Keyed by its first run's `work` item (it stays while its members load), else by its first member
    // that is always drawn: the same row (open or not, the reading position on it) whether hidden
    // thinking is shown or not.
    const runs = members.filter(m => m.kind === 'work').map(m => m.id);
    const key = 'fold:' + (runs.length ? runs[0] : (members.find(m => !isUnrenderable(m)) || members[0]).id);
    const liveItems = running ? members.filter(m => m.kind === 'tool_call' && (isLive ? isLive(m) : RUN.has(m.state)) ) : [];
    // A head (`head`) and its whole item have the same revision: the row is drawn again when the whole one comes.
    const ver = members.map(m => m.id + '@' + m.revision + (m.head ? 'h' : '')).join(',') + (running ? ':r' : '') + (thinking ? ':t' : '') + (turn ? ':' + turn.revision : '') + (liveItems.length ? ':l' + liveItems.map(m => m.id).join('+') : '');
    const current = running ? [...members].reverse().find(m => m.kind === 'tool_call' && RUN.has(m.state)) || liveItems[liveItems.length - 1] : null;
    return { key, type: 'fold', ver, items: members, runs, turn: turn || null, running: !!running, current: current || null, thinking: !!thinking, thought: thinking && thinking !== true ? thinking : null,
             live: liveItems.slice(0, LIVE_ROWS), moreLive: Math.max(0, liveItems.length - LIVE_ROWS),
             summary: foldSummary(members, turn && !whole ? Object.assign({}, turn, { summary: null }, partial ? { duration_ms: null, usage: null } : null) : turn, running) };
  }

  /** The key under which a member's own row is open (render.js: tool, think and peer rows). */
  function memberKey(m) {
    return m.kind === 'tool_call' ? 'tool:' + m.id : m.kind === 'reasoning' ? 'think:' + m.id : m.kind === 'peer_message' ? 'peer:' + m.id : null;
  }

  /**
   * What the drawn folds need that is not held (surface view, 03.03 §8.1 "Opening"):
   * - `runs`: the `work` items of open folds whose members were never read (`agent.items {runs, head: true}`);
   * - `since`: [{run, since}] an open fold's run whose revision moved since it was read: its members again
   *   above the newest member revision held (none held: read whole, in `runs`);
   * - `ids`: members whose own row is open (in an open fold, or a live call under a collapsed one) and that are
   *   held only as heads (`agent.items {ids}`).
   * `asked` ({runs: Map work id → revision read, whole: Map item id → revision read}) is what was asked
   * before; what is returned is added to it, so each need is asked once per revision. `isOpen(key)`: the page's.
   */
  function loadNeeds(rows, isOpen, asked) {
    const out = { runs: [], since: [], ids: [] };
    for (const r of rows) {
      if (r.type !== 'fold') continue;
      const open = isOpen(r.key);
      if (open) {
        for (const w of r.items) {
          if (w.kind !== 'work') continue;
          const had = asked.runs.get(w.id);
          if (had === w.revision) continue;
          asked.runs.set(w.id, w.revision);
          let held = null;
          if (had !== undefined) for (const m of r.items) if (inRun(w, m) && (held == null || cmpPos(held, m.revision) < 0)) held = m.revision;
          if (held != null) out.since.push({ run: w.id, since: held });
          else out.runs.push(w.id);
        }
      }
      for (const m of open ? r.items : r.live || []) {
        const k = m.head && memberKey(m);
        if (!k || !isOpen(k) || asked.whole.get(m.id) === m.revision) continue;
        asked.whole.set(m.id, m.revision);
        out.ids.push(m.id);
      }
    }
    return out;
  }

  /**
   * The whole items to read ahead of a click in an open fold (03.03 §8.1 "Opening": clicking a row is likely
   * next): its members still held as heads and not asked for at their revision. Marks them in `asked.whole`.
   * Only for a fold that is open; a closed fold reads nothing.
   */
  function wholeAhead(row, isOpen, asked) {
    if (!row || row.type !== 'fold' || !isOpen(row.key)) return [];
    const ids = [];
    for (const m of row.items) {
      if (!m.head || !memberKey(m) || asked.whole.get(m.id) === m.revision) continue;
      asked.whole.set(m.id, m.revision);
      ids.push(m.id);
    }
    return ids;
  }

  // ---------------------------------------------------------------
  // The dock above the composer (Above the composer, Plan and todo,
  // Tasks (sub-agents and background work), Limit banner, request cards, queue).

  function planSummary(plan) {
    const e = plan.entries || [];
    const done = e.filter(x => x.status === 'completed').length;
    const skipped = e.filter(x => x.status === 'skipped' || x.status === 'cancelled').length;
    const nowIdx = e.findIndex(x => x.status === 'in_progress');
    const finished = e.length > 0 && e.every(x => x.status === 'completed' || x.status === 'skipped' || x.status === 'cancelled');
    return { total: e.length, done, skipped, nowIdx, now: nowIdx >= 0 ? e[nowIdx] : null, finished };
  }

  function dock(state, rows) {
    const live = state.live || null;
    const out = { strips: [], banner: null, requests: [], queue: [], goal: null, schedules: [], auth: null };
    if (!live) return out;
    // The agent needs a sign-in in its terminal (`live.auth`, 03.03 §7): the sign-in card.
    out.auth = live.auth && live.auth.state ? live.auth : null;
    if (live.plan && (live.plan.entries || []).length) {
      out.strips.push({ key: 'plan', kind: 'plan', plan: live.plan, s: planSummary(live.plan) });
    }
    const tasks = live.tasks || [];
    // Tasks the user dismissed (finished ones, ones with no follow-up) leave the strip; running ones stay.
    const dismissed = new Set(state.dismissedTasks || []);
    const shown = tasks.filter(t => !(taskDismissable(t) && dismissed.has(t.id)));
    if (shown.length) out.strips.push(workStrip(shown, rows || []));
    // The front strip: running before finished, then the one changed most recently (here: list order).
    // The front strip is the last one drawn (it sits on top of the stack).
    out.strips.sort((a, b) => (stripDone(b) - stripDone(a)));
    const act = live.activity || {};
    if (live.limit) out.banner = { kind: 'limit', limit: live.limit };
    else if (live.retry) out.banner = { kind: 'retry', retry: live.retry };
    else if (act.freshness === 'stale') out.banner = { kind: 'stale', at: act.observed_at };
    out.requests = live.requests || [];
    out.queue = live.queue || [];
    // A goal the user dismissed leaves the pin; the same goal in another state, or a new goal, comes back.
    out.goal = live.goal && !(goalDismissable(live.goal) && dismissed.has(goalKey(live.goal))) ? live.goal : null;
    // Wakeups and schedules (`live.schedules`), soonest first; one without a next time last.
    const at = s => { const t = Date.parse(s.next_at || ''); return isNaN(t) ? Infinity : t; };
    out.schedules = (live.schedules || []).slice().sort((a, b) => at(a) - at(b));
    return out;
  }
  /**
   * Every task in one strip (sub-agents, background agents and shells, monitors, workflows), in the
   * source's order. It is also the running work a fold lists: a call is live outside its own turn only
   * while the task it launched runs (`launched_by`), so each task is one row, never a second one for
   * its call. `jump`: task id → {target, call}, the fold row that holds the call that launched it
   * (`launched_by`, or a launch whose `display.task_id` names the task), where that row is loaded.
   * `first`: the first running task, `since` its start (a resumed agent runs since its resume).
   */
  function workStrip(tasks, rows) {
    const foldOf = new Map();
    const byTask = new Map();
    for (const r of rows) {
      if (r.type !== 'fold') continue;
      for (const m of r.items || []) {
        if (m.kind !== 'tool_call') continue;
        foldOf.set(m.id, { key: r.key, item: m });
        const tid = m.display && m.display.task_id;
        if (tid != null && !byTask.has(tid)) byTask.set(tid, { key: r.key, item: m });
      }
    }
    const jump = {};
    for (const t of tasks) {
      const f = (t.launched_by && foldOf.get(t.launched_by)) || byTask.get(t.id);
      if (f) jump[t.id] = { target: f.key, call: f.item.id };
    }
    const first = tasks.find(taskRuns) || null;
    const launch = first && jump[first.id] ? foldOf.get(jump[first.id].call) : null;
    return { key: 'work', kind: 'work', tasks, running: tasks.filter(taskRuns).length, jump, first,
             since: first ? first.started_at || (launch && launch.item.started_at) || null : null };
  }
  function stripDone(s) {
    if (s.kind === 'plan') return s.s.finished ? 1 : 0;
    return s.running ? 0 : 1;
  }
  /** A goal the agent no longer pursues (met, stopped, a word this page does not know) can be dismissed;
   * an active or paused one cannot. */
  function goalDismissable(g) { const st = g.status || 'active'; return st !== 'active' && st !== 'paused'; }
  /** The goal as dismissed (kept with the conversation's dismissed tasks): its state, when it was set
   * and its objective (hashed), so a new goal or another state is a goal not dismissed. */
  function goalKey(g) {
    let h = 0x811c9dc5;
    for (const ch of String(g.objective || '')) { h ^= ch.codePointAt(0); h = Math.imul(h, 0x01000193) >>> 0; }
    return 'goal:' + (g.status || 'active') + ':' + (g.set_at || '') + ':' + h.toString(36);
  }

  const api = { project, loadNeeds, wholeAhead, memberKey, runningLaunches, taskDone, taskQuiet, taskRuns, taskDismissable, taskKind, goalKey, goalDismissable, LIVE_ROWS, isUnrenderable, isHook, cmpItem, cmpPos, insertionIndex, fmtDur, foldSummary, planSummary, diffCounts, originLine, sendPlace };
  if (typeof module === 'object' && module.exports) module.exports = api;
  root.YahuiChatProjection = api;
})(typeof globalThis !== 'undefined' ? globalThis : this);
