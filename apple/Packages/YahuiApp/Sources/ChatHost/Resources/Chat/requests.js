/* Request cards and the reasons Yahui cannot act (Permission request,
 * Questions, Plan approval, P0-07, P0-08, P0-09, P0-17, P1-17).
 *
 * Pure: no DOM and no app state, so it can move into the client library
 * with the projection. The card is drawn from the request the source gives
 * (`live.requests[]`: its options in its order, nothing added) and from the
 * one thing this page owns, its own answer while it is in flight. When the
 * request leaves the live state, wherever it was answered, its card goes.
 *
 * Tested with node: Tests/chat/requests.test.mjs.
 */
(function (root) {
  'use strict';

  /** Motion token settle-linger: buttons of a request that replaced the one answered are held this long. */
  const SETTLE_LINGER = 2400;
  /** An answer whose keys were pressed but whose request is still there after this long: "not confirmed". */
  const CONFIRM_WAIT = 4000;

  // The reasons Yahui cannot do something, in words (capability reasons of
  // 03.03 §7.3, text reasons of §9, answer refusals of §9). `{agent}` is the
  // agent's display name.
  const REASONS = {
    view_only: 'View only on this device', not_bound: 'No agent is bound to this terminal', binding_changed: 'The agent or its session changed',
    at_terminal_prompt: '{agent} is waiting at a terminal prompt', not_working: '{agent} is not working', status_unknown: "{agent}'s status is unknown",
    input_busy: 'Sending the previous message…', outcome_unknown: "An earlier message's result is unknown", offline: 'Offline', signed_out: '{agent} is signed out',
    not_supported: "{agent} doesn't support this", read_only_child: 'Subagents are read-only', agent_busy: "Can't do this while {agent} is working",
    dialog_unreadable: "Answer in the terminal: Yahui can't read this dialog.", not_ready: '{agent} is not ready',
    empty_text: 'Write a message first', text_too_large: 'The message is over 64 KiB', control_characters: 'The message has control characters',
    exits_agent: "Yahui doesn't send commands that quit {agent}: use the terminal", multiline_unsupported: "{agent} can't take line breaks from here",
    session_moved: '{agent} moved to another session in its terminal. This chat shows the session it started with; restart {agent} to follow it',
    setting_value_unknown: "{agent} doesn't offer that value",
    // A session check that bound nothing (`agent.verify_session`, NotVerifiedReason).
    panel_not_seen: "{agent} didn't show which session it's in. Look at the terminal: the command may be in its input box",
    session_unreadable: "Yahui couldn't read the session on {agent}'s panel. A wider pane may help",
    no_match: '{agent} named a session this terminal doesn\'t hold',
    session_unclear: "{agent} has another session open in its terminal besides the one this chat shows, and Yahui can't tell which one takes input. Use the terminal",
    session_unverified: "Read-only: without Herdr's integration Yahui can't tell in time if {agent} switched sessions in its terminal. Install it (herdr integration install) and restart {agent} to send from here, or use the terminal",
    // From the terminal's screen (typing gate).
    draft_present: "{agent}'s input box in the terminal has text you haven't sent",
    request_pending: 'Answer the request above first',
    menu_open: "A menu is open in {agent}'s terminal",
    screen_unknown: "Yahui doesn't recognise {agent}'s screen right now",
    answer_in_terminal: 'Answer this in the terminal',
    nothing_held: '{agent} holds no queued message now',
    // Answers (nothing was pressed unless said).
    request_gone: 'Not answered: this dialog is no longer open in the terminal',
    request_changed: 'Not answered: the terminal shows a different request now. Read it before answering',
    option_gone: 'Not answered: that choice is no longer offered',
    text_unsupported: 'This answer needs text: answer it in the terminal',
    selection_not_confirmed: "Not answered: Yahui couldn't confirm the choice in the terminal",
    not_delivered: 'Not answered: it never reached the machine',
    not_sent: 'Not answered: the connection failed',
    // A launch (03.03 §2.2): why it needs the terminal (`signed_out`, `screen_unknown` above), and an answer or
    // a message for a launch the terminal no longer has.
    first_run_setup: '{agent} shows its first-run setup: finish it in the terminal',
    launch_timeout: '{agent} is taking longer than expected to start',
    command_not_found: "{agent} wasn't found on this machine",
    agent_exited: '{agent} ended: the terminal is back at its shell',
    launch_ended: '{agent} is no longer starting in this terminal',
  };
  /** Reasons the terminal itself can resolve: shown with Open terminal. */
  const TERMINAL_HELPS = new Set(['draft_present', 'menu_open', 'screen_unknown', 'at_terminal_prompt', 'dialog_unreadable', 'answer_in_terminal',
    'text_unsupported', 'selection_not_confirmed', 'request_pending', 'session_moved', 'session_unclear', 'session_unverified', 'exits_agent']);
  /** `unavailable_detail` of a request answered in the terminal: why, in one sentence each
   * (every code the source sets: Tests/chat/request-reasons.json). An unknown code gets the
   * generic line, with the code shown under it so it can be reported. */
  const IN_TERMINAL = {
    // Several questions Yahui does not answer together: a dialog that shows them one at a time, or
    // questions taken together once the terminal shows one answered or another than the first (03.03 §9).
    multiple_questions: "Answer in the terminal: {agent} asks several questions at once, and Yahui can't answer them together as the terminal shows them now",
    multi_select: "Answer in the terminal: this question takes several choices, which Yahui doesn't pick",
    unknown_dialog: "Answer in the terminal: Yahui doesn't know this dialog",
    selection_unreadable: "Answer in the terminal: Yahui can't see which choice is selected",
    no_options: "Answer in the terminal: this asks for a typed answer, and Yahui doesn't type answers",
    open_key_unknown: "Answer in the terminal: Yahui doesn't know the key that opens this question in {agent}",
    menu_open: "Answer in the terminal: a menu is open over {agent}'s input box. Close it to answer here",
    question_not_in_record: "Answer in the terminal: Yahui can't match this question to {agent}'s record yet",
    // Set by earlier sources (no longer): text in the input box held the question back.
    draft_in_input: "Answer in the terminal: {agent}'s input box has text you haven't sent. Send or clear it to answer here",
    input_unreadable: "Answer in the terminal: Yahui can't tell whether {agent}'s input box is empty",
  };

  function words(code, agent, fallback) {
    const w = REASONS[code];
    return (w || fallback || code || '').replace(/\{agent\}/g, agent || 'The agent');
  }
  /** Why a request is answered in the terminal: {text, code} (code: the raw detail when it has no words of its own). */
  function inTerminal(detail, agent) {
    const w = IN_TERMINAL[detail];
    if (w) return { text: w.replace(/\{agent\}/g, agent || 'The agent'), code: null };
    return { text: words('answer_in_terminal', agent), code: detail || null };
  }
  const helpsInTerminal = code => TERMINAL_HELPS.has(code);

  const KICKER = {
    permission: 'Needs permission', question: '{agent} is asking', plan_approval: 'Plan approval', mode_exit: 'Mode change',
    form: 'Needs input', url: 'Open a link', auto_review: 'Auto-review', peer_message: 'Message waiting', sign_in: 'Sign in', other: '{agent} is asking',
    // Trust prompts (a folder, hooks) at a launch (03.03 §2.2, after the agent's name on its card) or in a conversation.
    trust: 'Trust', yolo_confirm: 'YOLO mode',
  };

  /** How an option reads: primary (the first allow/submit), danger (deny, reject), quiet (cancel, skip), plain.
   *  On a question (request kind `question`), declining is no danger: it ends the agent's questions without
   *  answers and lets the user talk ("Chat about this"), so it reads quiet, as Cancel and Skip do. An `open`
   *  option (another view of the dialog) grants nothing and refuses nothing: plain, never primary. */
  function tone(o, i, options, requestKind) {
    if (/^decline/.test(o.kind || '') && requestKind === 'question') return 'quiet';
    if (/^reject|^decline/.test(o.kind || '')) return 'danger';
    if (o.kind === 'cancel' || o.kind === 'skip') return 'quiet';
    const first = options.findIndex(x => !/^reject|^decline|^cancel$|^skip$|^open$/.test(x.kind || ''));
    return i === first ? 'primary' : '';
  }

  /** A reason in words; one this page has no words for: a plain line, the code kept to show. */
  function known(code, agent) {
    return REASONS[code] ? { why: words(code, agent), code: null } : { why: "Can't answer this here", code };
  }

  /** Whether this request can be answered from here, and if not why and whether the terminal helps. */
  function answerability(r, env) {
    const agent = env.agentName;
    if (env.readOnly) return { ok: false, flat: true, why: words('view_only', agent), terminal: false };
    if (r.unavailable === 'dialog_unreadable') return { ok: false, flat: true, why: words('dialog_unreadable', agent), terminal: true };
    if (r.unavailable === 'answer_in_terminal') {
      const t = inTerminal(r.unavailable_detail, agent);
      return { ok: false, flat: true, why: t.text, code: t.code, terminal: true };
    }
    if (r.unavailable) return Object.assign({ ok: false, terminal: true }, known(r.unavailable, agent));
    const caps = env.capabilities || {};
    if ((caps.available || []).includes('request.answer')) return { ok: true };
    const u = (caps.unavailable || {})['request.answer'];
    if (u === 'view_only') return { ok: false, flat: true, why: words('view_only', agent), terminal: false };
    if (u === 'answer_in_terminal' || u === 'dialog_unreadable') return { ok: false, flat: true, why: words(u, agent), terminal: true };
    if (u) return Object.assign({ ok: false, terminal: true }, known(u, agent));
    return { ok: false, why: `${agent || 'This agent'} can't be answered from Yahui · answer in the terminal`, terminal: true };
  }

  /** Typed text in a line of words (a pending line): its first line. */
  const firstLine = s => s.trim().split(/\r?\n/)[0];

  /**
   * A request that takes every question together (`answer_by: questions`, 03.03 §6): each question
   * with its options and this page's answer to it (`given`: question id → {ids, text, other}: the
   * options chosen, the text typed, and on a question of one choice whether the text is its answer;
   * an id that is not one of that question's options does not count), and the submit option: enabled
   * once every question has an answer; `answers` is then the `request.answer` entries, in the
   * questions' order, and `summary` the answers in words (the pending line). `off`: nothing can be
   * chosen, typed or pressed now.
   * A question of several choices (`multi_select`) takes any number of its options. Where the source
   * types text (`types_text`), a question that `allows_text` has a text entry (`entry`): on a question
   * of one choice the text is its answer in place of an option once chosen (`other`, the text kept when
   * an option is chosen again); on one of several it is one more choice, counted when not blank.
   */
  function together(r, a, off, given) {
    const mine = (a.ok && given) || {};
    const types = r.types_text === true;
    const questions = (r.questions || []).map(q => {
      const multi = q.multi_select === true;
      const g = mine[q.id] || {};
      const valid = (q.options || []).map(o => o.id).filter(id => (g.ids || []).includes(id));
      const value = typeof g.text === 'string' ? g.text : '';
      const entry = types && q.allows_text === true ? { value, on: multi ? !!value.trim() : !!g.other, disabled: off } : null;
      const chosen = multi ? valid : entry && entry.on ? [] : valid.slice(0, 1);
      // The text the answer carries, as typed: only where it is the answer (or part of it) and not blank.
      const said = entry && entry.on && value.trim() ? value : null;
      const options = (q.options || []).map(o => ({ id: o.id, label: o.label, description: o.description || null, disabled: off, on: chosen.includes(o.id) }));
      return { id: q.id, header: q.header || null, text: q.text || '', multi, typed: q.allows_text === true, entry, options, chosen, said, answered: chosen.length > 0 || said != null };
    });
    const sub = (r.options || []).find(o => o.kind === 'submit') || (r.options || [])[0] || null;
    const complete = questions.length > 0 && questions.every(q => q.answered);
    const words = q => [...q.options.filter(o => o.on).map(o => o.label), ...(q.said != null ? [firstLine(q.said)] : [])].join(', ');
    const submit = {
      disabled: off || !complete || !sub, why: complete ? '' : 'Answer every question',
      option: sub ? sub.id : null, label: sub ? sub.label : 'Submit',
      answers: complete ? questions.map(q => Object.assign({ question_id: q.id, option_ids: q.chosen.slice() }, q.said != null ? { text: q.said } : {})) : null,
      summary: complete ? questions.map(words).join(' · ') : null,
    };
    return { questions, submit };
  }

  /**
   * What the card of request `r` shows now. `env`: agentName, readOnly,
   * capabilities, answer (this page's answer state, see `reduce`), now (ms),
   * selected (question: the chosen option id), texts (question: option id →
   * the text typed for it), chosen (questions answered together: question id
   * → {ids, text, other}, see `together`). Its `options` are the buttons, its
   * `opens` the options of kind `open` (drawn as a list in the body), both in
   * the source's order and with the same fields.
   */
  function card(r, env) {
    const a = answerability(r, env);
    const st = env.answer || {};
    const now = env.now || 0;
    const mine = st.inflight && st.inflight.requestId === r.id ? st.inflight : null;
    const held = !!(st.holdUntil && now < st.holdUntil && st.heldFrom !== r.id);
    const confirmLate = mine && mine.delivered && now - mine.deliveredAt >= CONFIRM_WAIT;
    const busy = !!mine && !confirmLate;
    let status = null;
    if (mine && !confirmLate) status = { kind: 'sending', text: mine.delivered ? `${mine.label} · sent, waiting for ${env.agentName || 'the agent'}…` : `Answering · ${mine.label}…` };
    else if (confirmLate) status = { kind: 'note', text: `${mine.label} · sent, not confirmed: the request is still open` };
    else if (st.note && (st.note.requestId === r.id || (st.note.reason === 'request_changed' && st.note.current === r.id))) {
      status = { kind: 'note', text: words(st.note.reason, env.agentName, st.note.message), terminal: helpsInTerminal(st.note.reason) };
    }
    // Every question together: one block each and one Submit (`together`), never the one-question card.
    const all = r.answer_by === 'questions' ? together(r, a, !a.ok || busy || held, env.chosen) : null;
    const question = !all && r.kind === 'question' && (r.questions || []).length === 1 ? r.questions[0] : null;
    const inQuestion = new Set(question ? question.options.map(o => o.id) : []);
    // A question that takes no free text (`allows_text: false`): no "Other" typed in the terminal.
    const noText = !!question && question.allows_text === false;
    // Where the source types an answer's text (`types_text`), a choice that takes text is typed on the
    // card (`entry`); elsewhere, and on a card answered only in the terminal, it is typed in the terminal.
    const typesHere = !!question && r.types_text === true && !a.flat;
    const drawn = (r.options || []).filter(o => !(noText && o.takes_text)).map((o, i, all) => {
      const entry = !!o.takes_text && typesHere && inQuestion.has(o.id);
      const terminal = !!o.takes_text && !entry;
      let disabled = !a.ok || busy || held;
      let why = !a.ok ? a.why : busy ? 'Answering…' : held ? 'A new request: read it first' : terminal ? 'Needs text: opens the terminal' : (o.description || '');
      if (terminal && a.ok && !a.flat) { disabled = busy || held; }
      // `scope` and `rule`: what an "always" option saves and where, in the source's words.
      // `deflt`: the option the source chooses by itself at the deadline (`default_option`).
      return { id: o.id, label: o.label, description: o.description || null, scope: o.scope || null, rule: o.rule || null, kind: o.kind, tone: tone(o, i, all, r.kind), terminal, entry, disabled, why,
               choice: inQuestion.has(o.id), busy: !!(mine && mine.optionId === o.id && busy), deflt: !!r.deadline && r.default_option === o.id };
    });
    // `open` options (another view of the same dialog: a hook list's rows, "Review hooks") are a list in the
    // card's body (`opens`), apart from the buttons (`options`).
    const isOpen = o => o.kind === 'open' && !o.choice;
    const options = drawn.filter(o => !isOpen(o));
    const opens = drawn.filter(isOpen);
    // A question card not answered here (view only, or in the terminal): every question it asks, in its order,
    // to read: its header, its text, its options with their descriptions; an option the request takes as text
    // is typed in the terminal, and none is listed where the question takes no text.
    const asText = new Set((r.options || []).filter(o => o.takes_text).map(o => o.id));
    const read = a.flat && (all || r.kind === 'question') && (r.questions || []).length ? r.questions.map(q => ({
      header: q.header || null, text: q.text || '',
      options: (q.options || []).filter(o => !(q.allows_text === false && asText.has(o.id)))
        .map(o => ({ label: o.label, description: o.description || null, terminal: asText.has(o.id) })),
    })) : null;
    // A choice counts only on a card answered from here.
    const chosen = question && a.ok ? options.find(o => o.id === env.selected && o.choice) : null;
    // A choice typed on the card: answered with its text, once the text is not blank.
    const typed = chosen && chosen.entry ? ((env.texts || {})[chosen.id] || '') : null;
    const needsText = typed != null && !typed.trim();
    return {
      id: r.id, kind: r.kind,
      kicker: (KICKER[r.kind] || r.kind).replace(/\{agent\}/g, env.agentName || 'The agent'),
      title: r.title || null,
      // Only when the source gives one (03.03 §6): the time left, on the option it then chooses, else on the card.
      deadline: r.deadline || null,
      // `blocking: false`: the agent keeps working while it waits (an asynchronous question).
      blocking: r.blocking !== false,
      requester: r.requester && r.requester.name || null,
      flat: !!a.flat, why: a.ok ? null : a.why, terminal: !a.ok && a.terminal !== false,
      // The reason's code when it has no words of its own (shown small, so it can be reported).
      code: a.ok ? null : a.code || null,
      options, opens, question, questions: all ? all.questions : null, read,
      // Question: radio rows for its choices, the rest (Cancel) in the foot, Submit once a choice is made
      // (a choice typed on the card: once its text is not blank; `text` is then the answer's, as typed).
      submit: all ? all.submit : question ? { disabled: !a.ok || busy || held || !chosen || needsText, why: !chosen ? 'Choose an answer' : needsText ? 'Type your answer' : '',
        option: chosen ? chosen.id : null, terminal: !!(chosen && chosen.terminal), text: typed != null && !needsText ? typed : null } : null,
      status, held, busy,
    };
  }

  // ---------------------------------------------------------------------
  // This page's answer: in flight until the request leaves (or is refused).

  /**
   * state = {inflight?: {requestId, optionId, label, commandId?, delivered?, deliveredAt?, at},
   *          note?: {requestId, reason, message?, current?}, holdUntil?, heldFrom?}
   * events: {type:'send', requestId, optionId, label, now}
   *         {type:'result', requestId?, commandId?, receipt, reason?, message?, now}   (the submission's or the outbox's receipt)
   *         {type:'live', requests, now}                                              (the live state changed)
   */
  function reduce(state, ev) {
    const s = Object.assign({}, state || {});
    const ids = reqs => new Set((reqs || []).map(r => r.id));
    switch (ev.type) {
      case 'send':
        s.inflight = { requestId: ev.requestId, optionId: ev.optionId, label: ev.label, at: ev.now };
        s.note = null; s.holdUntil = 0; s.heldFrom = null;
        return s;
      case 'result': {
        const f = s.inflight && Object.assign({}, s.inflight);
        if (!f || (ev.commandId && f.commandId && ev.commandId !== f.commandId) || (ev.requestId && ev.requestId !== f.requestId)) return s;
        if (ev.commandId) f.commandId = ev.commandId;
        if (ev.receipt === 'pending') { s.inflight = Object.assign({}, f); return s; }
        if (ev.receipt === 'delivered') { s.inflight = Object.assign({}, f, { delivered: true, deliveredAt: f.deliveredAt || ev.now }); return s; }
        s.inflight = null;
        if (ev.receipt === 'unknown') { s.note = { requestId: f.requestId, reason: 'outcome_unknown' }; return s; }
        s.note = { requestId: f.requestId, reason: ev.reason || 'not_sent', message: ev.message || null };
        if (ev.reason === 'request_changed') { s.holdUntil = ev.now + SETTLE_LINGER; s.heldFrom = f.requestId; }
        return s;
      }
      case 'live': {
        const now = ids(ev.requests);
        if (s.inflight && !now.has(s.inflight.requestId)) s.inflight = null; // answered (anywhere): the card goes
        if (s.note) {
          if (s.note.reason === 'request_changed') {
            // The words go with the request that replaced the one answered, and leave with it.
            if (s.note.current) { if (!now.has(s.note.current)) s.note = null; }
            else {
              const cur = (ev.requests || []).find(r => r.id !== s.note.requestId);
              if (cur) s.note = Object.assign({}, s.note, { current: cur.id });
              else if (!now.has(s.note.requestId)) s.note = null;
            }
          } else if (!now.has(s.note.requestId)) s.note = null;
        }
        return s;
      }
    }
    return s;
  }

  /** Why Send is off, for the line above the box, from `prompt.submit`'s capability reason: its words (every
   *  reason has its own; one this page does not know, a plain sentence) and whether Open terminal helps (not
   *  for a dialog: the card is the way); null when there is no reason. */
  function composerHint(sendReason, agent) {
    if (!sendReason) return null;
    return { reason: sendReason, text: words(sendReason, agent, "Can't send from here right now"), terminal: sendReason !== 'request_pending' && TERMINAL_HELPS.has(sendReason) };
  }

  // Send anyway (03.03 §9): a message held back on Yahui's own reading of the screen or state may be sent
  // with `force`. Whether it may is a field (a refusal's `overridable`, `capabilities.overridable`, a launch's
  // `overridable`), never the reason word; the words below only say what sending anyway does.

  /** A version as people say it: `0.174.0` → `0.174` (a patch of 0 left out), else as given. */
  const shortVersion = v => String(v).replace(/^(\d+\.\d+)\.0$/, '$1');
  /** A refusal (or a launch) in one sentence: with the agent's version (`diagnosis.agent_version`), that Yahui
   *  doesn't support that version yet; else its reason's words. `x`: {reason, message?, diagnosis?}. */
  function refusalWords(x, agent) {
    const v = x && x.diagnosis && x.diagnosis.agent_version;
    if (v) return `Yahui doesn't support ${agent || 'the agent'} ${shortVersion(v)} yet`;
    return words(x && x.reason, agent, x && x.message);
  }
  /** The confirmation before sending anyway, one sentence: the screen not checked, the text typed as is; for a
   *  draft in the agent's box (`draft_present`), added to it. */
  function anywayWords(reason, agent) {
    const n = agent || 'the agent';
    return reason === 'draft_present'
      ? `Yahui can't check ${n}'s screen, so the text is typed as is, added to what is already in the terminal's input box.`
      : `Yahui can't check ${n}'s screen, so the text is typed into the terminal as is.`;
  }

  /** The tool call a pending request is about (`tool_call`): the kind of request, for its "Needs approval" mark.
   *  A request that does not block (`blocking: false`) leaves the call as it is: the agent works on. */
  function asking(requests, toolId) {
    const r = (requests || []).find(x => x.tool_call === toolId && x.blocking !== false);
    return r ? (r.kind === 'permission' || r.kind === 'auto_review' ? 'Needs approval' : 'Waiting for your answer') : null;
  }

  /**
   * What the page draws for a launch (`Terminal.launch`, 03.03 §2.2), from its state alone:
   *   start     starting, ready (and a state word this page does not know): the agent's mark, "Starting <agent>…"
   *   ask       asking: the ask, drawn as a request card
   *   signin    needs_terminal, signed_out: the sign-in card
   *   terminal  any other needs_terminal: the reason in one sentence, the screen's line, Open terminal
   * `holds`: a message sent now waits for the agent; `ready`: a waiting message goes now (launch.send);
   * `final`: the agent cannot become ready any more; `anyway`: needs_terminal with `overridable`, a message may
   * be sent anyway (launch.send with force); `diagnosis`: what the screen looked like (the card's Details), and
   * with its agent version the sentence names it. Null: no launch.
   */
  function launchView(l, agent) {
    if (!l) return null;
    if (l.state === 'asking' && l.ask) return { view: 'ask', holds: true, ready: false, final: false };
    if (l.state === 'needs_terminal') {
      const reason = l.reason || null;
      return {
        view: reason === 'signed_out' ? 'signin' : 'terminal', holds: false, ready: false,
        final: reason === 'command_not_found' || reason === 'agent_exited', reason,
        text: l.diagnosis && l.diagnosis.agent_version ? refusalWords(l, agent)
          : REASONS[reason] ? words(reason, agent) : `${agent || 'The agent'} needs you in the terminal`,
        anyway: l.overridable === true, diagnosis: l.diagnosis && l.diagnosis.screen_shape ? l.diagnosis : null,
        // One line as the source gives it (at most 200 characters).
        detail: l.detail ? firstLine(String(l.detail)) || null : null,
      };
    }
    return { view: 'start', holds: true, ready: l.state === 'ready', final: false, text: `Starting ${agent || 'the agent'}…` };
  }

  const api = { card, reduce, words, inTerminal, composerHint, helpsInTerminal, asking, answerability, firstLine, launchView, refusalWords, anywayWords, shortVersion, REASONS, IN_TERMINAL, TERMINAL_HELPS, SETTLE_LINGER, CONFIRM_WAIT };
  if (typeof module === 'object' && module.exports) module.exports = api;
  root.YahuiChatRequests = api;
})(typeof globalThis !== 'undefined' ? globalThis : this);
