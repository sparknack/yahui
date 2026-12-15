/* The composer's slash menu and the model / effort chips (Slash commands
 * and skills P1-04, Configuration and modes P1-02).
 *
 * Pure: no DOM and no app state. The list is what the source gives
 * (`agent.commands`: the agent's built-in table pinned to a version, the
 * user's and the project's command and skill files, each with provenance
 * and a behaviour class); nothing is added here and no agent is named in
 * the logic. Choosing a row inserts its text; sending goes the normal prompt
 * path, typed as written. The chips show the agent's value now (the screen's
 * status line where the source read one, else the record).
 *
 * Tested with node: Tests/chat/commands.test.mjs.
 */
(function (root) {
  'use strict';

  /** The command word being typed: the draft is `/word` or `$word` with nothing after it. */
  function query(draft) {
    const m = /^\s*([/$])([^\s/]*)$/.exec(draft || '');
    return m ? { sigil: m[1], word: m[2].toLowerCase() } : null;
  }

  function nameOf(c) { return (c.text || '').replace(/^[/$]/, '').toLowerCase(); }

  /**
   * The menu for a draft: `null` when closed (the draft is not a command
   * word, or the user closed it for this word), else `{rows, total, empty,
   * loading, unlisted}`. Rows: prefix matches first, then matches inside the
   * name, then matches in the description (three letters or more); each `{c, at, len}` (`at`/`len`
   * mark the match in the name).
   */
  function menu(draft, list, closedFor) {
    const q = query(draft);
    if (!q || (closedFor != null && closedFor === draft)) return null;
    if (list == null) return { rows: [], total: 0, loading: true };
    const cmds = list.commands || [];
    if (!cmds.length) return { rows: [], total: 0, unlisted: true, notes: list.notes || [] };
    const w = q.word;
    const scored = [];
    for (const c of cmds) {
      const n = nameOf(c);
      let rank = -1, at = -1;
      if (!w) rank = 0;
      else if (n.startsWith(w)) { rank = 0; at = 0; }
      else if ((at = n.indexOf(w)) >= 0) rank = 1;
      else if (w.length >= 3 && (c.description || '').toLowerCase().includes(w)) rank = 2;
      if (rank < 0) continue;
      // Built-ins before files at the same rank, the source's order within.
      scored.push({ c, rank, at, len: at >= 0 ? w.length : 0, file: c.origin === 'builtin' ? 0 : 1, i: scored.length });
    }
    scored.sort((a, b) => a.rank - b.rank || (w ? a.file - b.file : 0) || a.i - b.i);
    return { rows: scored, total: scored.length, empty: !scored.length, word: w };
  }

  /** What choosing a row puts in the composer: the command and a space when it takes arguments. */
  function insertion(c) { return c.text + (c.argument_hint ? ' ' : ''); }

  /** The listed command a draft starts with (`/new`, `/new focus`), if any. */
  function typed(draft, list) {
    const m = /^\s*([/$][^\s]+)/.exec(draft || '');
    if (!m || !list) return null;
    return (list.commands || []).find(c => c.text === m[1]) || null;
  }

  /**
   * The line above the composer for a draft that is a command, before it is
   * sent: what it will do that the chat cannot show. `null` for a plain one.
   */
  function warning(draft, list, agent) {
    const c = typed(draft, list);
    if (!c) return null;
    const a = agent || 'The agent';
    if (c.behavior === 'session_change') {
      return { kind: 'session', text: `${c.text} moves ${a} to another session. This chat stays on the session ${a} started with until ${a} is restarted.` };
    }
    if (c.behavior === 'terminal_answer') {
      // Answered only in the terminal, never in the chat: with or without arguments.
      return { kind: 'terminal_answer', text: `${a} answers ${c.text} in its terminal`, terminal: true };
    }
    if (c.behavior === 'picker') {
      // A command form that does its work without the picker is not a picker (`/model x`).
      const rest = draft.trim().slice(c.text.length).trim();
      if (rest && c.argument_hint) return null;
      return { kind: 'picker', text: `${c.text} opens a picker in ${a}'s terminal`, terminal: true };
    }
    return null;
  }

  /**
   * Whether a sent text runs a listed command the agent answers only in its
   * terminal (`terminal_answer`): once delivered, the chat has nothing to
   * wait for.
   */
  function answeredInTerminal(text, list) {
    const c = typed(text, list);
    return !!(c && c.behavior === 'terminal_answer');
  }

  /** Provenance in a few words (the row's tooltip; kept subtle). */
  function provenance(c) {
    const p = c.provenance || '';
    return c.verified ? p + ' · seen in its menu' : p;
  }

  /**
   * The option a reading names: its value, its label, or the value with or
   * without a provider prefix (`router/codex/x` read as `x`). Null if none.
   */
  function option(choices, value) {
    const opts = (choices && choices.options) || [];
    if (value == null) return null;
    return opts.find(x => x.value === value) || opts.find(x => x.label && x.label === value) ||
      opts.find(x => x.value.endsWith('/' + value) || value.endsWith('/' + x.value)) || null;
  }

  /**
   * The efforts a model takes (its option's `efforts`): a list of effort
   * values, `[]` (its effort cannot be changed), or undefined (not known:
   * every effort choice).
   */
  function efforts(list, model) {
    const choices = list && (list.settings || []).find(x => x.category === 'model');
    const o = option(choices, model);
    return o && Array.isArray(o.efforts) ? o.efforts : undefined;
  }

  /**
   * The effort to ask for after a model change, or null: the current effort
   * stays when the model takes it (or when its efforts are not known or
   * cannot be changed, or the current effort is not known); otherwise the
   * first effort of the model's list that the effort choices offer.
   */
  function effortAfter(list, model, current) {
    const ef = efforts(list, model);
    if (!ef || !ef.length || current == null || ef.includes(current)) return null;
    const choices = list && (list.settings || []).find(x => x.category === 'effort');
    const offered = new Set(((choices && choices.options) || []).map(o => o.value));
    return ef.find(v => offered.has(v)) || null;
  }

  /**
   * One chip: the agent's value now (`live.settings` from its screen, else
   * the record's `info.settings`), a display label where the source has one
   * (the choices of `agent.commands`), else the raw value.
   */
  function chip(category, info, live, list) {
    const pick = arr => (arr || []).find(s => s.category === category);
    const shown = pick(live && live.settings);
    const rec = pick(info && info.settings);
    const s = shown || rec;
    const choices = list && (list.settings || []).find(x => x.category === category);
    // Not shown or recorded yet (a session file written at the first
    // prompt): the chip names the setting and still offers its choices.
    if (!s) return choices && choices.switch === 'command' && (choices.options || []).length
      ? { category, value: null, label: category === 'effort' ? 'Effort' : 'Model', from: 'unknown', choices } : null;
    const o = option(choices, s.value);
    return { category, value: o ? o.value : s.value, label: (o && o.label) || s.label || s.value, from: shown ? 'screen' : 'record', choices: choices || null };
  }

  /**
   * What clicking a chip does: `menu` (choose among the options, sent as
   * `setting.set`; `canSet`: the capabilities list it now), `terminal` (the
   * agent's own picker: its command is typed and the terminal opened;
   * `canType`: a prompt can be typed now), or `none` (nothing to do now;
   * `fixed`: the model's effort cannot be changed). `modelEfforts` (effort
   * chips): the efforts the model takes (`efforts`), which the menu keeps.
   * A menu's `note`: the choice also becomes the agent's default for new
   * sessions (`scope: default`). `filter`: the list is too long to read at a
   * glance (FILTER_FROM options or more): typing narrows it (`filterOptions`).
   */
  function chipAction(ch, canSet, canType, modelEfforts) {
    if (!ch || !ch.choices) return { kind: 'none' };
    const c = ch.choices;
    if (c.switch === 'command' && (c.options || []).length) {
      const options = Array.isArray(modelEfforts) && ch.category === 'effort' ? c.options.filter(o => modelEfforts.includes(o.value)) : c.options;
      if (!options.length) return { kind: 'none', fixed: true };
      if (!canSet) return { kind: 'none' };
      const a = { kind: 'menu', options, current: ch.value };
      if (c.scope === 'default') a.note = 'Also becomes the default for new sessions';
      if (options.length >= FILTER_FROM) a.filter = true;
      return a;
    }
    if (c.terminal_command && canType) return { kind: 'terminal', command: c.terminal_command };
    return { kind: 'none' };
  }

  /** A chip's menu with this many options or more takes a filter. */
  const FILTER_FROM = 10;

  /**
   * The options a chip menu's filter keeps: those whose label or value holds
   * every word typed (any case), in the source's order. No words: all of them.
   */
  function filterOptions(options, query) {
    const words = String(query || '').toLowerCase().split(/\s+/).filter(Boolean);
    const all = options || [];
    if (!words.length) return all;
    return all.filter(o => { const s = `${o.label || ''} ${o.value}`.toLowerCase(); return words.every(w => s.includes(w)); });
  }

  /** The words after a setting change, from its receipt and result. */
  function settingNote(r, agent) {
    const a = agent || 'The agent';
    if (!r) return null;
    if (r.receipt === 'refused') return { bad: true, text: r.reason === 'setting_value_unknown' ? `${a} doesn't offer that value` : null, reason: r.reason };
    const why = r.receipt === 'delivered' && r.result && r.result.confirmed === false && r.result.reason;
    // The agent's picker changed nothing (it was closed again): why, with the terminal as the way out.
    if (why === 'value_not_offered') return { bad: true, text: `${a}'s picker doesn't offer that now · nothing was changed`, terminal: true, failed: true };
    if (why === 'picker_unreadable') return { bad: true, text: `Couldn't read ${a}'s picker · nothing was changed`, terminal: true, failed: true };
    // The agent answered its own command with a refusal: its own line when the source read it.
    if (why === 'agent_refused') return { bad: true, text: r.result.message ? `${a} refused: ${r.result.message}` : `${a} refused the change · nothing was changed`, terminal: true, failed: true };
    if (why) return { bad: true, text: `${a} changed nothing · check the terminal`, terminal: true, failed: true };
    if (r.receipt === 'delivered' && r.result && r.result.confirmed === false) return { bad: true, text: `${a} did not show the change yet · check the terminal`, terminal: true };
    return null;
  }
  /** While a change of a setting (its chip's) holds the terminal: what is happening, as the chip's menu says it. */
  function settingBusyWords(category) {
    return `Changing the ${category === 'effort' ? 'effort' : 'model'}…`;
  }

  const api = { menu, query, insertion, typed, warning, answeredInTerminal, provenance, option, efforts, effortAfter, chip, chipAction, filterOptions, settingNote, settingBusyWords };
  if (typeof module === 'object' && module.exports) module.exports = api;
  root.YahuiChatCommands = api;
})(typeof globalThis !== 'undefined' ? globalThis : this);
