/* The chat pane: one conversation in one web view.
 *
 * Native (ChatWebView.swift) owns the watch and pushes what changed:
 *   yahuiChat.reset({t0})                     a new conversation or generation
 *   yahuiChat.apply({header?, upserts?, removed?})  header fields and items (JSON)
 *   yahuiChat.setLoading(bool) · content(req, result) · setComposer(c) · setOutbox(entries)
 *   yahuiChat.setMeta(m) · setTheme(t) · sendResult(r) · sentAttachments(o) · answerResult(r) · child.* (a subagent panel)
 *   yahuiChat.setComposerHidden(bool)  Show or Hide Composer (per pane); shown again, the composer takes the keyboard
 * and the page asks back through webkit.messageHandlers.yahui: ready, loadEarlier,
 * readContent, openTerminal, openLink, copy, send, stop, answer, check, resolve, dismiss,
 * draft, openChild, closeChild, announce, position, dismissTasks.
 * Host contract additions:
 *   header.window_names {window: name}  the usage limit's window (`live.limit.window`) named as the app's usage meter
 *     names it ("five_hour" → "5-hour"); a window it does not name is drawn as it is
 *   openLink {kind: 'web', url} | {kind: 'local', url: file URL, path, line?}  (local only when meta.machineLocal)
 *   herdrAddress {address}  a Herdr address in a user's or an agent's message clicked, as written (`machine-a:w1:t2:p3`,
 *     `w1:t2:p3`, `t2:p3`): the host finds the one pane it names (what it leaves out is the page's pane's) and asks
 *     before it jumps there; nothing is answered
 *   position {position: {following: true} | {following: false, anchor: {key, off}}}  → reset({position}) for the same conversation;
 *     a bare reset({}) after it (the record's first read) keeps that position until items use it
 *   The sub-agent panel: openChild {conversationId, open}  `open` numbers this opening (Open, Try Again); the host gives
 *     it back with every push for it: child.apply(p, open), child.failed(reason, open), child.reset(open) (the record
 *     read anew; the next apply holds all of it). A push of another opening changes nothing. The panel's reads carry
 *     `child: true` (readContent, loadItems) and are read from the sub-agent's conversation.
 *   dismissTasks {ids}  → meta.dismissedTasks for the conversation (finished tasks' ids; a dismissed goal's `goal:…` key)
 *   yahuiChat.contentSize(req, {width, height})  an image read by `readContent` (an `att:` file) whose first chunk
 *     states its size (`files.read` `width` / `height`) and whose read goes on: before `content(req, …)`, at most once
 *     per request; not for a read whose first chunk is its last. While that read loads, its thumbnails take the
 *     image's shape (a block's own `width` / `height` win); after `content` it changes nothing.
 *   meta: machineLocal, dismissedTasks, showMessageTimes, keepInnerScroll, scrollToBottomOnSend, showCopyFinal,
 *     showHooks (true: hook events drawn where they happened; absent or false: left out, the store keeps them)
 *     dimCompacted (false: what came before a compaction in the same colour as the rest; absent: greyed)
 *     autoDismissTasks (true: a finished task leaves its strip by itself a few seconds after it finished, via dismissTasks)
 *     copyMarkdown (Settings › Chat › Copy selections as Markdown; absent: on): a copy (⌘C, Edit › Copy, the menus'
 *       Copy) of a selection in the conversation or the sub-agent panel writes its Markdown as text/plain and that
 *       Markdown drawn as clean HTML as text/html (copymd.js; "Copying a selection" below); false: the engine's copy
 * Copying a selection: yahuiChat.selectionText(kind)  kind 'markdown' | 'plain': the selection's messages as
 *   Markdown (as a copy writes it; '' when the selection holds no message, and the engine copies) or as their
 *   text as drawn (the selection as the engine reads it when it holds no message; '' with no selection). The
 *   host's Copy as Plain Text writes the 'plain' string itself.
 * Message context menus:
 *   contextMessage {id, role: 'agent'|'user', text, selection, how: 'contextmenu'|'longpress'} | {id: null, how}
 *     posted as a message's context menu is about to open (Mac: before WebKit's own menu; phone: a long
 *     press); the host adds Copy for `text` (at the top when nothing is selected, else after the
 *     system's Copy).
 * The Changes tab, with meta.fileViewer:
 *   linkMenu {token, link, path, line}  posted as a local link's menu opens; the host answers
 *     yahuiChat.linkMenuAdd({token, items: ['changes']}) when the file is in the workspace's changes,
 *     which adds "Show Changes" (→ showChanges {link, path}).
 * Drafts per conversation:
 *   reset({draftKey, draft}) for another conversation: the composer takes that conversation's saved
 *     draft; `draft {text, key}` saves under the key the text was typed for (a save still waiting is
 *     posted under the old key before the switch). reset without draftKey keeps the draft.
 *   reset({draftKey, draft, carry: true}): the pane's terminal is bound to another conversation now (its chat
 *     binding moved: a session resumed or started in the terminal, a session check that followed it). The
 *     composer's text (held messages as text) goes with it, after that conversation's own saved draft; the old
 *     key is saved empty. The host carries the draft's attachments the same way.
 *   The open dock card goes by the same key, in memory: the same conversation again keeps it, another
 *     shows its own last one (none for one never seen).
 * Work loaded on demand (the host watches the surface view, 03.03 §8.1; protocol/agent-timeline-views.md):
 *   loadItems {req, runs, head: true, since?, child?} | {req, ids, child?}  the members of an open fold's runs
 *     or of an open "Edited N files" card's runs with edits as heads (again `since` the newest member revision
 *     held when a run's revision moved), or the whole items of open rows held as heads (a file opened in that
 *     card: its edits), and, once an open fold's members came, the whole items of those still
 *     heads ahead of a click (one such read at a time, only while nothing else is read); `child`: of the
 *     subagent panel's conversation. A fold or card not opened reads nothing. The host reads every
 *     page (agent.items), merges them into the held conversation and pushes what changed as any change
 *     (apply, or child.apply), then answers yahuiChat.itemsResult({req, error?}) (`error`: nothing was read).
 *     What was read counts only while it is held: an item the host removes (a new snapshot left it out) or
 *     pushes again as its head is asked again when what needs it is open.
 * Retry on a gap (the host answers it since agent.reread):
 *   retryGap {id}  posted by Retry on a `gap` item the source marks retryable, offered only while the
 *     capabilities list `agent.reread` (03.03 §8): the source reads the record again. The host answers
 *     yahuiChat.gapRetryResult(id, AgentRereadResult | null (the host could not ask)); recovered,
 *     the conversation resets (the gap is replaced), so the row stays "Retrying…" until then.
 * Starting an agent (03.03 §2.2, protocol/agent-launch.md), while the pane's terminal has a launch:
 *   yahuiChat.setLaunch(launch | null)  `Terminal.launch` as on the wire ({id, agent, state, ask?, reason?,
 *     detail?}), again on each change; null once the terminal has none. Before the first one the page is
 *     reset to the pane as for a pane without a conversation (reset({draftKey: the pane's key, draft})), and
 *     setMeta names the launcher as for a conversation: agentName its `name`; agentKind, provider and markHtml
 *     from its `agent`. Meanwhile the page draws the launch instead of a conversation and decides the
 *     composer itself (setComposer is kept for the conversation after); a message sent waits in the page
 *     ("Sends when ready"), one held-message path with the sign-in's (`heldMsgs`, why 'launch').
 *   launchAnswer {launch_id, request_id, option_id}  an option of the ask card: the host submits `launch.answer`
 *     (adding terminal_id) and answers yahuiChat.answerResult({requestId, optionId, commandId?, receipt, reason?,
 *     message?}) as for `answer` (receipt delivered | refused | unknown; reason: error.details.reason).
 *   launchSend {launch_id, text, id}  the first waiting message while the launch is `ready`: the host submits
 *     `launch.send` (adding terminal_id) and answers yahuiChat.launchSendResult({id, receipt, reason?, message?,
 *     commandId?}); an outcome it follows is `unknown` at once and answered again when it resolves. One at a
 *     time; after `unknown` nothing more goes and that one is never sent again.
 *   launchResolve {commandId}  Unblock on a message whose `launch.send` outcome is unknown: the host lets the
 *     gate go (command.resolve of that command); nothing is resent.
 *   openTerminal  Open terminal on the needs-terminal and sign-in cards, and an option of the ask chosen in the
 *     terminal (`in_terminal`): nothing is answered.
 *   Hand-over: the session bound (the launch removed in the same catalog change), the host shows the
 *     conversation as any other (reset({draftKey: the conversation's, draft}), its pushes), then
 *     setLaunch(null). That reset, to another draftKey while the page shows a launch, takes the composer's text
 *     and the waiting messages to that conversation (the pane's key is saved empty); they are sent there with
 *     `send` (prompt.submit), one at a time, once the composer can send.
 *   Ended without a conversation (the ask's decline option chosen, the agent or the terminal gone, the start
 *     refused): setLaunch(null), also while the pane shows its terminal. The waiting messages go back into the
 *     composer as a draft (the pane's saved draft); one still on its way says what became of it, and refused it
 *     is a draft too. A message is sent only by the launch it was typed for (or the conversation that launch
 *     hands over to), never by a later one, even when no setLaunch(null) came between them.
 * Send anyway (03.03 §9 "Send anyway"): a message held back on Yahui's own reading of the screen or state may be
 *   sent with `force`, after one confirmation in the page (the native box: `nativeState.confirm`, answered with
 *   yahuiChat.composer.act('anyway-go' | 'anyway-cancel')). Offered by the field, never by the reason word: a
 *   refusal's `overridable` (sendResult, an outbox entry, launchSendResult), `capabilities.overridable` listing
 *   `prompt.submit` (the line above the box), a launch's `overridable`; never on a device that may only view.
 *   send {text, attachments?, force: true}   the composer's text (or a held message) sent anyway
 *   sendAnyway {commandId}  a refused message in the transcript: the host sends its text and attachments again as
 *     a new command with `force` and answers sendResult({…, anyway: true})
 *   launchSend {…, force: true}  a launch's message sent anyway (also while it needs the terminal with `overridable`)
 *   sendResult / launchSendResult / outbox entries carry, refused: `overridable` and `diagnosis {screen_shape,
 *     agent_version?}` (drawn in the refusal's Details; with a version the sentence names it).
 * Another device's send holding the terminal (03.03 §7.3): while `prompt.submit` is unavailable for
 *   `outcome_unknown` and `capabilities.gate_command` names no command of this page, the line above the box
 *   offers Unblock (the native box: `hint.acts` `resolve-gate`, → yahuiChat.composer.act('resolve-gate')); it
 *   posts `resolve {commandId: gate_command}` as an entry's Unblock does. Nothing is resent.
 * Check session (03.03 §9, `agent.verify_session`): offered on the session warning by the capability alone (the
 *   native box: `hint.acts` `verify-session` while available, `hint.note` the last check's words); it posts
 *   `verifySession`, and the host answers yahuiChat.verifyResult({commandId, receipt, reason?, message?,
 *   result: VerifySessionResult | null, conversationId: the one it was asked from}); a reset for another
 *   conversation ends the check, and an answer after it changes nothing.
 * Latency traces (protocol/latency-traces.md), while the device's Latency debug is on:
 *   yahuiChat.setLatencyTracing(bool)  off by default. On, the page posts `painted {what, …}` after the frame
 *     that showed what a traced action waits for:
 *       'pane.open'                 the first frame after a reset that shows the conversation (its rows, or
 *                                   that it is empty) or a launch
 *       'message.send' {commandId}  a send's record drawn in the place of its outbox entry
 *       'request.answer' {requestId} a request card gone because the request is no longer pending
 *       'agent.stop'                after this page's `stop`, `agent.interrupt` not available, or that stop's outbox
 *                                   entry gone after it was on its way or delivered (the agent no longer works)
 *       'history.older' {items}     after a `loadEarlier`, the older items drawn (how many; 0: none came)
 *     The host holds the traces and matches these to them; the page sees no trace ids. Off: nothing is posted.
 *
 * The transcript is a virtual list: only rows near the viewport are in the
 * DOM; every row's height is measured once drawn and estimated before. The
 * reading position is kept by an anchor (a row and the offset into it), so
 * pages loaded above, rows growing or shrinking above and new rows below
 * never move what is being read; at the bottom the view follows. The row is
 * the first whose top is on the screen (the part of the top row above the
 * view may grow), or the row whose control was just tapped (an opened fold's
 * header stays where it was tapped); with no row's top on the screen, the
 * row there, by the view's top. One mechanism for every change: after it,
 * the anchor's row is put back where it was on the screen. With no hand on the view that is a scroll write. With a
 * hand on it (a finger, or the momentum and bounce after it) the page writes
 * no scroll position, because on iOS a write stops the finger's scroll and
 * its momentum dead: the top spacer takes the change up instead (the lead),
 * and the first render after the hold folds the lead back into the scroll
 * position, which moves nothing on the screen. A row that grows after it was
 * drawn (an image decoded, a diagram) is put back by the ResizeObserver before
 * that frame is painted. The engine's own scroll anchoring (`overflow-anchor`,
 * Chromium; WebKit only from Safari 27, so not on iOS 26) is off: it does not
 * know the virtual list's spacers and would move the view a second time.
 * Whatever else moves rows on the screen (the bottom followed, a fold opened
 * or closed) slides them there instead of jumping (`motion`); not with Reduce
 * Motion.
 */
(function () {
  'use strict';
  const P = window.YahuiChatProjection, R = window.YahuiChatRender, Q = window.YahuiChatRequests, C = window.YahuiChatCommands;
  const post = m => { try { window.webkit.messageHandlers.yahui.postMessage(m); } catch (e) { (window.__yahuiOutbox = window.__yahuiOutbox || []).push(m); } };
  const reduceMotion = () => window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  // How the page is used, said by the host (`data-input="touch"`: the iPhone's pane, the iPad's chat plate, the
  // sub-agent sheet): 44 pt targets, nothing shown on hover alone, the native message box and image viewer,
  // sub-agents in the host's sheet. The layout for the width is the page's own: up to NARROW (the iPhone, a
  // narrow plate, a sheet) the column and dock span the pane (chat.css); wider keeps a wide pane's.
  const touch = () => document.documentElement.dataset.input === 'touch';
  const NARROW = '(max-width: 600px)';
  const narrowTouch = () => touch() && !!window.matchMedia && window.matchMedia(NARROW).matches;

  // ----------------------------------------------------------------
  // State

  function Store() {
    this.items = []; this.byId = new Map(); this.turns = {}; this.header = {};
  }
  Store.prototype.clear = function () { this.items = []; this.byId.clear(); this.turns = {}; this.header = {}; };
  Store.prototype.upsert = function (it) {
    const old = this.byId.get(it.id);
    if (old) {
      if (old.position === it.position) { this.items[this.indexOf(old)] = it; this.byId.set(it.id, it); return; }
      this.items.splice(this.indexOf(old), 1);
    }
    this.items.splice(P.insertionIndex(this.items, it), 0, it);
    this.byId.set(it.id, it);
  };
  Store.prototype.indexOf = function (it) {
    let i = P.insertionIndex(this.items, it);
    if (this.items[i] && this.items[i].id === it.id) return i;
    return this.items.findIndex(x => x.id === it.id);
  };
  Store.prototype.remove = function (id) {
    const old = this.byId.get(id);
    if (!old) return;
    this.items.splice(this.indexOf(old), 1);
    this.byId.delete(id);
  };
  /** `loads`: the conversation's work loaded on demand (WorkLoads), which forgets what the change takes away. */
  Store.prototype.apply = function (p, loads) {
    if (p.header) {
      const h = p.header;
      for (const k of Object.keys(h)) this.header[k] = h[k];
      if (h.turns) { this.turns = {}; for (const t of h.turns) this.turns[t.id] = t; }
    }
    const removed = p.removed || [];
    const upserts = (p.upserts || []).map(u => typeof u === 'string' ? JSON.parse(u) : u);
    if (loads) P.forgetUnheld(loads.asked, this.byId, removed, upserts, id => loads.busy(id));
    for (const id of removed) this.remove(id);
    for (const u of upserts) this.upsert(u);
  };

  // ----------------------------------------------------------------
  // UI state that survives a row leaving the DOM (open folds, rows, pages).

  // Retry on a gap (agent.reread): id -> {busy: true} while asked, {reason} when it recovered nothing.
  const gapRetries = new Map();
  /** Short words for why a retry recovered nothing (RereadReason; `error`: the host could not ask). */
  const REREAD_WORDS = { still_unreadable: 'Still unreadable', gap_gone: 'Already read again', read_failed: "Couldn't read the transcript" };
  const rereadWords = r => REREAD_WORDS[r] || (r ? 'Not read again' : "Couldn't reach the source");

  // Work loaded on demand (surface view, 03.03 §8.1), per conversation drawn (the list's, the subagent
  // panel's): what was asked (projection.js loadNeeds), what is being read and what could not be.
  // `ahead`: runs whose members came (read by a fold or by a changes card), whose fold's whole items are read ahead
  // of a click once that fold is open (kept while it is closed); `aheadSet`: the items such a read is reading now.
  function WorkLoads(child) {
    this.child = child; this.asked = { runs: new Map(), whole: new Map() }; this.busySet = new Set(); this.failedSet = new Set();
    this.ahead = []; this.aheadSet = new Set();
  }
  /** Being read: asked for (a fold's members, a row's or a file's whole item) or read ahead of a click. */
  WorkLoads.prototype.busy = function (id) { return this.busySet.has(id) || this.aheadSet.has(id); };
  WorkLoads.prototype.failed = function (id) { return this.failedSet.has(id); };
  /** Opening again asks again what could not be read. */
  WorkLoads.prototype.retry = function (ids) {
    for (const id of ids) if (this.failedSet.delete(id)) { this.asked.runs.delete(id); this.asked.whole.delete(id); }
  };
  /** Items (ids) that nothing reads now, failed or a read that ended and left them heads: their whole items asked
   *  again when what needs them is open (a changes card or its Retry, a file in it opened; a fold's row opened or its
   *  Retry). Only heads are asked (projection.js loadNeeds); one being read is left to that read. */
  WorkLoads.prototype.again = function (ids) {
    for (const id of ids) if (!this.busy(id)) { this.failedSet.delete(id); this.asked.whole.delete(id); }
  };
  let workLoads = new WorkLoads(false);
  const loadReqs = new Map(); // req -> {wl, ids}
  let loadSeq = 0;
  /** Asks the host for what the drawn rows need (`rows`: the projection's); returns the ids now being read. */
  function askWork(wl, rows) {
    const n = P.loadNeeds(rows, k => ui.isOpen(k), wl.asked);
    const asking = [];
    const send = (m, ids) => {
      const req = 'w' + (++loadSeq);
      loadReqs.set(req, { wl, ids, runs: !!m.runs, since: !!m.since });
      for (const id of ids) { wl.busySet.add(id); asking.push(id); }
      post(Object.assign({ type: 'loadItems', req }, m, wl.child ? { child: true } : {}));
    };
    if (n.runs.length) send({ runs: n.runs, head: true }, n.runs);
    for (const x of n.since) send({ runs: [x.run], head: true, since: x.since }, [x.run]);
    if (n.ids.length) send({ ids: n.ids }, n.ids);
    return asking;
  }
  /**
   * Whole items ahead of a click (03.03 §8.1): once a fold's members came as heads and the fold is open, one `ids`
   * read of those still heads. Members read while the fold is closed (by the "Edited N files" card) wait for the
   * fold to open: the fold does not read its runs again then. Low priority: one at a time, only while nothing
   * else of this conversation is being read (members, whole items asked by a click, an earlier page), so it never
   * holds up what the user waits for. A prefetch that fails is dropped quietly (a click asks again).
   */
  function readAhead(wl, rows) {
    if (!wl.ahead.length || (!wl.child && loadingEarlier)) return;
    for (const q of loadReqs.values()) if (q.wl === wl) return;
    const foldOf = new Map();
    for (const r of rows) if (r.type === 'fold') for (const id of r.runs || []) foldOf.set(id, r);
    for (let i = 0; i < wl.ahead.length; i++) {
      const row = wl.ahead[i].map(id => foldOf.get(id)).find(Boolean);
      // Its fold closed: kept until it opens. No fold holds those runs any more: dropped.
      if (row && !ui.isOpen(row.key)) continue;
      wl.ahead.splice(i--, 1);
      const ids = P.wholeAhead(row, k => ui.isOpen(k), wl.asked);
      if (!ids.length) continue;
      const req = 'w' + (++loadSeq);
      loadReqs.set(req, { wl, ids, ahead: true });
      for (const id of ids) wl.aheadSet.add(id);
      post(Object.assign({ type: 'loadItems', req, ids }, wl.child ? { child: true } : {}));
      return;
    }
  }

  /** The list's rows that hold any of these items (folds by their members and runs) are drawn again. */
  function invalidateHolding(ids) {
    if (!ids.length) return;
    const s = new Set(ids);
    for (const r of list.rows) if (r.items && r.items.some(x => s.has(x.id))) list.invalidate(r.key);
  }

  const ui = {
    open: new Set(), moreBy: new Map(),
    isOpen(k) { return this.open.has(k); },
    toggle(k) { this.open.has(k) ? this.open.delete(k) : this.open.add(k); },
    more(k) { return this.moreBy.get(k) || 0; },
  };

  // Bodies by reference (P0-14).
  const contents = new Map();  // id@version -> state
  const contentRows = new Map(); // id@version -> Set(row key)
  const pending = new Map();   // req -> {key, part}
  let reqSeq = 0, renderingKey = null;
  const ckey = ref => ref.id + '@' + ref.version;
  function contentOf(ref) { const k = ckey(ref); return contents.get(k) || seeded(k); }
  // What this device just sent (host `sentAttachments`, 01.07 "Shown at once"): each send's attachments by its
  // command (`sentAtts`: its row draws them before the record shows it), and their images by content key
  // (`seeds`: `att:<path>@a`, the key a record's image block reads by), so neither the row nor the record reads
  // them back from the machine. `preview`: a smaller copy of a large image (the viewer reads the file whole).
  const sentAtts = new Map(), seeds = new Map();
  function seeded(k) {
    const x = seeds.get(k);
    if (!x) return null;
    const st = { loading: false, size: 0, mime: null, dataUrl: x.dataUrl, preview: !x.full };
    contents.set(k, st);
    return st;
  }
  /** `cap`: an image of unknown size (a Markdown image's file) is not kept above it (the host
   *  stops reading there and answers `tooLarge`); the viewer asks again without it. `fromChild`: a row of the
   *  sub-agent panel, read from the sub-agent's conversation (`child: true`). */
  function requestContent(ref, key, tier, cap, fromChild) {
    const k = ckey(ref);
    if (renderingKey) { if (!contentRows.has(k)) contentRows.set(k, new Set()); contentRows.get(k).add(renderingKey); }
    if (contents.has(k) || seeded(k)) return;
    const st = { loading: true, size: ref.size, mime: ref.mime || null, cap: cap || null, child: !!fromChild };
    contents.set(k, st);
    const ask = (part, offset, max) => {
      const req = 'c' + (++reqSeq);
      pending.set(req, { k, part });
      // An image's type as its block says (the host labels the data URL by it, else by the bytes).
      post(Object.assign({ type: 'readContent', req, id: ref.id, version: ref.version, size: ref.size, offset, max, as: tier === 'image' ? 'dataurl' : 'text' }, cap ? { cap } : {}, tier === 'image' && ref.mime ? { mime: ref.mime } : {}, fromChild ? { child: true } : {}));
    };
    if (tier === 'viewer') { st.parts = 2; ask('head', 0, 32768); ask('tail', Math.max(0, ref.size - 32768), 32768); }
    else { st.parts = 1; ask('whole', 0, ref.size); }
  }
  function onContent(req, r) {
    if (bdReads.has(req)) { onBreakdownChunk(req, r); return; }
    const p = pending.get(req);
    if (!p) { if (viewer && viewer.req === req) viewerChunk(r); return; }
    pending.delete(req);
    const st = contents.get(p.k);
    if (!st) return;
    // Over the cap (said by the host, or a host that read it whole anyway): no thumbnail.
    if (st.cap && (r.tooLarge || (r.dataUrl && (r.dataUrl.length - r.dataUrl.indexOf(',') - 1) * 3 / 4 > st.cap))) { st.loading = false; st.tooLarge = true; }
    else if (r.error) { st.loading = false; st.error = r.error; st.gone = !!r.gone; }
    else if (p.part === 'whole') {
      if (r.dataUrl) { st.dataUrl = r.dataUrl; st.preview = false; }
      else { st.text = r.text; st.whole = true; st.lines = R.lineCount(r.text); }
      if (--st.parts <= 0) st.loading = false;
    } else {
      st[p.part] = r.text;
      if (--st.parts <= 0) { st.loading = false; st.text = st.head; }
    }
    for (const key of contentRows.get(p.k) || []) list.invalidate(key);
    if (iv.open && iv.key === p.k) showImage();
    schedule();
  }
  /** The host's `contentSize`: the size an image's read states with its first chunk, while the rest is read. Kept on
   *  the content state; the rows that read it draw their thumbnails in that shape from then on (render.js
   *  `thumbShape`). A request already answered, or one the page no longer waits for, changes nothing. */
  function onContentSize(req, r) {
    const p = pending.get(req), st = p && contents.get(p.k);
    if (!st || !st.loading || !(r && r.width > 0 && r.height > 0)) return;
    st.width = r.width; st.height = r.height;
    for (const key of contentRows.get(p.k) || []) list.invalidate(key);
    schedule();
  }
  /** A content state's image read whole again (its smaller copy kept until the answer). */
  function readWhole(ref, st) {
    const req = 'c' + (++reqSeq);
    st.loading = true; st.parts = 1;
    pending.set(req, { k: ckey(ref), part: 'whole' });
    post({ type: 'readContent', req, id: ref.id, version: ref.version, size: ref.size, offset: 0, max: ref.size, as: 'dataurl', ...(ref.mime ? { mime: ref.mime } : {}), ...(st.child ? { child: true } : {}) });
  }
  function retryContent(target) {
    for (const [k, st] of contents) if (st.error) { contents.delete(k); }
    list.invalidateAll(); schedule();
  }

  const store = new Store();
  // The composer's attachment chips (below, "Attachments").
  const atts = { chips: [], policy: null, queued: false, capsKey: null };
  // showUnrenderable: Settings › Appearance › Chat › "Show items Yahui can't display" (off by default);
  // showHooks: Settings › Appearance › Chat › "Show hook events" (off by default).
  let loadingEarlier = false, meta = { agentName: 'Agent', agentKind: '', machine: '', readOnly: false, canOpenTerminal: true, markHtml: '', showUnrenderable: false, showHooks: false };
  let quietRows = false, hiddenItems = 0;
  const mdCache = new Map();

  function ctxFor(s, extra) {
    const h = s.header;
    return Object.assign({
      ui, md: mdCache,
      content: contentOf, request: requestContent,
      cwd: h.info && h.info.cwd, info: h.info || {}, live: h.live || null,
      agentName: meta.agentName, agentKind: meta.agentKind, machine: meta.machine, markHtml: meta.markHtml,
      canOpenTerminal: meta.canOpenTerminal,
      // Retry on a gap: offered only with the capability; its state while asked or after a failure.
      canReread: ((h.capabilities || {}).available || []).includes('agent.reread'),
      gapRetry(id) { return gapRetries.get(id) || null; },
      // Work loaded on demand: whether a run or a head is being read, or could not be.
      loads: workLoads,
      // The Changes tab: a turn's changed file opens there (showChanges).
      fileViewer: !!meta.fileViewer,
      showTimes: !!meta.showMessageTimes, showCopyFinal: !!meta.showCopyFinal,
      // The iPhone's sub-agent sheet: its state for the empty view.
      subagent: meta.subagentSheet ? { state: meta.subagentState || null } : null,
      setting(cat) { const x = ((h.info && h.info.settings) || []).find(z => z.category === cat); return x ? (x.label || x.value) : null; },
      item(id) { return s.byId.get(id); },
      /** Whether a path is a file attached to a message of this conversation, or an image a tool result named by its file. */
      attached(path) { return s.items.some(it => (it.blocks || []).some(b => (b.type === 'image' || b.type === 'file') && b.path === path) || (it.images || []).some(b => b.path === path)); },
      task(itemId) { return ((h.live && h.live.tasks) || []).find(t => t.launched_by === itemId) || null; },
      displayPath(p) { return meta.home && p.startsWith(meta.home) ? '~' + p.slice(meta.home.length) : p; },
    }, extra || {});
  }

  // ----------------------------------------------------------------
  // The virtual list.

  // The page's CSS zoom (the iPhone's text size, ChatPhoneHost PageZoom): engines that scale
  // getBoundingClientRect by it (WebKit and Chrome with standardised zoom) give boxes in screen px,
  // while heights, scroll offsets and the custom properties set back are CSS px of the zoomed root.
  // Box sizes measured with getBoundingClientRect go through `css()` (without it, on the iPhone at
  // a smaller text size: rows measured short, the list's layout off its content, no messages seen).
  // The iPhone's WebKit gives boxes without the zoom (`boxScale` about 1 at any text size), so this
  // scale is for measured boxes only. What a CSS px of the page draws as on screen is the zoom
  // itself: `--view-scale`, for sizes that must hold in screen points (a 44 pt touch target).
  let zKey = null, zScale = 1;
  function boxScale() {
    const z = document.documentElement.style.zoom || '';
    if (z === zKey) return zScale;
    const p = document.createElement('div');
    p.style.cssText = 'position:absolute;visibility:hidden;left:0;top:0;width:100px;height:100px;';
    document.body.appendChild(p);
    const h = p.getBoundingClientRect().height;
    p.remove();
    zKey = z; zScale = h > 0 ? h / 100 : 1;
    const v = parseFloat(z) / (z.trim().endsWith('%') ? 100 : 1);
    document.documentElement.style.setProperty('--view-scale', String(v > 0 ? v : 1));
    return zScale;
  }
  const css = v => v / boxScale();

  const EST = { top: 34, empty: 160, user: 56, answer: 90, thinking: 30, fold: 34, outcome: 30, working: 30 };
  function VList(scroller, host, topSpacer, bottomSpacer) {
    this.sc = scroller; this.host = host; this.top = topSpacer; this.bottom = bottomSpacer;
    this.rows = []; this.index = new Map(); this.h = new Map(); this.dom = new Map();
    // Offsets are laid out again only from the first row that changed (`dirtyFrom`): its key, its
    // type or its measured height; the rows above keep theirs.
    this.offsets = new Float64Array(1); this.dirtyFrom = 0; this.total = 0;
    this.following = true; this.newCount = 0; this.setTop = null;
    this.stale = new Set();
    // `lead`: how far row 0 sits below the top spacer's top (negative: above it). Zero at rest; while the
    // hand holds the view it takes up what changed above the row being read (see `place`).
    this.lead = 0;
    // The motion (see `motion`): each drawn row's top and bottom in the content as last drawn, the
    // rows sliding now, and whether the next drawing jumps instead (a new conversation, a setting).
    this.shown = new Map(); this.moving = new Map(); this.snap = true;
    this.first = 0; this.last = -1;
    // The row the user just acted on (a fold's header tapped): the next render's anchor (see `anchor`).
    this.acted = null;
    // A drawn row changed its height (an image or a diagram drawn, a code block laid out): kept in place
    // before the frame is painted (`settle`), not one frame later.
    this.ro = new ResizeObserver(() => { this.settle(); schedule(); });
  }
  VList.prototype.height = function (r) {
    const h = this.h.get(r.key);
    return h != null ? h : (EST[r.type] || 36);
  };
  VList.prototype.markDirty = function (i) { if (i < this.dirtyFrom) this.dirtyFrom = i; };
  VList.prototype.layout = function () {
    const n = this.rows.length;
    if (this.dirtyFrom >= n + 1) return;
    if (this.offsets.length < n + 1) { const o = new Float64Array(Math.max(n + 1, this.offsets.length * 2)); o.set(this.offsets); this.offsets = o; }
    const from = Math.min(this.dirtyFrom, n);
    let y = from ? this.offsets[from] : 0;
    for (let i = from; i < n; i++) { this.offsets[i] = y; y += this.height(this.rows[i]); }
    stats.work.laid += n - from;
    this.offsets[n] = y;
    this.total = y;
    this.dirtyFrom = Infinity;
  };
  VList.prototype.rowAt = function (y) {
    let lo = 0, hi = this.rows.length - 1;
    while (lo < hi) { const m = (lo + hi + 1) >> 1; if (this.offsets[m] <= y) lo = m; else hi = m - 1; }
    return Math.max(0, lo);
  };
  /** The reading position: a row and the offset of the view's top into it (negative: the row starts below
   *  the view's top). The row is the one the user just acted on with a control seen on the screen (`acted`:
   *  a fold opened or closed keeps the header tapped where it is), else the first row whose top is on the
   *  screen, so whatever changes above that row (an earlier page, a row above or the part of the top row
   *  above the view growing) moves nothing seen. A row taller than the view with no row's top on the
   *  screen: that row, at the view's top. The top row (loading earlier · start) is no reading position:
   *  pages arrive below it. */
  VList.prototype.anchor = function () {
    const n = this.rows.length;
    if (!n) return null;
    this.layout();
    const y = this.viewY() - this.headerOffset();
    const at = this.acted != null ? this.index.get(this.acted) : undefined;
    if (at != null) return { key: this.acted, off: y - this.offsets[at] };
    const skipTop = i => (this.rows[i].type === 'top' && i + 1 < n ? i + 1 : i);
    let i = this.rowAt(Math.max(0, y));
    if (this.offsets[i] < y - 0.5) i++;
    if (i < n) i = skipTop(i);
    if (i >= n || this.offsets[i] >= y + Math.max(1, this.sc.clientHeight - this.tail())) i = skipTop(this.rowAt(Math.max(0, y)));
    return { key: this.rows[i].key, off: y - this.offsets[i] };
  };
  /** Where row 0 is in the content: the top spacer's top, and the lead. */
  VList.prototype.headerOffset = function () { return this.top.offsetTop + this.lead; };
  /** The view's offset, read inside its ends (a bounce or a kept offset reads past them). */
  VList.prototype.viewY = function () { const sc = this.sc; return Math.max(0, Math.min(sc.scrollTop, sc.scrollHeight - sc.clientHeight)); };
  /** New rows; `quiet`: the same conversation drawn differently (a setting), so nothing counts as new. */
  VList.prototype.setRows = function (rows, quiet) {
    let before = this.following ? null : (this.pendingAnchor || this.anchor());
    const oldLast = this.rows.length ? this.rows[this.rows.length - 1].key : null;
    const oldRows = this.rows;
    let index = this.index;
    // What the row being read was, before the index changes.
    const beforeAt = before ? index.get(before.key) : undefined;
    // The rows up to the first that differs (key or type) are the same: the index and the offsets
    // change from there on only (a streaming answer at the end changes one row, not all of them).
    const m = Math.min(oldRows.length, rows.length);
    let from = 0;
    // (Mostly the same row objects: the projection keeps the rows of turns that did not change.)
    while (from < m && (oldRows[from] === rows[from] || (oldRows[from].key === rows[from].key && oldRows[from].type === rows[from].type))) from++;
    let gone = from < oldRows.length ? new Set() : null, wasRow = k => (gone && gone.has(k)) || (index.has(k) && index.get(k) < from);
    for (let j = from; j < oldRows.length; j++) {
      const k = oldRows[j].key;
      // A key twice (the index holds its last row): built again whole, as it always was.
      if (index.get(k) !== j) { const all = new Set(oldRows.map(r => r.key)); wasRow = k => all.has(k); index = this.index = new Map(); from = 0; break; }
      index.delete(k); gone.add(k);
    }
    for (let j = from; j < rows.length; j++) index.set(rows[j].key, j);
    this.rows = rows;
    this.markDirty(from);
    // The row being read is gone (hidden): the next row that stays takes its place, else the one before ends there.
    if (before && !index.has(before.key) && beforeAt != null) {
      const i = beforeAt, off = Math.min(before.off, 0);
      let a = null;
      for (let j = i + 1; j < oldRows.length && !a; j++) if (index.has(oldRows[j].key)) a = { key: oldRows[j].key, off };
      for (let j = i - 1; j >= 0 && !a; j--) if (index.has(oldRows[j].key)) a = { key: oldRows[j].key, off: off + this.height(oldRows[j]) };
      before = a;
    }
    if (!this.following && oldLast != null && !quiet) {
      const i = this.index.get(oldLast);
      if (i != null && i < rows.length - 1) this.newCount += rows.length - 1 - i;
      else if (i == null) {
        let added = 0; for (const r of rows) if (!wasRow(r.key)) added++;
        this.newCount += added;
      }
    }
    this.pendingAnchor = before;
    if (quiet) this.snap = true;
  };
  VList.prototype.invalidate = function (key) { this.stale.add(key); };
  VList.prototype.invalidateAll = function () { for (const k of this.dom.keys()) this.stale.add(k); };
  /** `hands`: the user's hand holds the view (see `holding`): the page writes no scroll position (on iOS a
   * write stops the finger's scroll and its momentum dead). The row being read stays where it is on the
   * screen all the same: what changed above it (an earlier page, a row measured, an image, a fold) is taken
   * up by the lead (`place`), and the lead goes back into the scroll position on the first render after the
   * hold, a write that moves nothing on the screen. Without a hand the write is made at once. */
  VList.prototype.render = function (hands) {
    const t0 = performance.now();
    this.layout();
    // Where the view should be: the bottom when following, else the anchor
    // (the row being read and the offset into it).
    const a = this.following ? null : (this.pendingAnchor || this.anchor());
    this.pendingAnchor = null;
    const was = this.motionStart();
    const view = this.sc.clientHeight;
    let pass = 0, changed;
    do {
      this.layout();
      const y = this.place(a, hands);
      changed = this.paint(this.headerOffset(), view, y);
      if (!hands) this.scrollTo(y);
    } while (changed && ++pass < 4);
    this.lastAnchor = this.following ? null : this.anchor();
    this.acted = null;
    this.motion(was);
    stats.renders++; stats.lastRenderMs = performance.now() - t0;
  };
  /** The view's offset for anchor `a` (null: following the bottom), with the lead for it. Held: the view
   *  stays where the hand has it and the lead moves the rows so `a` is where it was; free: the lead is
   *  folded back (zero) and the offset is where `a` is now. */
  VList.prototype.place = function (a, hands) {
    if (hands) {
      const y = this.viewY(), i = a ? this.index.get(a.key) : null;
      if (i != null) this.lead = y - (this.top.offsetTop + this.offsets[i] + a.off);
      return y;
    }
    const fallback = this.viewY() - this.lead;
    this.lead = 0;
    return this.following ? Math.max(0, this.total + this.headerOffset() + this.tail() - this.sc.clientHeight) : this.target(a, fallback);
  };
  /** The spacers around the drawn rows `first`..`last`. */
  VList.prototype.spacers = function () {
    const n = this.rows.length;
    this.top.style.height = (n ? Math.max(0, this.lead + this.offsets[this.first]) : 0) + 'px';
    this.bottom.style.height = (n ? this.total - this.offsets[this.last + 1] : 0) + 'px';
  };
  /** A drawn row's height changed between frames (the ResizeObserver, before the frame is painted): the
   *  heights measured again and the view kept as `render` keeps it, with the rows drawn as they are (new
   *  rows wait for the frame, so nothing observed changes size here). Returns whether anything moved. */
  VList.prototype.settle = function () {
    const sc = this.sc;
    if (!sc.clientHeight || !sc.clientWidth || hiddenPos || this.pendingAnchor || this.last < this.first || this.last >= this.rows.length) return false;
    for (let i = this.first; i <= this.last; i++) if (!this.dom.has(this.rows[i].key)) return false;
    this.layout();
    const a = this.following ? null : this.anchor();
    const was = this.motionStart();
    let changed = false;
    for (let i = this.first; i <= this.last; i++) {
      const r = this.rows[i], h = css(this.dom.get(r.key).el.getBoundingClientRect().height);
      if (Math.abs((this.h.get(r.key) || -1) - h) > 0.5) { this.h.set(r.key, h); this.markDirty(i); changed = true; }
    }
    if (!changed) return false;
    this.layout();
    const hands = holding(), y = this.place(a, hands);
    this.spacers();
    if (!hands) this.scrollTo(y);
    this.lastAnchor = this.following ? null : this.anchor();
    this.motion(was);
    return true;
  };

  // Motion. Whatever moves a drawn row on the screen other than the user's own scrolling (the bottom
  // followed as a message arrives, a fold opened or closed, Working becoming Worked, a row growing) moves
  // it there over MOTION_MS instead of in one frame: the row is drawn from where it was (a transform),
  // and a row that grew is revealed downwards with the rows below it (a clip), so a height changes with
  // its neighbours. The layout and the scroll position are final at once; only the drawing catches up.
  // Not for a move of a screen or more, a new conversation, a change of the view's size or of the dock,
  // and none with Reduce Motion (the rows are where they belong at once; the reading position is kept
  // either way). The column clips the slide vertically (chat.css), so it never lengthens the scroll.
  const MOTION_MS = 220, MOTION_EASE = 'cubic-bezier(0.25, 0.1, 0.25, 1)';
  /** The drawn rows' tops and bottoms on the screen as last shown (the user's scrolling since included). */
  VList.prototype.motionStart = function () {
    const st = this.sc.scrollTop, at = new Map();
    for (const [k, g] of this.shown) at.set(k, [g[0] - st, g[1] - st]);
    return at;
  };
  /** The row's slide still under way (its translation now), 0 when none. */
  VList.prototype.slideNow = function (k, el) {
    const m = this.moving.get(k);
    if (!m || m.anim.playState === 'finished' || m.anim.playState === 'idle') return 0;
    const t = getComputedStyle(el).transform;
    if (!t || t === 'none') return 0;
    try { return new DOMMatrixReadOnly(t).m42; } catch (e) { return 0; }
  };
  VList.prototype.stopMotion = function () {
    for (const m of this.moving.values()) m.anim.cancel();
    this.moving.clear();
  };
  VList.prototype.motion = function (was) {
    const st = this.sc.scrollTop, base = this.headerOffset(), shown = new Map();
    for (let i = this.first; i <= this.last && i < this.rows.length; i++) shown.set(this.rows[i].key, [base + this.offsets[i], base + this.offsets[i + 1]]);
    this.shown = shown;
    for (const k of [...this.moving.keys()]) if (!this.dom.has(k)) this.moving.delete(k);
    const view = this.sc.clientHeight, frame = [view, this.sc.clientWidth, this.tail()], last = this.frameWas;
    this.frameWas = frame;
    if (this.snap || reduceMotion() || !last || last.some((v, i) => Math.abs(v - frame[i]) > 0.5)) {
      this.snap = false; this.stopMotion(); return;
    }
    // Each row's move since it was last drawn (`d`; the user's own scrolling is no move). Not moved, a row
    // goes on with the slide it has. Moved, it slides from where it is seen now (its slide under way
    // included) to where it belongs; grown, the clip reveals the new part downwards as the rows below make
    // room. Off the screen above the row being read nothing is seen to move, and the list's top row is
    // no message (it is pushed away by a page arriving above). A row not drawn before moves with the
    // nearest drawn row above it (the room it gets opens with it), else with the one below it.
    // The row being read not drawn before: the view jumped there (the user's own jump, a scroll bar dragged
    // far), onto rows drawn and measured for the first time. Nothing seen moved, so nothing slides, as after
    // a reveal; the rows drawn before, below, would lend them the heights measured above them as a slide.
    if (this.lastAnchor && !was.has(this.lastAnchor.key)) { this.stopMotion(); return; }
    const from = this.following || !this.lastAnchor ? 0 : (this.index.get(this.lastAnchor.key) || 0);
    const keys = [...shown.keys()].filter(k => { const i = this.index.get(k); return i >= from && this.rows[i].type !== 'top'; });
    const moves = keys.map(k => {
      const b = was.get(k), g = shown.get(k);
      if (!b) return null;
      const d = b[0] - (g[0] - st), grew = (g[1] - g[0]) - (b[1] - b[0]);
      return { d, clip: Math.max(0, grew), old: true };
    });
    if (!moves.some(m => m && (Math.abs(m.d) > 0.5 || m.clip > 0.5))) return;
    if (moves.some(m => m && Math.abs(m.d) >= view)) { this.stopMotion(); return; }
    for (let j = 0; j < keys.length; j++) {
      if (moves[j]) continue;
      let up = null, down = null;
      for (let u = j - 1; u >= 0 && !up; u--) if (moves[u] && moves[u].old) up = moves[u];
      for (let w = j + 1; w < keys.length && !down; w++) if (moves[w] && moves[w].old) down = moves[w];
      const lastNew = j + 1 >= keys.length || (moves[j + 1] && moves[j + 1].old);
      moves[j] = up ? { d: up.d, clip: lastNew && down ? Math.max(0, up.d - down.d) : 0 } : { d: down ? down.d : 0, clip: 0 };
    }
    keys.forEach((k, j) => {
      const m = moves[j];
      if (Math.abs(m.d) <= 0.5 && m.clip <= 0.5) return;
      const el = this.dom.get(k).el, old = this.moving.get(k), dt = m.d + this.slideNow(k, el);
      if (old) old.anim.cancel();
      const a = { transform: `translateY(${dt}px)` }, b = { transform: 'translateY(0px)' };
      if (m.clip > 0.5) { a.clipPath = `inset(0px 0px ${m.clip}px 0px)`; b.clipPath = 'inset(0px 0px 0px 0px)'; }
      const anim = el.animate([a, b], { duration: MOTION_MS, easing: MOTION_EASE });
      const rec = { anim };
      this.moving.set(k, rec);
      anim.onfinish = () => { if (this.moving.get(k) === rec) this.moving.delete(k); };
    });
  };
  /** A row's drawn images (data URLs) by their source, for `reuseImages`. */
  function spareImages(el, spare) {
    for (const img of el.querySelectorAll('.yx-thumb img')) {
      const src = img.getAttribute('src');
      if (src && src.startsWith('data:') && !spare.has(src)) spare.set(src, img);
    }
  }
  /** A thumbnail's image, once loaded, says how its box fits it (chat.css): `hug` when it reaches the
   * stand-in square (72 px) in either direction, `square` when it is smaller in both and stays
   * centred in that square. Load does not bubble, so this listens in the capture phase; a reused
   * image (`reuseImages`) keeps its mark. */
  document.addEventListener('load', ev => {
    const img = ev.target;
    if (!(img instanceof HTMLImageElement) || !img.parentElement || !img.parentElement.classList.contains('yx-thumb')) return;
    const side = parseFloat(getComputedStyle(img.parentElement).minWidth) || 72;
    img.dataset.fit = img.naturalWidth < side && img.naturalHeight < side ? 'square' : 'hug';
  }, true);
  /** Each image just drawn whose source a spare image has: that element in its place (taken once). One the redraw
   *  kept where it was (`morph`) is no spare. */
  function reuseImages(el, spare) {
    for (const img of el.querySelectorAll('.yx-thumb img')) {
      const old = spare.get(img.getAttribute('src'));
      if (!old || old.isConnected) continue;
      spare.delete(img.getAttribute('src'));
      old.alt = img.alt;
      img.replaceWith(old);
    }
  }
  /** Space below the rows (the column's bottom padding: the dock's height). */
  VList.prototype.tail = function () {
    const col = this.host.parentElement;
    return parseFloat(getComputedStyle(col).paddingBottom) || 0;
  };
  VList.prototype.target = function (a, fallback) {
    if (!a) return fallback;
    const i = this.index.get(a.key);
    if (i == null) return fallback;
    return this.offsets[i] + a.off + this.headerOffset();
  };
  VList.prototype.restore = function (a) {
    this.layout();
    this.scrollTo(this.target(a, this.viewY()));
  };
  /** The page moves the view (following the bottom, keeping the anchor): the
   * position it set is remembered, so its scroll event is told from the user's. */
  VList.prototype.scrollTo = function (y) {
    const max = Math.max(0, this.sc.scrollHeight - this.sc.clientHeight);
    const v = Math.max(0, Math.min(y, max));
    if (Math.abs(this.sc.scrollTop - v) > 0.5) { this.sc.scrollTop = v; this.setTop = this.sc.scrollTop; }
  };
  /** The most rows a selection keeps drawn (VList.paint); past it the rows it leaves are copied from the store. */
  const SELECTION_KEEP = 300;
  /** Draws the rows around the viewport; returns whether a measured height changed. */
  VList.prototype.paint = function (base, view, y) {
    const n = this.rows.length;
    const top = Math.max(0, y - base - view), bottom = y - base + view * 2;
    let first = n ? this.rowAt(top) : 0, last = n ? this.rowAt(bottom) : -1;
    // A lead below zero puts the rows above -lead before the content's start, where no scroll reaches
    // until the hold ends: not drawn (the top spacer cannot be shorter than nothing).
    if (n && this.lead < 0) { while (first < n && this.offsets[first] < -this.lead - 0.5) first++; if (last < first - 1) last = first - 1; }
    // A selection keeps the rows from its start to its end drawn (up to SELECTION_KEEP rows in all): a row
    // taken out of the DOM would move the selection's end and drop its text from a copy.
    const keep = n && this.lead >= 0 && this.keepRows ? this.keepRows() : null;
    if (keep && Math.max(last, keep[1]) - Math.min(first, keep[0]) < SELECTION_KEEP) { first = Math.min(first, keep[0]); last = Math.max(last, keep[1]); }
    const want = new Set();
    for (let i = first; i <= last; i++) want.add(this.rows[i].key);
    // A user message's images leaving with its row (a send's row giving way to its record) are kept for this
    // paint: a row drawing the same image takes the element, already decoded, so it never blinks.
    const spare = new Map();
    for (const [k, d] of this.dom) if (!want.has(k)) { if (d.type === 'user') spareImages(d.el, spare); this.ro.unobserve(d.el); d.el.remove(); this.dom.delete(k); }
    let prev = null;
    const s = this.store, ctx = this.ctx();
    for (let i = first; i <= last; i++) {
      const r = this.rows[i];
      let d = this.dom.get(r.key);
      if (!d) {
        const el = document.createElement('div');
        el.className = 'row';
        el.dataset.key = r.key;
        el.setAttribute('role', 'listitem');
        d = { el, ver: null, type: r.type };
        this.dom.set(r.key, d);
        this.ro.observe(el);
      }
      if (d.ver !== r.ver || this.stale.has(r.key)) {
        renderingKey = r.key;
        this.update(d, r, ctx, spare);
        renderingKey = null;
        d.ver = r.ver; this.stale.delete(r.key);
      }
      d.el.classList.toggle('dimc', !!r.dim);
      const next = prev ? prev.nextSibling : this.host.firstChild;
      if (next !== d.el) this.host.insertBefore(d.el, next);
      prev = d.el;
    }
    this.first = first; this.last = last;
    this.spacers();
    let changed = false;
    for (let i = first; i <= last; i++) {
      const r = this.rows[i], d = this.dom.get(r.key);
      // A recap's Show more: only when its three lines leave text out at this width.
      if (r.type === 'recap') R.fitRecap(d.el);
      const h = css(d.el.getBoundingClientRect().height);
      if (Math.abs((this.h.get(r.key) || -1) - h) > 0.5) { this.h.set(r.key, h); if (!changed) this.markDirty(i); changed = true; }
    }
    return changed;
  };
  /** `a` and `b` are the same element but for their children: the same tag and the same attributes. */
  function sameShell(a, b) {
    if (a.nodeType !== 1 || b.nodeType !== 1 || a.nodeName !== b.nodeName || a.namespaceURI !== b.namespaceURI) return false;
    const n = a.attributes.length;
    if (n !== b.attributes.length) return false;
    for (let i = 0; i < n; i++) { const x = a.attributes[i]; if (b.getAttributeNS(x.namespaceURI, x.localName) !== x.value) return false; }
    return true;
  }
  /** `a` takes `b`'s attributes (its children aside). */
  function takeAttributes(a, b) {
    for (const x of [...a.attributes]) if (!b.hasAttributeNS(x.namespaceURI, x.localName)) a.removeAttributeNS(x.namespaceURI, x.localName);
    for (const x of b.attributes) if (a.getAttributeNS(x.namespaceURI, x.localName) !== x.value) a.setAttributeNS(x.namespaceURI, x.name, x.value);
  }
  /** `old`'s children made those of `next` (taken from it): the nodes at the start and at the end that equal the new
   *  ones stay; between them each keeps itself where the new one is the same element (its children matched the same
   *  way), else the new one takes its place. So a list that grew at either end keeps every entry it had. An element
   *  that holds one of `held` (the keyboard's focus, the selection's ends) stays also where only its attributes
   *  differ (a disclosure's count or its open state): it takes the new ones. */
  function morphChildren(old, next, held) {
    const a = [...old.childNodes], b = [...next.childNodes];
    let s = 0, ea = a.length, eb = b.length;
    while (s < ea && s < eb && a[s].isEqualNode(b[s])) s++;
    while (ea > s && eb > s && a[ea - 1].isEqualNode(b[eb - 1])) { ea--; eb--; }
    const after = ea < a.length ? a[ea] : null;
    let i = s, j = s;
    for (; i < ea && j < eb; i++, j++) {
      if (sameShell(a[i], b[j])) morphChildren(a[i], b[j], held);
      else if (held.length && a[i].nodeType === 1 && b[j].nodeType === 1 && a[i].nodeName === b[j].nodeName && a[i].namespaceURI === b[j].namespaceURI
        && held.some(n => a[i].contains(n))) { takeAttributes(a[i], b[j]); morphChildren(a[i], b[j], held); }
      else old.replaceChild(b[j], a[i]);
    }
    for (; i < ea; i++) a[i].remove();
    for (; j < eb; j++) old.insertBefore(b[j], after);
  }
  /** Draws `html` in `el` replacing only what changed: a node that draws the same stays, and with it a selection in
   *  it, an image already decoded, the keyboard's focus, a diagram drawn; a row that grew by one entry adds one. */
  function morph(el, html) {
    const t = document.createElement('template');
    t.innerHTML = html;
    const sel = getSelection(), f = document.activeElement;
    const held = [f && f !== document.body ? f : null, sel.rangeCount ? sel.anchorNode : null, sel.rangeCount ? sel.focusNode : null].filter(n => n && el.contains(n));
    morphChildren(el, t.content, held);
  }
  /** Redraws one row: only what it draws differently (`morph`); nothing when that is the same. An answer that grew
   *  keeps its unchanged blocks' DOM. */
  VList.prototype.update = function (d, r, ctx, spare) {
    stats.work.drawn++;
    const foot = r.type === 'answer' ? R.answerFooter(r, ctx) : null;
    const curFoot = d.el.querySelector(':scope > .msg-f');
    if (r.type === 'answer' && d.el.firstChild && d.type === 'answer' && !r.item.ending && !d.el.querySelector('.endm') &&
        (curFoot ? curFoot.dataset.sig : '') === foot.sig) {
      const box = d.el.querySelector('.ans');
      // Kept only while it stays the same kind of answer (interim or not: its class).
      if (box && box.classList.contains('wmsg') === !!r.work) {
        const blocks = R.answerBlocks(r.item, ctx);
        const kids = box.children;
        let i = 0;
        for (; i < blocks.length; i++) {
          const k = kids[i];
          if (k && k.__raw === blocks[i].raw) continue;
          const el = document.createElement('div');
          el.setAttribute('data-assistant-block', '');
          // A Markdown block's source, as render.js's box has it (copied for a block selected whole).
          if (blocks[i].md != null) el.setAttribute('data-md', blocks[i].md);
          el.innerHTML = blocks[i].html;
          el.__raw = blocks[i].raw;
          if (!reduceMotion() && i >= kids.length) el.classList.add('new');
          if (k) box.replaceChild(el, k); else box.appendChild(el);
        }
        while (kids.length > blocks.length) box.removeChild(box.lastChild);
        const wait = d.el.querySelector('.wait1');
        if (r.item.streaming && !wait) d.el.insertAdjacentHTML('beforeend', '<div class="wait1"><span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>Writing…</div>');
        else if (!r.item.streaming && wait) { wait.remove(); announce('Answer finished'); }
        d.html = null;
        return;
      }
    }
    // The changes card opened or closed: toggled in place, never drawn empty for a moment.
    if (r.type === 'changes' && d.type === 'changes' && R.patchChanges(d.el, r, ctx)) { d.html = null; return; }
    // Drawn as it is (a setting that does not show in it, every row drawn again for one that changed): left alone, with
    // what the page did to it since (a diagram drawn, an image's fit, a live step rolling).
    const html = R.renderRow(r, ctx);
    if (html === d.html && r.type === d.type) return;
    if (r.type === 'user' && d.type === 'user') spareImages(d.el, spare || (spare = new Map()));
    if (d.el.firstChild) morph(d.el, html); else d.el.innerHTML = html;
    d.html = html;
    if (r.type === 'user' && spare && spare.size) reuseImages(d.el, spare);
    d.type = r.type;
    if (r.type === 'answer') {
      const box = d.el.querySelector('.ans');
      if (box) {
        const blocks = R.answerBlocks(r.item, ctx);
        [...box.children].forEach((k, i) => { if (blocks[i]) k.__raw = blocks[i].raw; });
      }
    }
    // A fold's one live step (a call, or Thinking) changed: the old one rolls up, the new one in. When both have
    // the same mark (the ring) it stays where it is, over the rolling rows (theirs hidden), and turns on (RINGS).
    const lv = r.type === 'fold' ? d.el.querySelector('.wk-live[data-live]') : null;
    const cur = lv && lv.firstElementChild ? lv.firstElementChild.outerHTML : null;
    const lead = lv && lv.firstElementChild ? lv.firstElementChild.querySelector(':scope > .lead') : null;
    const mark = lead ? lead.innerHTML : '';
    if (lv && d.live && d.live.id !== lv.dataset.live && !reduceMotion()) {
      const held = !!mark && mark === d.live.mark;
      lv.innerHTML = `<div class="wk-roll${held ? ' held' : ''}">${d.live.html}${cur}</div>` + (held ? `<span class="wk-mark"><span class="lead">${mark}</span></span>` : '');
    }
    d.live = lv ? { id: lv.dataset.live, html: cur, mark } : null;
    tickElapsed(d.el);
  };
  /** Rings (the `yx-spin` animation: `.spin`, `.yx-spin`, a pending chip's, a launch's) turn with the document's
   *  timeline, not from when they were drawn: a ring drawn again (a row, the dock, the sub-agent panel, a chip
   *  redrawn; the live step changed) goes on from the angle the one before it had. One observer for every redraw:
   *  when what was added holds a ring, the rings are set once, before the frame is drawn (its callback runs then);
   *  a redraw without a ring costs a selector match on what it added. */
  const RINGS = '.spin, .yx-spin, .chip.pend, .lc-ring';
  new MutationObserver(ms => {
    for (const m of ms) for (const n of m.addedNodes) {
      if (n.nodeType !== 1 || !(n.matches(RINGS) || n.querySelector(RINGS))) continue;
      for (const a of document.getAnimations()) if (a.animationName === 'yx-spin' && a.startTime !== 0) a.startTime = 0;
      return;
    }
  }).observe(document.body, { childList: true, subtree: true });

  // ----------------------------------------------------------------
  // Page structure.

  const $ = s => document.querySelector(s);
  const scroller = $('#scroller'), host = $('#rows');
  const list = new VList(scroller, host, $('#top-spacer'), $('#bottom-spacer'));
  // The view itself: hidden (no size) and shown again (hiddenPos in frame()).
  list.ro.observe(scroller);
  list.store = store;
  list.ctx = () => ctxFor(store);
  const dockEl = $('#dock'), pill = $('#latest'), announcer = $('#announce');

  function announce(text) { announcer.textContent = ''; setTimeout(() => { announcer.textContent = text; }, 30); }

  // Latency traces (protocol/latency-traces.md): with the device's Latency debug on (setLatencyTracing), the
  // page says when the frame that shows what a traced action waits for was drawn (`painted`, posted once that
  // frame is out). The host holds the traces; no trace id reaches the page. Off: nothing is posted.
  let tracing = false, paintQueue = [];
  // Watched for in the frames: the first after a reset; Stop pressed here ({before: the stop entries in the outbox
  // then, last: its own entry's receipt once seen}); older messages asked for (the oldest position before); the
  // request cards drawn last frame; the sends whose record was drawn (said once each).
  const paintWait = { open: false, stop: false, older: null, cards: null, sends: new Set() };
  function painted(what, o) { if (tracing) paintQueue.push(Object.assign({ type: 'painted', what }, o)); }
  /** A send's record drawn in the place of its entry (or its entry never drawn: the record came first). */
  function sendShown(id) {
    if (!tracing || !id || paintWait.sends.has(id)) return;
    paintWait.sends.add(id);
    painted('message.send', { commandId: id });
  }
  const agentWorks = () => { const a = store.header.live && store.header.live.activity; return !!a && ['working', 'compacting'].includes(a.state); };
  /** At the end of a frame that drew: what it showed of the actions watched; the notices go once the frame is out
   *  (those queued between frames too, which this frame drew). */
  function tracePaints() {
    if (paintWait.open && (loaded || (launch && !$('#launch').hidden))) { paintWait.open = false; painted('pane.open'); }
    if (!tracing) return;
    // A stop ends at the first frame in which `agent.interrupt` is no longer available, or in which its own entry,
    // seen on its way or delivered, has left the outbox (it leaves once the agent no longer works: the button is no
    // longer "Stopping…"); never by the activity or the composer's other states (03.03 §7.3). Refused: no end.
    if (paintWait.stop) {
      const w = paintWait.stop, mine = outbox.find(o => o.kind === 'agent.interrupt' && !w.before.has(cid(o)));
      if (mine) w.last = mine.unconfirmed ? 'unconfirmed' : mine.receipt;
      if (w.last === 'refused') paintWait.stop = false;
      else if (!interruptAvailable() || (!mine && (w.last === 'pending' || w.last === 'delivered'))) { paintWait.stop = false; painted('agent.stop'); }
    }
    if (paintWait.older && !loadingEarlier) {
      const before = paintWait.older.before;
      let n = 0;
      for (const it of store.items) { if (before != null && P.cmpPos(it.position, before) >= 0) break; n++; }
      paintWait.older = null;
      painted('history.older', { items: n });
    }
    // The conversation's cards: in the dock, or in the middle before its first message (a launch's ask is not one).
    const cards = [...dockEl.querySelectorAll('.yx-card.req:not(.lc-ask)'), ...(launch ? [] : $('#launch').querySelectorAll('.yx-card.req'))].map(c => c.dataset.req);
    if (paintWait.cards) {
      const pending = new Set(((store.header.live && store.header.live.requests) || []).map(r => r.id));
      for (const id of paintWait.cards) if (!cards.includes(id) && !pending.has(id)) painted('request.answer', { requestId: id });
    }
    paintWait.cards = cards;
    if (paintQueue.length) { const q = paintQueue; paintQueue = []; setTimeout(() => { for (const m of q) post(m); }, 0); }
  }

  let scheduled = false, needProject = true;
  // The projection's rows per turn group, kept across frames (projection.js `memo`); a new conversation starts it again.
  const projMemo = {};
  // The key of the row each task notice was last drawn in (projection.js `noticeKeys`): a row of notices keeps its
  // key, and so its open state and the reading position on it, while any of its notices is held; a notice that is no
  // longer held leaves it. Per conversation.
  const noticeKeys = new Map();
  function schedule(project) {
    if (project) needProject = true;
    if (scheduled) return;
    scheduled = true;
    requestAnimationFrame(frame);
  }
  let lastDock = null;
  const NO_DOCK = { strips: [], banner: null, requests: [], queue: [], goal: null, schedules: [], auth: null };
  // The reading position across the pane being hidden and shown again
  // (another pane, tab or workspace in front, the web view detached or laid
  // out at no size): while the view has no size nothing is measured (rows
  // measured at no width would spoil every height) or scrolled, and when it
  // has its size again the position it had is put back (the row being read
  // and the offset into it, or following the bottom), whatever scroll offset
  // the engine kept meanwhile.
  // Loaded: the host sent the conversation's header since the page was reset (it sends nothing until
  // the watch has its first snapshot). Until then the list shows that it is loading, not that the
  // conversation is empty. A watch that ended before that: why (`closed`).
  let loaded = false, loadError = null, buildingTimer = null;
  const BUILDING_MAX_MS = 8000;
  let hiddenPos = null;
  // A position the host gave back with `reset` (the same conversation shown
  // again in a new page: the pane's view recreated, the web content reloaded):
  // applied once the conversation's rows are there.
  let restorePos = null;
  // The user's hand on the view. Drawing never waits for it;
  // only the page's own scroll writes do, in `list.render(hold)`: no write while a touch is down or a
  // touch / its momentum moved the view within HOLD ms (an iOS bounce or a finger fought by a write
  // shook the view). A lost touchend cannot hold it: a touch counts only while its events are
  // recent (HOLD_TOUCH). One timer re-evaluates withheld writes when the window ends; it always ends.
  const HOLD = 200, HOLD_TOUCH = 1000;
  let touching = false, handAt = -1e9, holdTimer = null;
  function holding() {
    const since = performance.now() - handAt;
    return since < HOLD || (touching && since < HOLD_TOUCH);
  }
  /** When the hold ends, from the last hand event: then one more render makes the withheld write. */
  function holdEndsIn() { return Math.max(0, (touching ? HOLD_TOUCH : HOLD) - (performance.now() - handAt)); }
  function armHold() {
    clearTimeout(holdTimer);
    holdTimer = setTimeout(() => { holdTimer = null; if (holding()) armHold(); else schedule(true); }, holdEndsIn() + 10);
  }
  function hand() { handAt = performance.now(); armHold(); }
  document.addEventListener('touchstart', () => { touching = true; hand(); }, { capture: true, passive: true });
  document.addEventListener('touchmove', hand, { capture: true, passive: true });
  for (const t of ['touchend', 'touchcancel']) {
    document.addEventListener(t, ev => { touching = !!(ev.touches && ev.touches.length); hand(); }, { capture: true, passive: true });
  }
  /** The view's offset inside its ends (iOS reports past them while it bounces, and keeps an offset
   *  past them while content is drawn again; CSS zoom rounds the extent). */
  function pastEnds() { const t = scroller.scrollTop; return t < -0.5 || t > scroller.scrollHeight - scroller.clientHeight + 0.5; }
  function viewTop() { return Math.max(0, Math.min(scroller.scrollTop, scroller.scrollHeight - scroller.clientHeight)); }
  function frame() {
    scheduled = false;
    const hands = holding();
    if (!scroller.clientHeight || !scroller.clientWidth) {
      if (!hiddenPos) hiddenPos = { following: list.following, anchor: list.following ? null : (list.lastAnchor || null) };
      return;
    }
    if (hiddenPos) {
      list.following = hiddenPos.following;
      list.pendingAnchor = hiddenPos.anchor;
      list.snap = true;
      hiddenPos = null;
      needProject = true;
    }
    if (needProject) {
      needProject = false;
      const t0 = performance.now();
      // A launch has no conversation yet: no rows and no dock; it is drawn on its own (renderLaunch).
      const out = launch ? { rows: [], dock: NO_DOCK, hidden: 0 } : P.project({ memo: projMemo, noticeKeys, items: store.items, turns: store.turns, live: store.header.live, info: store.header.info,
        agentName: meta.agentName, hasMore: !!store.header.has_more, loadingEarlier, showUnrenderable: !!meta.showUnrenderable, showHooks: !!meta.showHooks,
        dismissedTasks: [...(meta.dismissedTasks || []), ...dismissedHere], loaded, loadError, sent: sentNow() });
      // Before the first message its pending requests are drawn in the middle of the pane (renderLaunch), with no
      // empty row and none in the dock.
      centred = centredRequests(out.rows);
      if (centred) { out.rows = []; out.dock = Object.assign({}, out.dock, { requests: [] }); }
      stats.lastProjectMs = performance.now() - t0;
      stats.work.projected += projMemo.projected || 0;
      hiddenItems = out.hidden || 0;
      if (restorePos && store.items.length) {
        const a = restorePos.anchor;
        if (!restorePos.following && a && out.rows.some(r => r.key === a.key)) { list.following = false; list.pendingAnchor = a; }
        else list.following = true;
        list.snap = true;
        restorePos = null;
      }
      list.setRows(out.rows, quietRows);
      quietRows = false;
      invalidateHolding(askWork(workLoads, out.rows));
      readAhead(workLoads, out.rows);
      // The work strip's tasks: the native box's button and sheet (nativeTasks); the page draws no strip for them.
      native.work = out.dock.strips.find(s => s.kind === 'work') || null;
      if (nativeBox()) syncNative();
      const dh = dockHtml(out.dock);
      if (dh !== lastDock) { lastDock = dh; renderDock(dh); }
      renderLaunch();
    }
    list.render(hands);
    markJumped();
    updatePill();
    reportPosition();
    if (host.querySelector('.mmd:not([data-state])')) drawDiagrams();
    tracePaints();
    // Held, an earlier page is asked for all the same (it arrives above, taken up by the lead), but not
    // while the view is past its ends (iOS bounces there; the page waits for it to settle).
    if (hands) { if (!pastEnds()) maybeLoadEarlier(); return; }
    if (store.items.length && stats.firstContentMs == null && stats.t0 != null) {
      stats.firstContentMs = performance.now() - stats.t0;
      post({ type: 'firstContent', ms: stats.firstContentMs, items: store.items.length });
    }
    maybeLoadEarlier();
  }

  // The reading position, for the host to give back if this pane's page is
  // made again (`reset({position})`): following the bottom, or a row and the
  // offset into it. Sent when it changed, at most a few times a second.
  let posSent = null, posTimer = null;
  function reportPosition() {
    if (!store.items.length || restorePos) return;
    const pos = list.following ? { following: true } : list.lastAnchor ? { following: false, anchor: { key: list.lastAnchor.key, off: Math.round(list.lastAnchor.off) } } : null;
    const s = pos && JSON.stringify(pos);
    if (!s || s === posSent) return;
    clearTimeout(posTimer);
    posTimer = setTimeout(() => { posSent = s; post({ type: 'position', position: pos }); }, 250);
  }

  // Jump to latest: only once the view is at least half a screen above the bottom.
  function distanceFromBottom() { return Math.max(0, scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight); }
  function updatePill() {
    const show = !list.following && distanceFromBottom() >= scroller.clientHeight / 2;
    pill.hidden = !show;
    document.body.dataset.followBottom = String(list.following);
    const n = pill.querySelector('.n');
    n.textContent = list.newCount > 99 ? '99+' : String(list.newCount);
    n.hidden = list.newCount === 0;
  }

  // Following the bottom, decided by the direction the user moves the view
  // (wheel, trackpad with momentum, touch, keys, the scroll bar: whatever
  // scrolls it, not which input): any move up leaves the bottom, a move down
  // that reaches it (within 24px) follows again. It used to be decided by the
  // distance alone (within 24px: following), so a slow scroll up of a few
  // pixels from the bottom made the view follow again and the next frame put
  // it back: it shook in place, and on a touch screen it could not be scrolled
  // at all. The page's own moves (`scrollTo`) are not the user's.
  let lastTop = scroller.scrollTop, lastHeight = scroller.scrollHeight;
  scroller.addEventListener('scroll', () => {
    // Not shown: the engine's own moves (an offset dropped while hidden) are nobody's.
    if (!scroller.clientHeight || !scroller.clientWidth || hiddenPos) return;
    const top = viewTop();
    // A touch's motion (the finger, then its momentum and bounce until they stop) keeps the hand on.
    if (holding() && !(list.setTop != null && Math.abs(scroller.scrollTop - list.setTop) < 1)) hand();
    const mine = list.setTop != null && Math.abs(scroller.scrollTop - list.setTop) < 1;
    list.setTop = null;
    // The content's height changed since the last scroll event: the move is the content's, not the user's.
    const grew = scroller.scrollHeight !== lastHeight;
    lastHeight = scroller.scrollHeight;
    if (!mine && !grew) {
      const dist = scroller.scrollHeight - top - scroller.clientHeight;
      const was = list.following;
      // Up and above the bottom (a bounce settling at the bottom is not up).
      if (top < lastTop - 0.5 && dist > 0.5) list.following = false;
      else if (top >= lastTop - 0.5 && dist < 24) list.following = true;
      if (list.following && !was) list.newCount = 0;
    }
    lastTop = top;
    stats.scrollEvents++;
    schedule();
  }, { passive: true });

  // Scroll bars show while the user scrolls and fade out shortly after (chat.css `.sb-on`),
  // like macOS's overlay scrollers whatever the system setting. The view following the
  // bottom on its own (streaming, pages above) is not the user scrolling.
  // The user's hand: a wheel or trackpad, a drag (the thumb, a selection), a touch or a key just now.
  const sbTimers = new WeakMap();
  let userInputAt = -1e9;
  const byUser = () => { userInputAt = performance.now(); };
  for (const t of ['wheel', 'pointerdown', 'pointermove', 'touchmove', 'keydown']) {
    document.addEventListener(t, ev => { if (t !== 'pointermove' || ev.buttons) byUser(); }, { capture: true, passive: true });
  }
  document.addEventListener('scroll', ev => {
    const el = ev.target === document ? document.scrollingElement : ev.target;
    if (!el || !el.classList || performance.now() - userInputAt > 400) return;
    el.classList.add('sb-on');
    clearTimeout(sbTimers.get(el));
    sbTimers.set(el, setTimeout(() => el.classList.remove('sb-on'), 500));
  }, { capture: true, passive: true });

  function jumpToLatest() {
    list.following = true; list.newCount = 0;
    list.scrollTo(1e9);
    schedule();
  }
  pill.addEventListener('click', jumpToLatest);
  /** Scrolls so the row `key` (or the row holding item `key`) is at the top. */
  function revealRow(key) {
    list.layout();
    let i = list.index.get(key);
    if (i == null) i = list.rows.findIndex(r => (r.item && r.item.id === key) || (r.items && r.items.some(x => x.id === key)));
    if (i == null || i < 0) return false;
    list.following = false;
    list.scrollTo(list.offsets[i] + list.headerOffset() - 8);
    list.pendingAnchor = { key: list.rows[i].key, off: -8 };
    // A jump: the rows are drawn where they belong at once. The scroll written here is the page's, not the
    // user's, so `motion` would take the rows measured on arrival (estimated heights above) for rows that moved
    // and slide them there, the revealed row too.
    list.snap = true;
    schedule();
    return true;
  }

  // Earlier pages are read before the reader reaches the top (readers scroll up a lot): once what is loaded
  // above the view is less than EARLIER_SCREENS screens, or the list is shorter than the view, one page at a
  // time (`loadingEarlier` until the host's setLoading(false)). A page arriving above keeps the row being read.
  const EARLIER_SCREENS = 2;
  function maybeLoadEarlier() {
    if (loadingEarlier || !store.header.has_more) return;
    if (scroller.scrollTop < scroller.clientHeight * EARLIER_SCREENS || store.items.length && list.total < scroller.clientHeight) {
      loadingEarlier = true;
      stats.pages++;
      if (tracing) paintWait.older = { before: store.items.length ? store.items[0].position : null };
      post({ type: 'loadEarlier' });
      schedule(true);
    }
  }

  // ----------------------------------------------------------------
  // The dock above the composer: activity strips, banner, request cards,
  // the outbox tray and the composer (Above the composer, P0-17, P1-17).

  let composer = { mode: 'disabled', reason: 'Sending is not available yet in this build' };
  // The composer as the host sets it (setComposer); `composer` is it, or the launch's while there is one (syncComposer).
  let hostComposer = composer;
  // The agent this pane's terminal is starting (`Terminal.launch`, setLaunch), null when none. `launchLeft`: a
  // launch ended since the last reset (the next reset to another conversation takes the composer's text and
  // what is still on its way, as a hand-over does); `launchCarried`: the waiting messages were handed over to
  // the conversation shown now (they go with prompt.submit); `launchStall`: the launch as it was when
  // `launch.send` was refused not_ready or launch_ended (nothing is sent again until it changes).
  let launch = null, launchLeft = false, launchCarried = false, launchStall = null, launchSendSeq = 0, lastLaunch = null;
  // A ready launch handed over to the conversation it started (reset): its settings stand in for the chips and "+"
  // stays off in its place until the conversation shows a setting of its own, so the row neither blinks nor moves
  // while the conversation's header is on its way (chipLaunch). Null once another launch comes, the launch ends
  // without a conversation, or the pane shows another conversation.
  let heldLaunch = null;
  let outbox = [];
  let draft = '', receipt = null;
  // A snapshot of complete prompts in this conversation, newest first. Edits leave
  // browsing; ordinary multiline cursor movement, IME and menus retain their keys.
  let promptHistory = null, promptHistoryComposing = false;
  function historyKey(ev, ta) {
    if (ta.disabled || ta.readOnly || locked() || promptHistoryComposing || imeKey(ev)
        || ev.metaKey || ev.ctrlKey || ev.altKey || ev.shiftKey || cmd.chipMenu || menuState()) return false;
    if (promptHistory && ta.value !== promptHistory.shown) promptHistory = null;
    if (ev.key === 'Escape' && promptHistory) {
      showHistoryText(ta, promptHistory.original);
      promptHistory = null;
      ev.preventDefault();
      return true;
    }
    if (ev.key !== 'ArrowUp' && ev.key !== 'ArrowDown') return false;
    if (ta.selectionStart !== ta.selectionEnd) return false;
    const older = ev.key === 'ArrowUp';
    if (!promptHistory) {
      if (!older || ta.value !== '') return false;
      const texts = [];
      for (let i = store.items.length - 1; i >= 0; i--) {
        const it = store.items[i], blocks = it.blocks || [];
        if (it.kind !== 'user_message' || !blocks.length || !blocks.every(b =>
            (b.type === 'text' || b.type === 'paste') && typeof b.body?.text === 'string' && !b.body.truncated && !b.body.content)) continue;
        const text = blocks.map(b => b.body.text).join('\n\n');
        if (text.trim()) texts.push(text);
      }
      if (!texts.length) return false;
      promptHistory = {texts, index: -1, original: ta.value, shown: ta.value};
    } else if (ta.value.includes('\n') || ta.closest('#composer').classList.contains('multi')) {
      if (older ? ta.selectionStart !== 0 : ta.selectionEnd !== ta.value.length) return false;
    }
    const next = promptHistory.index + (older ? 1 : -1);
    if (next >= promptHistory.texts.length) { ev.preventDefault(); return true; }
    const text = next < 0 ? promptHistory.original : promptHistory.texts[next];
    promptHistory.index = next;
    promptHistory.shown = text;
    showHistoryText(ta, text);
    if (next < 0) promptHistory = null;
    ev.preventDefault();
    return true;
  }
  function showHistoryText(ta, text) {
    draft = text;
    ta.value = text;
    ta.setSelectionRange(text.length, text.length);
    // A recalled slash command is text until edited; browsing must not open its menu.
    cmd.closedFor = text;
    autosize(ta); saveDraft(); renderMenu(); renderSend();
  }

  // The composer's own send: until it is delivered or refused its text stays in the
  // composer, read-only, and nothing else draws it. {id: its command (null until the receipt names it),
  // snap: the outbox's ids when it was sent (a new prompt entry until then is presumed to be it),
  // state: 'sending' | 'pending' | 'unknown' | 'unconfirmed', seen: its entry was in the outbox, text,
  // held: the held-until-sign-in message it sends (that row says it; the composer is not locked),
  // retry: it is a Retry's new command}. null: none.
  let own = null;
  const locked = () => !!own && !own.held;
  // Send anyway asked, waiting for its confirmation (03.03 §9): {kind: 'composer' (its text), 'held' (a held
  // message, `target`), 'entry' (a refused message in the transcript, `target` its command), 'launch' (the
  // composer's text for the launch), reason (the sentence's), text (the sentence)}. null: none.
  let anyway = null;
  // The refused message whose Send anyway is on its way (`sendAnyway`), until its result: not offered again.
  let anywayEntry = null;
  // "Check session" (`agent.verify_session`) on the session warning: {busy: true, commandId} while it runs (and,
  // verified into another conversation, until the pane moves to it), {note} when it bound nothing. null: none.
  let verify = null;
  // Entries let go here (a refusal the composer says, Dismiss, Unblock, Retry): drawn nowhere after.
  const letGo = new Set();
  // The held messages an Edit is taking back (the agent may give back every one it holds), until takenBack:
  // never drawn in the transcript meanwhile, though the agent's queue stops showing them before the outbox
  // lets them go (they are on their way into the composer, not sent).
  const takingBack = new Set();
  // Unblock was pressed here while sending was off for `outcome_unknown`: that reason is this page's own
  // until the capabilities no longer give it (its entry may leave first), so no hint says it meanwhile.
  let unblocked = false;
  // The last command of this page's own that is over here while the capabilities may still name it: one let go by
  // an Unblock (its entry's, a held message's, or the line's for another device's send), or an answer whose result
  // came (onAnswer). While `gate_command` still names it, the gate is this page's doing, not another's.
  let gateLetGo = null;
  // Sends drawn in the transcript: the last recorded position when each was first drawn (its record
  // comes after it); those drawn last frame; a delivered one that just left the outbox, kept until its
  // record is drawn (the outbox and the record reach the page apart, either first).
  const sentAfter = new Map(), handoff = new Map();
  let sentDrawn = new Map(), adoptOwn = false;
  const HANDOFF_MS = 2000;
  // The composer's `/` menu and chips (commands.js): the source's list
  // (`agent.commands`, read once per conversation), the selected row, the
  // draft the menu was closed for (Esc), the chip whose menu is open (its
  // highlighted row and what its filter holds), a setting change in flight
  // and the words after it.
  const cmd = { list: null, asked: false, sel: 0, closedFor: null, chipMenu: null, chipSel: 0, chipQuery: '', busy: null, note: null, failed: null, unconfirmed: null };
  // The open dock card, and each other conversation's (by its draftKey, the key reset tells conversations
  // apart by): a reset of the same conversation keeps the card; another one shows its own, none if never seen.
  // In memory only, the most recent DOCK_KEEP.
  const dockOpen = { card: null }, dockByKey = new Map();
  const DOCK_KEEP = 64;
  function switchDock(from, to) {
    dockByKey.delete(from);
    if (dockOpen.card) { dockByKey.set(from, dockOpen.card); if (dockByKey.size > DOCK_KEEP) dockByKey.delete(dockByKey.keys().next().value); }
    dockOpen.card = dockByKey.get(to) || null;
  }
  // The native composer on touch (`meta.nativeComposer`): the page keeps the
  // composer's state and logic (the draft, its own send, receipts, chips, the `/` menu, the breakdown)
  // and draws no `#composer`; it posts `composerState` (nativeState) and the box calls
  // `yahuiChat.composer.*`. The draft the box last told (or was told): a draft the page changed
  // itself (cleared on delivery, a command inserted, a message taken back) gets a new `textRev`;
  // `focusRev`: the page asks the box to take the keyboard.
  const nativeBox = () => !!meta.nativeComposer;
  const native = { seen: null, rev: 0, focus: 0, last: '', queued: false, work: null };
  /** The box's context popover (its own, drawn natively at the ring): open or not; while open, "As of" is
   *  kept current. */
  const ctxNative = { open: false, timer: 0 };

  // Reasons in words (P0-17): one table with the request cards (requests.js).
  function reasonText(code, fallback) { return Q.words(code, meta.agentName, fallback); }

  // This page's own answer to a request while it is in flight (requests.js
  // `reduce`), the choice made on a question card and the text typed for its
  // choices (request id → {option id: text}), the answers on a card of
  // questions answered together (request id → {question id: {ids, text,
  // other}}, requests.js `together`), and the answers sent by command id (so
  // an outbox entry can be named). Kept until the request leaves, so the card
  // drawn again keeps them.
  let answerState = {};
  const picks = new Map();
  const ptexts = new Map();
  const qpicks = new Map();
  // A card's text entry is in an input method's composition (renderDock waits for its end).
  let entryComposing = false;
  // When an input method's composition last ended, in event time (`imeKey`).
  let compositionEndedAt = -Infinity;
  document.addEventListener('compositionend', ev => { compositionEndedAt = ev.timeStamp; }, true);
  /** A key that belongs to an input method, never Send or a choice: one sent while it composes, the Enter
   *  that ends its composition (WebKit sends it with keyCode 229 and isComposing false), and a key that
   *  arrives right after its composition ended (the same keypress). */
  const imeKey = ev => ev.isComposing || ev.keyCode === 229 || ev.timeStamp - compositionEndedAt < 50;
  const answerLabels = new Map();
  let answerTimer = null;
  function onAnswer(ev) {
    const was = answerState.inflight;
    // This page's answer ended (delivered, or refused after admission): the source releases the write gate it held
    // with its result, and the capabilities that stop naming it come in a later update (they travel apart, either
    // first). Until then the gate is this page's doing, as for a command it let go (gateLetGo).
    if (ev.type === 'result' && was && ev.commandId && (!was.commandId || was.commandId === ev.commandId)
      && (!ev.requestId || ev.requestId === was.requestId) && (ev.receipt === 'delivered' || ev.receipt === 'refused')) gateLetGo = ev.commandId;
    answerState = Q.reduce(answerState, Object.assign({ now: Date.now() }, ev));
    if (ev.type !== 'live') answerState = Q.reduce(answerState, { type: 'live', requests: liveRequests(), now: Date.now() });
    // The dock is drawn again only where what it draws changed (renderDock): a refresh that repeats the same
    // requests leaves their cards as they are (a press on a choice stays a click).
    schedule(true);
    // Time-based changes (held buttons release, "not confirmed") need a projection of their own.
    clearTimeout(answerTimer);
    const f = answerState.inflight;
    const at = Math.max(answerState.holdUntil || 0, f && f.delivered ? f.deliveredAt + Q.CONFIRM_WAIT : 0);
    if (at > Date.now()) answerTimer = setTimeout(() => schedule(true), at - Date.now() + 50);
  }
  function answer(requestId, optionId) {
    const r = liveRequest(requestId);
    const o = r && (r.options || []).find(x => x.id === optionId);
    if (!r || !o) return;
    const c = Q.card(r, cardEnv(r));
    const co = c.options.find(x => x.id === optionId);
    if (!co) return;
    if (co.terminal) { post({ type: 'openTerminal' }); return; }
    if (co.disabled) return;
    // A choice typed on the card: its text goes with it (Submit waits for it).
    if (co.entry) {
      const s = c.submit;
      if (!s || s.disabled || s.option !== optionId || s.text == null) return;
      onAnswer({ type: 'send', requestId, optionId, label: s.said });
      post({ type: 'answer', requestId, optionId, text: s.text });
      // Text that may be secret (`secret_unknown`): this page's copy goes once it is sent.
      if (c.question && c.question.secret_unknown === true) ptexts.set(requestId, Object.assign({}, ptexts.get(requestId), { [optionId]: '' }));
      return;
    }
    onAnswer({ type: 'send', requestId, optionId, label: o.label });
    // A launch's ask (one option, no text): `launch.answer`, named by the launch.
    if (launch && r === launch.ask) post({ type: 'launchAnswer', launch_id: launch.id, request_id: requestId, option_id: optionId });
    else post({ type: 'answer', requestId, optionId });
  }
  /** Questions answered together (`answer_by: questions`): the submit option with one answer per question (03.03 §9). */
  function answerTogether(requestId) {
    const r = liveRequest(requestId);
    const s = r && Q.card(r, cardEnv(r)).submit;
    if (!s || s.disabled || !s.answers) return;
    onAnswer({ type: 'send', requestId, optionId: s.option, label: s.summary });
    post({ type: 'answer', requestId, optionId: s.option, answers: s.answers });
    // A typed answer that may be secret (`secret_unknown`): this page's copy goes once it is sent, so neither
    // the entry nor the pending line draws it again (only what the agent's record shows is drawn).
    const mine = qpicks.get(requestId);
    for (const q of r.questions || []) {
      if (q.secret_unknown === true && mine && mine[q.id] && mine[q.id].text) mine[q.id] = Object.assign({}, mine[q.id], { text: '' });
    }
  }
  /** The requests a card is drawn for: the conversation's, or while there is a launch its ask alone. */
  function liveRequests() {
    if (launch) return launch.state === 'asking' && launch.ask ? [launch.ask] : [];
    return (store.header.live && store.header.live.requests) || [];
  }
  function liveRequest(id) { return liveRequests().find(x => x.id === id); }
  function askingTools() { return ((store.header.live && store.header.live.requests) || []).map(r => r.tool_call || '').join(' '); }
  function cardEnv(r) {
    // A launch's ask is answered by keys (`launch.answer`, listed with `agent.launch`): no conversation capabilities.
    const caps = launch && r === launch.ask ? { available: ['request.answer'], unavailable: {} } : store.header.capabilities || {};
    return { agentName: meta.agentName, readOnly: meta.readOnly, capabilities: caps, answer: answerState, now: Date.now(), selected: picks.get(r.id), texts: ptexts.get(r.id), chosen: qpicks.get(r.id) };
  }

  function dockHtml(d) {
    const e = R.esc;
    let h = '';
    // The agent's goal (`live.goal`): one pin line, its state in a word.
    if (d.goal) h += goalHtml(d.goal);
    // Wakeups and schedules (`live.schedules`, design `schedulechip`): one pin each.
    if (d.schedules && d.schedules.length) h += schedulesHtml(d.schedules);
    // Activities: one strip each, tucked behind the front one; ▴ opens a card. With the native box the work
    // strip is not drawn: its tasks are the box's button and sheet (nativeTasks).
    const strips = nativeBox() ? d.strips.filter(s => s.kind !== 'work') : d.strips;
    if (strips.length) {
      const open = dockOpen.card && strips.find(s => s.key === dockOpen.card);
      const label = strips.map(stripLabel).join(', and ');
      h += `<div class="stk${strips.length > 1 ? '' : ' one'}" data-n="${strips.length}" role="group" aria-label="${e(label)}">`;
      for (const s of strips) {
        if (open && s.key === open.key) continue;
        h += stripHtml(s);
      }
      if (open) h += cardHtml(open);
      h += `</div>`;
    }
    if (d.banner) h += bannerHtml(d.banner);
    for (const [i, r] of d.requests.entries()) h += requestHtml(r, i, d.requests.length);
    // Held messages Yahui sent are shown by their outbox rows (Queued / Steering), or by the composer
    // while its own send's receipt is on its way; the rest here.
    // Only `queued` and `steer` are held messages; another delivery word is not drawn. One whose text the agent
    // shows cut (`text_cut`) is drawn as shown, without Edit: its text is not the message's.
    const taken = heldPairs().taken;
    const held = d.queue.filter(q => HELD.has(q.delivery) && !taken.has(q.id));
    if (held.length) h += `<div class="yx-queue"><div class="yx-queue-head">At ${e(meta.agentName)} · ${held.length}</div>` + held.map(q => `<div class="yx-qi"><span class="state">${q.delivery === 'steer' ? 'Steering' : 'At agent'}</span><span class="tx">${e(q.text && q.text.text || '')}</span>${q.delivery !== 'steer' && !q.text_cut ? editButton(null, q.text && q.text.text) : ''}${q.delivery !== 'steer' && canSteer() ? `<button type="button" class="yx-steer" data-act="steer" title="${e(steerTitle())}">Send now</button>` : ''}</div>`).join('') + `</div>`;
    if (d.auth) h += authHtml(d.auth);
    return h;
  }
  // The sign-in card (design `logincard`, tier A): the agent needs its own sign-in (`live.auth`).
  // Yahui handles no credentials: the one action switches the pane to the agent's terminal,
  // where its own flow runs. It goes when the live state no longer says so.
  function authHtml(a) {
    const e = R.esc, n = meta.agentName;
    const waiting = a.state === 'signing_in';
    const kicker = waiting ? `<span class="yx-spin" style="width:10px;height:10px" aria-hidden="true"></span>Waiting for sign-in in the terminal…`
      : `<span class="yx-dot bad" aria-hidden="true"></span>${e(n)} is signed out${meta.readOnly && meta.machine ? ' on ' + e(meta.machine) : ''}`;
    const title = waiting ? '' : `<p class="yx-title">${e(n)} needs you to sign in</p>`;
    const detail = a.detail ? R.firstLine(String(a.detail)) : '';
    const btn = meta.readOnly || meta.canOpenTerminal === false ? ''
      : `<div class="yx-actions"><button type="button" class="yx-btn${waiting ? '' : ' primary'}" data-act="open-terminal" title="Switches this pane to its terminal, where ${e(n)} signs in">${waiting ? 'Show terminal' : 'Open terminal'}</button></div>`;
    return `<div class="yx-card auth" data-auth="${e(a.state)}" role="group" aria-label="${e(waiting ? 'Waiting for sign-in in the terminal' : n + ' needs you to sign in')}">` +
      `<div class="yx-kicker">${kicker}</div>${title}${detail ? `<p class="auth-detail" title="${e(detail)}">${e(detail)}</p>` : ''}${btn}</div>`;
  }
  // A launch (03.03 §2.2) in the middle of the pane, in place of a conversation (requests.js launchView):
  // starting the agent's mark in a turning ring and "Starting <agent>…"; ready the mark and the agent's name,
  // nothing turning (the agent is up and takes the first message); asking its ask as a
  // request card (the options as the agent words them, in its order; the decline in the danger tone);
  // needs_terminal the reason in one sentence under a red dot and the agent's name, the screen's line, and
  // Open terminal, or for signed_out the sign-in card.
  // Without a launch, a conversation's requests before its first message (`centred`) are drawn here the same way.
  function launchHtml() {
    if (!launch && centred) return `<div class="lc-center">${centred.map((r, i) => requestHtml(r, i, centred.length, true)).join('')}</div>`;
    const v = Q.launchView(launch, meta.agentName);
    if (!v) return '';
    const e = R.esc, n = meta.agentName;
    if (v.view === 'start') {
      return `<div class="lc-start" role="status" data-launch="${e(launch.state)}"><span class="lc-ring" aria-hidden="true">${meta.markHtml || ''}</span><span>${e(v.text)}</span></div>`;
    }
    if (v.view === 'ask') return `<div class="lc-center">${requestHtml(launch.ask, 0, 1, true)}</div>`;
    if (v.view === 'signin') return `<div class="lc-center">${authHtml({ state: 'signed_out', detail: v.detail })}</div>`;
    // Send anyway (a launch that needs the terminal with `overridable`): the composer's text, after a confirmation.
    const term = meta.readOnly || meta.canOpenTerminal === false ? ''
      : `<button type="button" class="yx-btn primary" data-act="open-terminal" data-fk="term" title="Switches this pane to its terminal">Open terminal</button>`;
    const force = v.anyway && !meta.readOnly ? `<button type="button" class="yx-btn" data-act="anyway-launch">Send anyway</button>` : '';
    const btn = term || force ? `<div class="yx-actions">${term}${force}</div>` : '';
    return `<div class="lc-center"><div class="yx-card lc-term" data-reason="${e(v.reason || '')}" role="group" aria-label="${e(n + ': ' + v.text)}">` +
      `<div class="yx-kicker"><span class="yx-dot bad" aria-hidden="true"></span>${e(n)}</div><p class="yx-title">${e(v.text)}</p>` +
      `${v.detail ? `<p class="lc-detail" title="${e(v.detail)}">${e(v.detail)}</p>` : ''}${R.diagnosisHtml(v.diagnosis, n)}${btn}</div></div>`;
  }
  /** Draws the launch when it changed; a control of its card keeps the keyboard (the same one, else the composer). */
  function renderLaunch() {
    const el = $('#launch'), html = launchHtml();
    if (html === lastLaunch) return;
    const a = document.activeElement, mine = !!(a && el.contains(a));
    // A card's text entry in the middle of an input method's composition: drawn once it ends (renderDock).
    if (mine && entryComposing && isEntry(a)) return;
    lastLaunch = html;
    const fk = mine && a.dataset ? a.dataset.fk : null;
    const rq = mine && a.closest('[data-req]'), rid = rq ? rq.dataset.req : null;
    el.innerHTML = html;
    el.hidden = !html;
    tickElapsed(el);
    fillEntries();
    if (!mine) return;
    const scope = (rid && el.querySelector(`[data-req="${CSS.escape(rid)}"]`)) || el;
    const t = fk && scope.querySelector(`[data-fk="${CSS.escape(fk)}"]:not([disabled])`);
    if (t) t.focus(); else focusComposer();
  }
  // A conversation's pending requests while it shows nothing yet (03.03 §6, before the first message), drawn in
  // the middle of the pane by renderLaunch; null otherwise (a launch, an item or a message drawn, no request).
  let centred = null;
  function centredRequests(rows) {
    const rs = (store.header.live && store.header.live.requests) || [];
    return !launch && rs.length && rows.length === 1 && rows[0].type === 'empty' ? rs : null;
  }
  // The goal pin (design `goalchip`, one line; drawn above the dock's strips): what the
  // agent's goal is and its state. A stopped goal (blocked, failed, a budget or usage
  // limit) is drawn in danger with its reason when the status gives one; a met one in
  // success; paused in attention. A cleared goal is no goal: no pin.
  const GOAL_WORDS = {
    active: ['Goal', ''], paused: ['Goal paused', 'paused'], met: ['Goal met', 'ok'],
    blocked: ['Goal blocked', 'fail'], failed: ['Goal failed', 'fail'],
    budget_limited: ['Goal stopped', 'fail', 'token budget reached'], usage_limited: ['Goal stopped', 'fail', 'usage limit reached'],
  };
  function goalHtml(g) {
    const e = R.esc;
    const st = g.status || 'active';
    const [label, cls, why] = GOAL_WORDS[st] || ['Goal · ' + st, ''];
    const k = n => n >= 1000 ? Math.round(n / 1000) + 'k' : String(n);
    const meta = [g.time_used_s ? P.fmtDur(g.time_used_s * 1000) : '', g.tokens_used ? k(g.tokens_used) + (g.token_budget ? ' / ' + k(g.token_budget) : '') : ''].filter(Boolean).join(' · ');
    const obj = g.objective || '';
    const aria = [label, why, obj].filter(Boolean).join('. ');
    // A goal no longer pursued (met, stopped): ✕ dismisses it for this conversation (dismissTasks).
    const x = P.goalDismissable(g) ? `<button type="button" class="pbtn goal-x" data-act="dismiss-goal" data-target="${e(P.goalKey(g))}" aria-label="Dismiss goal" title="Dismiss">✕</button>` : '';
    return `<div class="pins goalpins"><div class="pin goal${cls ? ' ' + cls : ''}" data-goal="${e(st)}" role="status" aria-label="${e(aria)}"><span class="pi-ic goal" aria-hidden="true"></span><b>${e(label)}</b>` +
      `<span class="pt" title="${e(obj)}">${e(obj)}</span>${why ? `<span class="pm pwhy">${e(why)}</span>` : ''}${meta ? `<span class="pm">${e(meta)}</span>` : ''}${x}</div></div>`;
  }
  // Schedule pins (design `schedulechip`, the minimal form): clock mark, "Next: <time>" and the
  // label (a wakeup's reason, a cron's schedule in words); the raw schedule in the tooltip. A
  // time not today carries its date; a schedule whose next time is unknown says "Scheduled".
  function schedulesHtml(list) {
    const e = R.esc;
    const pins = list.map(s => {
      const today = s.next_at && new Date(s.next_at).toDateString() === new Date().toDateString();
      const when = s.next_at ? (today ? R.fmtTime(s.next_at) : R.fmtDate(s.next_at)) : '';
      const head = when ? 'Next: ' + when : 'Scheduled';
      const label = s.label || s.expression || (s.kind === 'wakeup' ? 'Wakeup' : 'Schedule');
      const tip = [s.expression, s.recurring ? 'recurring' : s.recurring === false ? 'once' : '', s.next_at].filter(Boolean).join(' · ');
      return `<div class="pin sched" data-schedule="${e(s.id)}" data-kind="${e(s.kind || '')}" role="status" aria-label="${e(head + ' · ' + label)}" title="${e(tip)}">` +
        `<span class="pi-ic clock" aria-hidden="true"></span><b>${e(head)}</b><span class="pt">· ${e(label)}</span></div>`;
    }).join('');
    return `<div class="pins schedpins">${pins}</div>`;
  }
  // What the agent's steer gesture does (observed): Claude Code's ctrl+enter sends every held message at once,
  // into the running turn (a running command goes on in the background); agy's alt+m at the turn's next opening.
  function steerTitle() {
    return meta.agentKind === 'claude'
      ? `${meta.agentName} sends it now, into this turn (a running command goes on in the background)`
      : `${meta.agentName} sends it at the next opening in this turn instead of after it`;
  }
  function canReread() { return ((store.header.capabilities || {}).available || []).includes('agent.reread'); }
  function canSteer() { return !meta.readOnly && ((store.header.capabilities || {}).available || []).includes('agent.steer'); }
  /** "Edit" on a held message (`agent.edit_queued`): 'on', 'draft' (the terminal's box has a draft: shown, off) or null (none). */
  function editQueuedState() {
    if (meta.readOnly) return null;
    const caps = store.header.capabilities || {};
    if ((caps.available || []).includes('agent.edit_queued')) return 'on';
    return (caps.unavailable || {})['agent.edit_queued'] === 'draft_present' ? 'draft' : null;
  }
  /** "Check session" by the capability alone (`agent.verify_session`): {on: true}, {on: false, why} (in
   *  `unavailable`: shown, off, its reason beside it and as the title) or null (not offered: the session is clear). */
  function verifyState() {
    const caps = store.header.capabilities || {};
    if ((caps.available || []).includes('agent.verify_session')) return { on: true };
    const why = (caps.unavailable || {})['agent.verify_session'];
    // No hub reaches the machine: the line above the box says so; no check is offered.
    return why && why !== 'unreachable' ? { on: false, why } : null;
  }
  /** Why "Check session" is off, in words ('' while it is on, checking, or not offered). */
  function verifyOff(st) { return st && !st.on && !(verify && verify.busy) ? reasonText(st.why) : ''; }
  /** The one line before the button (the page's and the native box's): why the button is off (seen without
   *  hovering, a touch screen has no tooltip), else what the last check said when it bound nothing. */
  function verifySaid(st) { return verifyOff(st) || (verify && verify.note) || ''; }
  /** The warning's button, and its line before it (verifySaid). */
  function verifyHtml() {
    const st = verifyState(), e = R.esc;
    if (!st) return '';
    const busy = !!(verify && verify.busy);
    const off = verifyOff(st);
    const title = busy ? `Asking ${meta.agentName} which session takes input` : st.on ? `Ask ${meta.agentName} which session takes input, and follow it here` : off;
    const said = verifySaid(st);
    const note = said ? `<span class="vnote" role="status">${e(said)}</span>` : '';
    return `${note}<button type="button" class="yx-steer yx-verify" data-act="verify-session" title="${e(title)}"${busy ? ' aria-busy="true"' : ''}${!st.on || busy ? ' disabled' : ''}>` +
      `${busy ? '<span class="yx-spin" aria-hidden="true"></span>Checking…' : 'Check session'}</button>`;
  }
  /** A check's answer in words: a not_verified reason (NotVerifiedReason), a refusal's reason. */
  function verifyWords(reason, message) { return reasonText(reason, message || "Couldn't check the session"); }
  const EDIT_DRAFT_TITLE = "The terminal's input box has a draft";
  /** The held message's Edit button: the agent's own take-back gesture, then the text into the composer. */
  function editButton(commandId, text) {
    const st = editQueuedState(), e = R.esc;
    if (!st || !text) return '';
    const title = st === 'draft' ? EDIT_DRAFT_TITLE : `Take it back from ${meta.agentName} to edit it here`;
    return `<button type="button" class="yx-steer yx-edit" data-act="edit-queued"${commandId ? ` data-target="${e(commandId)}"` : ''} data-text="${e(text)}" title="${e(title)}"${st === 'draft' ? ' disabled' : ''}><span class="ki k-edit" aria-hidden="true"></span>Edit</button>`;
  }
  /** Texts taken back (in the agent's order) into the composer, above any draft; the caret at the end. */
  function takeBackIntoComposer(texts) {
    const add = (texts || []).filter(t => t != null && t !== '').join('\n');
    if (!add) return;
    draft = draft ? add + '\n' + draft : add;
    renderComposer();
    const ta = $('#composer-input');
    if (ta) { ta.value = draft; autosize(ta); ta.focus(); ta.setSelectionRange(draft.length, draft.length); }
    else if (nativeBox()) native.focus++;
    keepDraftNow();
    renderSend();
  }
  /** A task's name: its title, else the short name of the call that launched it (the fold's own words), else its id. */
  function taskName(t) {
    if (t.title) return t.title;
    const call = t.launched_by && store.byId.get(t.launched_by);
    if (call) { const f = R.toolFacts(call, ctxFor(store)); if (f.arg || f.name || call.name) return f.arg || f.name || call.name; }
    return t.id;
  }
  /** When a running task's current run began (`started_at`, else the start of the call that launched it); null for
   *  a task that does not run (waiting on background work, finished): its time is not counted. */
  function taskSince(t) {
    if (!P.taskRuns(t)) return null;
    const call = !t.started_at && t.launched_by ? store.byId.get(t.launched_by) : null;
    return t.started_at || (call && call.started_at) || null;
  }
  /** Goes to the fold that launched a task: opened (all its rows, the live ones marked), at the top of the view;
   *  the call (`call`) lights up briefly, so the eye finds it among the fold's rows. */
  function showLaunch(key, call) {
    if (!ui.isOpen(key)) { ui.toggle(key); askWork(workLoads, list.rows); list.invalidate(key); }
    if (!revealRow(key) || !call) return;
    // A jump again starts the highlight again.
    for (const el of host.querySelectorAll('.wk-r.jumped')) { el.classList.remove('jumped'); void el.offsetWidth; }
    jumped = { id: call, at: performance.now() };
    setTimeout(schedule, JUMPED_MS);
  }
  // The call a jump went to, and when (its row's brief highlight: chat.css `.wk-r.jumped`). A row drawn
  // again meanwhile takes the highlight up where it was.
  const JUMPED_MS = 1600;
  let jumped = null;
  function markJumped() {
    if (!jumped) return;
    const t = performance.now() - jumped.at;
    if (t >= JUMPED_MS) {
      for (const el of host.querySelectorAll('.wk-r.jumped')) el.classList.remove('jumped');
      jumped = null;
      return;
    }
    for (const el of host.querySelectorAll(`.wk-r[data-target="${CSS.escape(jumped.id)}"]:not(.jumped)`)) {
      el.style.animationDelay = `${-Math.round(t)}ms`;
      el.classList.add('jumped');
    }
  }
  function stripLabel(s) {
    if (s.kind === 'plan') return s.s.finished ? `Plan, all done, ${s.s.done} of ${s.s.total}` : s.s.now ? `Plan, step ${s.s.nowIdx + 1} of ${s.s.total}` : `Plan, ${s.s.done} of ${s.s.total} done`;
    return `${s.tasks.length} task${s.tasks.length === 1 ? '' : 's'}${s.running ? `, ${s.running} running` : ''}`;
  }
  /** A task waiting on background work (03.03 §7.1): neither the spinner nor the ✓; the mark of its task notice. */
  const WAIT_MARK = '<span class="st-ic st-int st-run" style="width:13px;height:13px" aria-hidden="true"></span>';
  function stripHtml(s) {
    const e = R.esc;
    // ✓ only when every task has finished; the spinner while any runs; else (some wait on background work) their mark.
    const fin = s.kind === 'plan' ? s.s.finished : s.groups.done.length === s.tasks.length;
    const mark = fin ? '<span class="ok">✓</span>' : s.kind === 'plan' || s.running ? '<span class="yx-spin" style="width:12px;height:12px"></span>' : WAIT_MARK;
    let icon, title, detail, titleHtml = null, count = '', since = '';
    if (s.kind === 'plan') {
      icon = 'k-plan';
      const kind = s.plan.kind === 'tasks' ? 'Tasks' : 'Plan';
      if (s.s.finished) { title = kind; detail = `All done · ${s.s.done} of ${s.s.total}` + (s.s.skipped ? `, ${s.s.skipped} skipped` : ''); }
      else if (s.s.now) { title = `Step ${s.s.nowIdx + 1} of ${s.s.total}`; detail = s.s.now.active_form || s.s.now.content; }
      else { title = kind; detail = `${s.s.done} of ${s.s.total} done`; }
    } else {
      // Every task, sub-agents and background work alike: "34 tasks · 1 running", how many run while any
      // does (the spinner alone read as all of them); then the first running one's name and how long it
      // has run, else the tasks' names in the order the card lists them.
      icon = 'k-execute';
      titleHtml = `${s.tasks.length} task${s.tasks.length === 1 ? '' : 's'}`;
      if (s.running) count = `<span class="rn">· ${s.running} running</span>`;
      // One task: its last event too (a monitor's `last_event`).
      const one = s.tasks.length === 1 ? s.tasks[0] : null;
      detail = s.first ? taskName(s.first) + (one && one.last_event ? ' · ' + one.last_event : '')
        : one && one.last_event ? `${taskName(one)} · ${one.last_event}` : s.list.map(x => taskName(x.task)).join(' · ');
      if (s.since) since = `<span class="el" data-elapsed="${e(s.since)}" data-fmt="clock"></span>`;
    }
    // Dismiss Completed / Dismiss All in place of the spacer (it takes the room the spacer took).
    const dis = dismissHtml(s);
    return `<div class="tb${s.kind === 'work' ? ' work' : ''}${fin ? ' fin' : ''}${dis ? ' can-dismiss' : ''}" data-strip="${e(s.key)}" data-act="strip" data-target="${e(s.key)}" role="button" tabindex="0" aria-expanded="false">${mark}<span class="ki ${icon}" style="width:13px;height:13px"></span><b>${titleHtml || e(title)}</b>${count}<span class="dt">${e(detail)}</span>${since}${dis || '<span class="sp"></span>'}${stripButton(s, false)}</div>`;
  }
  /** A task strip's finished tasks dismissed at once (the others stay; `dismiss-tasks`): "Dismiss All" when every
   *  one has finished, else "Dismiss Completed"; nothing while none has. On the collapsed row and on the open
   *  card's head. A narrow dock draws it as ✕ (chat.css), its label kept for screen readers. */
  function dismissHtml(s) {
    const done = s.kind === 'plan' ? 0 : s.groups.done.length;
    if (!done) return '';
    const label = done === s.tasks.length ? 'Dismiss All' : 'Dismiss Completed';
    return `<a class="lnk sa-all" data-act="dismiss-tasks" data-target="${R.esc(s.key)}" role="button" tabindex="0" title="${label}"><span class="sa-all-t">${label}</span></a>`;
  }
  /** The strip's own expand / collapse control (a round button on the phone, 44 pt to hit; the Mac's
   *  small disclosure with a larger hit area). */
  function stripButton(s, open) {
    const what = s.kind === 'plan' ? (s.plan && s.plan.kind === 'tasks' ? 'tasks' : 'plan') : 'work';
    return `<button class="x strip-x" type="button" data-act="strip" data-target="${R.esc(s.key || 'plan')}" aria-expanded="${open}" aria-label="${open ? 'Hide' : 'Show'} ${what}"><i aria-hidden="true">${open ? '▾' : '▴'}</i></button>`;
  }
  function cardHtml(s) {
    const e = R.esc;
    if (s.kind === 'plan') {
      const pct = s.s.total ? Math.round(s.s.done / s.s.total * 100) : 0;
      const upd = s.plan.updated_at ? `Updated ${R.fmtTime(s.plan.updated_at)}` : '';
      // The agent's note on its plan (`explanation`) above the steps.
      return `<div class="yx-card dockc" data-strip="plan" role="group" aria-label="Plan"><div class="yx-kicker" data-act="strip" data-target="plan" role="button" tabindex="0" aria-expanded="true"><span class="ki k-plan" style="width:13px;height:13px"></span><b>${s.plan.kind === 'tasks' ? 'Tasks' : 'Plan'}</b> · ${s.s.done} of ${s.s.total} done<span class="yx-meter"><i style="width:${pct}%"></i></span><span class="sp"></span><span class="note">${e(upd)}</span>${stripButton(s, true)}</div>${R.planNote(s.plan.explanation)}${R.stepList(s.plan.entries)}</div>`;
    }
    // `depth`: how far beneath a listed parent it is drawn (indented, chat.css `.sarow.sa-sub`).
    const row = (t, depth) => {
      const g = P.taskGroup(t);
      const mark = g === 'running' ? '<span class="yx-spin" style="width:10px;height:10px"></span>' : g === 'waiting' ? WAIT_MARK
        : `<span class="st-ic ${t.state === 'completed' ? 'st-ok' : t.state === 'failed' ? 'st-fail' : t.state === 'ended' ? 'st-int st-end' : 'st-int'}" style="width:13px;height:13px" aria-hidden="true"></span>`;
      // Under the title: its kind (`Task.kind`), then what it does now, else a monitor's last event (`last_event`),
      // else its state (finished) or type. Waiting on background work: that state, ahead of what it did last.
      const kind = P.taskKind(t);
      const sub = [g === 'waiting' ? P.taskWord(t) : t.progress && t.progress.current ? 'now: ' + t.progress.current : t.last_event || (g === 'done' ? P.taskWord(t) : t.agent && t.agent.agent_type), t.model].filter(Boolean).join(' · ');
      const name = taskName(t);
      // How long a running one has run (it ticks: tickElapsed), how long a finished one ran (`duration_ms`; none
      // recorded, none said).
      const facts = [t.progress && t.progress.tool_calls != null ? t.progress.tool_calls + ' tools' : null, t.progress && t.progress.tokens ? R.fmtTokens(t.progress.tokens) : null, t.duration_ms != null && g === 'done' ? P.fmtDur(t.duration_ms) : null].filter(Boolean).join(' · ');
      const since = taskSince(t);
      const clock = since ? `${facts ? ' · ' : ''}<span data-elapsed="${e(since)}" data-fmt="dur"></span>` : '';
      const openable = !!t.child_conversation;
      // A finished task can be dismissed (that end leaves the strip for this conversation: P.taskKey).
      const x = g === 'done' ? `<span class="sa-x" data-act="dismiss-task" data-target="${e(P.taskKey(t))}" role="button" tabindex="0" aria-label="Dismiss ${e(name)}">✕</span>` : '';
      // Its output file (`output`, a background command's): read on demand into the viewer.
      const out = t.output ? `<a class="lnk sa-out" data-act="viewer" data-target="task:${e(t.id)}:out" role="button" tabindex="0" aria-label="Output of ${e(name)}">Output</a>` : '';
      // The call that launched it, where the transcript has it: ↑ goes there.
      const j = s.jump && s.jump[t.id];
      const go = j ? `<span class="sa-go" data-act="jump-task" data-target="${e(j.target)}" data-call="${e(j.call)}" role="button" tabindex="0" title="Show in the conversation" aria-label="Show ${e(name)} in the conversation"><i aria-hidden="true">↑</i></span>` : '';
      const acts = out || go || x ? `<span class="sa-acts">${out}${go}${x}</span>` : '';
      const subHtml = `<span class="sa-kind">${e(kind)}</span>${sub ? ' · ' + e(sub) : ''}`;
      return `<div class="sarow${depth ? ' sa-sub' : ''}" data-task="${e(t.id)}"${depth ? ` style="--nest:${depth}"` : ''}${openable ? ` data-act="open-child" data-target="${e(t.child_conversation)}" data-title="${e(t.title || kind)}" role="button" tabindex="0"` : ''}>${mark}<span><b>${e(name)}</b><small title="${e(kind + (sub ? ' · ' + sub : ''))}">${subHtml}</small></span><span class="meta2">${e(facts)}${clock}</span>${acts}</div>`;
    };
    // The running ones first, then those waiting on background work, then the finished ones; each group in the
    // source's order, a task beneath its listed parent (projection.js taskList).
    const rows = s.list.map(x => row(x.task, x.depth)).join('');
    return `<div class="yx-card dockc" data-strip="${e(s.key)}" role="group" aria-label="${e(stripLabel(s))}"><div class="yx-kicker" data-act="strip" data-target="${e(s.key)}" role="button" tabindex="0" aria-expanded="true"><span class="ki k-execute" style="width:13px;height:13px"></span><b>Work</b> · ${s.tasks.length}${s.running ? ' · ' + s.running + ' running' : ''}<span class="sp"></span>${dismissHtml(s)}${stripButton(s, true)}</div><div class="sa-list">${rows}</div></div>`;
  }
  function bannerHtml(b) {
    const e = R.esc;
    if (b.kind === 'limit') {
      const l = b.limit;
      // The countdown to the time it ends, and whether the agent goes on by itself then; or the state in words, the
      // source's message on hover (render.js limitWords). A countdown whose end changes the words draws the banner
      // again then (`data-redraw`: tickElapsed); words drawn once a time had passed, when the device's clock goes back
      // before it (`data-passed`).
      const w = R.limitWords(l, Date.now()), until = w.until;
      // The window by the name the host gives it (the header's `window_names`: the usage meter's rule), else as it is.
      const win = l.window ? ((store.header.window_names || {})[l.window] || l.window) : null;
      // A narrow dock cuts the end first: the clock time goes before the countdown and the words.
      const when = until ? `${w.lead} in <span class="cd" data-until="${e(until)}"${w.changes ? ' data-redraw' : ''}></span>${w.note ? ' · ' + w.note : ''} · ${e(R.fmtTime(until))}`
        : e((w.lead ? [w.lead, w.note] : [l.message, w.note]).filter(Boolean).join(' · '));
      return `<div class="tb bad lim" role="status"${(until || w.lead) && l.message ? ` title="${e(l.message)}"` : ''}><b>${e(win ? win + ' limit' : 'Usage limit')}</b><span class="dt"${w.passed ? ` data-passed="${e(w.passed)}"` : ''}>${when}</span><span class="sp"></span></div>`;
    }
    if (b.kind === 'retry') {
      const r = b.retry;
      return `<div class="tb warn" role="status"><span class="yx-spin" style="width:12px;height:12px"></span><b>${e(r.reason ? R.firstLine(r.reason).slice(0, 60) : 'Retrying')}</b><span class="dt">${r.next_at ? `· retrying in <span data-until="${e(r.next_at)}"></span>` : '· retrying'}${r.attempt != null ? ` · ${r.attempt}${r.max_attempts ? ' of ' + r.max_attempts : ''}` : ''}</span><span class="sp"></span></div>`;
    }
    if (b.kind === 'stale') return `<div class="tb" role="status"><span class="ki g-warn"></span><b>Status unknown</b><span class="dt">· last update ${e(R.fmtTime(b.at))}</span><span class="sp"></span></div>`;
    return '';
  }
  /** A pending request: the real card, its options exactly as the source gives them (requests.js decides what is enabled).
   *  `ln`: a launch's ask, or a conversation's request before its first message, drawn in the middle of the pane:
   *  the agent's mark and name before the kicker, its title on a line of its own, no "live" mark. A request the
   *  agent dropped (`lapsed`) has no "live" mark either: the agent no longer holds it. */
  function requestHtml(r, i, n, ln) {
    const e = R.esc;
    const c = Q.card(r, cardEnv(r));
    const who = c.requester ? ` · from ${e(c.requester)}` : '';
    const pg = n > 1 ? `<span class="pg">${i + 1} of ${n}</span>` : '';
    const live = `<span class="yx-steps" title="Read from the terminal now; not in the history">live</span>`;
    // The time left (`deadline`): on the option chosen then, when the card draws it as a control; else here.
    const onOption = !c.flat && (c.options.some(o => o.deflt) || (c.questions || []).some(q => q.options.some(o => o.deflt)));
    const due = c.deadline && !onOption ? deadlineHtml(c.deadline, null) : '';
    // A request the agent does not wait on (`blocking: false`): the quiet dot.
    const kicker = ln
      ? `<div class="yx-kicker"><span class="lc-mk" aria-hidden="true">${meta.markHtml || ''}</span>${e(meta.agentName)} · ${e(c.kicker)}${due}</div>${c.title ? `<p class="yx-title">${e(c.title)}</p>` : ''}`
      : `<div class="yx-kicker"><span class="yx-dot${c.blocking ? '' : ' idle'}"></span>${e(c.kicker)}${c.title ? ' · ' + e(c.title) : ''}${who}${c.flat || c.lapsed ? '' : ' ' + live}${due} ${pg}</div>`;
    const body = requestBody(r, c);
    const label = (ln ? meta.agentName + ' · ' : '') + c.kicker + (c.title ? ': ' + c.title : '');
    const termBtn = '<button class="yx-btn" data-act="open-terminal" data-fk="term">Open terminal</button>';
    const status = c.status ? `<div class="ronote${c.status.kind === 'sending' ? '' : ' bad'}" role="status">${c.status.kind === 'sending' ? '<span class="yx-spin" style="width:11px;height:11px"></span>' : '<span class="ki g-warn"></span>'}<span>${e(c.status.text)}</span><span class="sp"></span>${c.status.terminal ? termBtn : ''}</div>` : '';
    if (c.flat) {
      // Dashed, without answer buttons: view only, or a dialog Yahui answers only in the terminal. Its choices stay readable.
      const opts = c.read ? '' : (c.options.length ? `<div class="why">${c.options.map(o => e(o.label) + (o.scope ? ` (${e(o.scope)})` : '')).join(' · ')}</div>` : '');
      const code = c.code ? `<small class="code" title="Reason code: ${e(c.code)}">${e(c.code)}</small>` : '';
      return `<div class="yx-card ro req${ln ? ' lc-ask' : ''}" data-req="${e(r.id)}" role="group" aria-label="${e(label)}">${kicker}${body}${opts}<div class="ronote"><span class="ki g-term"></span><span class="tx">${e(c.why)}${code}</span><span class="sp"></span>${c.terminal ? termBtn : ''}</div></div>`;
    }
    let actions = '';
    if (c.questions) {
      // Every question together: the source's other options in the foot (a decline: answered alone, with
      // no answers), then the submit option's own label, enabled once every question has an answer.
      const sub = c.submit;
      const subWhy = sub.disabled ? (c.why || (c.held ? 'A new request: read it first' : c.busy ? 'Answering…' : sub.why)) : '';
      actions = `<div class="yx-actions">${c.options.filter(o => o.id !== sub.option).map(o => optButton(r, o)).join('')}<span class="grow"></span>` +
        `<button class="yx-btn primary" data-act="submit" data-target="${e(r.id)}" data-fk="submit"${sub.disabled ? ' disabled' : ''}${subWhy ? ` title="${e(subWhy)}"` : ''}>${e(sub.label)}</button></div>`;
    } else if (c.question) {
      // Questions: one choice, then Submit (↩); a choice that needs text is answered in the terminal.
      const foot = c.options.filter(o => !o.choice);
      const sub = c.submit;
      const subWhy = sub.disabled ? (c.why || (c.held ? 'A new request: read it first' : c.busy ? 'Answering…' : sub.why)) : sub.terminal ? 'Needs text: opens the terminal' : 'Submit (↩)';
      actions = `<div class="yx-actions">${foot.map(o => optButton(r, o)).join('')}<span class="grow"></span>` +
        `<button class="yx-btn primary" data-act="submit" data-target="${e(r.id)}" data-fk="submit"${sub.disabled ? ' disabled' : ''} title="${e(subWhy)}">${sub.terminal ? 'Answer in terminal' : 'Submit'} <kbd>↩</kbd></button></div>`;
    } else {
      let grew = false;
      actions = `<div class="yx-actions">` + c.options.map(o => {
        const g = !grew && (o.tone === 'danger' || o.tone === 'quiet') ? (grew = true, '<span class="grow"></span>') : '';
        return g + optButton(r, o);
      }).join('') + `</div>`;
    }
    const why = !c.status && c.why ? `<div class="ronote quiet"><span>${e(c.why)}</span><span class="sp"></span>${c.terminal ? termBtn : ''}</div>` : '';
    const cls = (r.kind === 'plan_approval' || r.kind === 'mode_exit' ? 'yx-card req planreq' : r.kind === 'question' ? 'yx-card req yq-card' : 'yx-card req') + (ln ? ' lc-ask' : '');
    return `<div class="${cls}" data-req="${e(r.id)}"${c.questions ? ' data-by="questions"' : ''} role="group" aria-label="${e(label)}">${kicker}${body}${actions}${status}${why}</div>`;
  }
  /** The time left until `deadline` (it counts down in place, chat.js tickElapsed); `then`: the option chosen at it. */
  function deadlineHtml(deadline, then) {
    const at = R.fmtTime(deadline);
    const tip = then ? `${then} at ${at} unless you answer` : `Until ${at}`;
    return `<span class="rq-due" title="${R.esc(tip)}" aria-label="${R.esc(tip)}"><span class="ki g-clock" aria-hidden="true"></span><span data-until="${R.esc(deadline)}"></span></span>`;
  }
  function optButton(r, o) {
    const e = R.esc;
    // Under the label: its description, the scope an "always" option saves to and the rule it saves (`scope`, `rule`).
    const words = [o.description, o.scope].filter(Boolean).map(e).join(' · ');
    const sub = !o.choice && o.kind !== 'cancel' ? words + (o.rule ? (words ? ' · ' : '') + `<code class="rule">${e(o.rule)}</code>` : '') : '';
    const desc = sub ? `<small>${sub}</small>` : '';
    const due = o.deflt ? deadlineHtml(r.deadline, o.label) : '';
    const cls = ['yx-btn', o.tone, o.terminal ? 'term' : '', o.busy ? 'busy' : '', desc ? 'desc' : ''].filter(Boolean).join(' ');
    return `<button class="${cls}" data-act="answer" data-target="${e(r.id)}" data-opt="${e(o.id)}" data-fk="o:${e(o.id)}"${o.disabled ? ' disabled' : ''} title="${e(o.why || '')}">${o.busy ? '<span class="yx-spin" style="width:10px;height:10px"></span>' : ''}${o.terminal ? '<span class="ki g-term" aria-hidden="true"></span>' : ''}<span class="lb">${e(o.label)}${due}</span>${desc}</button>`;
  }
  /** What the request is about, as the request carries it: command, paths, diff, plan, question and its choices. */
  function requestBody(r, c) {
    const e = R.esc, s = r.subject || {};
    const ctx = ctxFor(store);
    let h = '';
    if (s.command) h += `<div class="yx-cmd">${e(s.command)}${s.cwd ? `<span class="cwd">in ${e(ctx.displayPath(s.cwd))}${meta.machine ? ' on ' + e(meta.machine) : ''}</span>` : ''}</div>`;
    if (s.url) h += `<div class="yx-cmd">${e(s.url)}</div>`;
    if ((s.paths || []).length) h += `<div class="yx-cmd">${s.paths.map(p => e(ctx.displayPath(p))).join('<br>')}</div>`;
    // The request's text keeps its lines (a permission's reason, a blank line, its question).
    if (r.message && r.message.text && r.kind !== 'question') h += `<p class="why rq-msg">${e(r.message.text)}</p>`;
    if (s.risk) h += `<p class="why">${e(s.risk)}</p>`;
    if (s.code) h += `<div class="yx-cmd">${e(s.code)}</div>`;
    // A diff: the request's own, else the tool call it is about.
    const item = r.tool_call ? store.byId.get(r.tool_call) : null;
    const d = item && item.display;
    if (s.diff) h += R.diffPreview({ path: (s.paths || [])[0] || '', diff: s.diff }, ctx, 'req:' + r.id + ':diff', 12);
    else if (r.kind === 'permission' && d && d.type === 'diff') (d.files || []).slice(0, 3).forEach((f, k) => { h += R.diffPreview(f, ctx, 'req:' + r.id + ':diff' + k, 12); });
    // A plan: the request's own document, else the plan item it is about (Markdown).
    if (r.kind === 'plan_approval' || r.kind === 'mode_exit') {
      const body = s.plan || (d && d.type === 'plan' ? d.body : null);
      const text = body ? R.bodyText(body, ctx) : null;
      if (body && text == null && body.content) ctx.request(body.content, 'req:' + r.id + ':plan', 'whole');
      if (text != null) {
        const open = ui.isOpen('plan:' + r.id);
        const steps = (text.match(/^\s*\d+\.\s/mg) || []).length;
        const facts = ['waiting for you', steps ? `${steps} steps` : null, d && d.path ? ctx.displayPath(d.path) : null].filter(Boolean).join(' · ');
        h += `<div class="plan${open ? ' open' : ''}"><div class="hd"><span class="ki k-plan"></span><b>Plan</b><span style="color:var(--secondary)">· ${e(facts)}</span><span class="sp"></span><a class="lnk" data-act="plan" data-target="${e(r.id)}" data-fk="plan" role="button" tabindex="0" aria-expanded="${open}">${open ? 'Show less' : 'Read full plan'}</a></div>` +
          `<div class="bd assistant-markdown">${R.mdBlocks(text, mdCache).map(b => b.html).join('')}</div></div>`;
      } else if (body) h += `<div class="plan"><div class="hd"><span class="ki k-plan"></span><b>Plan</b><span class="sp"></span><span class="yx-spin" style="width:10px;height:10px"></span></div></div>`;
    }
    // The agent no longer holds the request (`lapsed`): said above its questions.
    if (c.lapsed) h += `<p class="why rq-lapsed">${e(c.lapsed)}</p>`;
    if (c.read) {
      // Not answerable here: every question to read, its header over its text and its choices as a plain list,
      // nothing that looks like a control. Past half the pane's height they scroll inside the card.
      h += '<div class="yq-all">' + c.read.map(q => `<div class="yx-q ro"><p class="legend">${q.header ? `<span class="yq-h">${e(q.header)}</span>` : ''}${e(q.text)}</p>` +
        `<ul class="yx-ro-opts" aria-label="Choices, answered in the terminal">` + q.options.map(o =>
          `<li>${e(o.label)}${o.terminal ? ' <span class="term-note">· typed in the terminal</span>' : ''}${o.description ? `<small>${e(o.description)}</small>` : ''}</li>`).join('') + `</ul></div>`).join('') + '</div>';
    } else if (c.questions) {
      // Every question together: one block each, its header over its text, its options as radio rows, or
      // as checkbox rows on a question of several choices (`multi`). Where the source types text, a question
      // that takes a typed answer ends with a text entry (the design's "Other…" row): on a question of one
      // choice it is the answer in place of an option once chosen (its mark) or typed into; on one of several
      // it is one more choice, ticked while it holds text. Elsewhere one line says a typed answer goes in the
      // terminal. One stop for Tab per question (its choice, else its first row): arrows move inside it
      // (cardKey). The entry's text is not in the HTML (renderDock fills it in), so typing leaves the dock's
      // HTML as it is and the card is drawn again only when what it shows changes.
      // The blocks scroll inside the card past half the pane's height (four questions on a phone), so the
      // kicker and the button stay on the screen.
      const id = e(r.id);
      h += '<div class="yq-all">' + c.questions.map(q => {
        const legend = `${q.header ? `<span class="yq-h">${e(q.header)}</span>` : ''}${e(q.text)}`;
        const en = q.entry, multi = q.multi ? ' multi' : '';
        // The stop: an option's id, or null for the text entry.
        const firstOn = q.options.find(o => o.on);
        const stop = firstOn ? firstOn.id : en && (en.on || !q.options.length) ? null : q.options[0].id;
        const rows = q.options.map(o =>
          `<div class="yx-choice${multi}${o.on ? ' on' : ''}${o.disabled ? ' off' : ''}" data-act="qpick" data-target="${id}" data-q="${e(q.id)}" data-opt="${e(o.id)}" data-fk="q:${e(q.id)}:${e(o.id)}" role="${q.multi ? 'checkbox' : 'radio'}" aria-checked="${o.on}"${o.disabled ? ' aria-disabled="true"' : ''} tabindex="${!o.disabled && o.id === stop ? 0 : -1}"><i></i><span>${e(o.label)}${o.deflt ? deadlineHtml(r.deadline, o.label) : ''}</span>${o.description ? `<small>${e(o.description)}</small>` : ''}</div>`).join('');
        const typed = en ? `<label class="yx-choice yq-other${multi}${en.on ? ' on' : ''}${en.disabled ? ' off' : ''}"><i data-act="qtext" data-target="${id}" data-q="${e(q.id)}" aria-hidden="true"></i>` +
            `<textarea class="yq-text" rows="1" data-target="${id}" data-q="${e(q.id)}" data-fk="t:${e(q.id)}" placeholder="Other…" aria-label="Other answer"${en.disabled ? ' disabled' : ''} tabindex="${!en.disabled && stop === null ? 0 : -1}"></textarea></label>`
          : q.typed ? `<p class="term-note yq-typed">Or type your own answer in the terminal</p>` : '';
        return `<div class="yx-q" data-q="${e(q.id)}"><fieldset role="${q.multi ? 'group' : 'radiogroup'}" aria-label="${e(q.header || q.text)}"><legend>${legend}</legend>${rows}${typed}</fieldset></div>`;
      }).join('') + '</div>';
    } else if (c.question) {
      const q = c.question;
      const sel = picks.get(r.id);
      // A choice typed on the card (`entry`), once chosen: its text entry under its row (its text filled in by renderDock).
      h += `<div class="yx-q"><fieldset><legend>${e(q.text || '')}</legend>` + c.options.filter(o => o.choice).map(o =>
        `<div class="yx-choice${sel === o.id ? ' on' : ''}${o.disabled ? ' off' : ''}" data-act="pick" data-target="${e(r.id)}" data-opt="${e(o.id)}" data-fk="o:${e(o.id)}" role="radio" aria-checked="${sel === o.id}"${o.disabled ? ' aria-disabled="true"' : ''} tabindex="${o.disabled ? -1 : 0}"${o.terminal ? ' title="Typed in the terminal: Submit opens it"' : ''}><i></i><span>${e(o.label)}${o.terminal ? ' <span class="term-note">· type it in the terminal</span>' : ''}${o.deflt ? deadlineHtml(r.deadline, o.label) : ''}</span>${o.description ? `<small>${e(o.description)}</small>` : ''}</div>` +
        (o.entry && sel === o.id ? `<div class="yq-entry"><textarea class="yq-text" rows="1" data-target="${e(r.id)}" data-opt="${e(o.id)}" data-fk="t:o:${e(o.id)}" aria-label="${e(o.label)}"${o.disabled ? ' disabled' : ''}></textarea></div>` : '')).join('') + `</fieldset></div>`;
    }
    return h;
  }

  /** Draws the dock's parts (a pin, the strips, a banner, each request's card, the queue): a part whose HTML is
   *  the same as when it was drawn keeps its nodes where they are, so a press that began on a card's choice ends
   *  on the same node and is a click. A part that changed is drawn new, whole: a node of a card is never kept for
   *  another request or other choices (a press begun on the old card answers nothing on the new one). */
  function drawDock(el, html) {
    const t = document.createElement('template');
    t.innerHTML = html;
    const next = [...t.content.childNodes], old = [...el.childNodes];
    let i = 0;
    for (const n of next) {
      const src = n.nodeType === 1 ? n.outerHTML : n.textContent;
      let k = i;
      while (k < old.length && old[k].__src !== src) k++;
      if (k < old.length) { for (; i < k; i++) old[i].remove(); i = k + 1; continue; }
      n.__src = src;
      el.insertBefore(n, old[i] || null);
    }
    for (; i < old.length; i++) old[i].remove();
  }
  /** A dock control the page changed in place (disabled while its action is on its way): its part is drawn
   *  again from the data at the next draw. */
  function dockTouched(c) {
    const p = c.closest('#dock-activity > *');
    if (p) { p.__src = null; lastDock = null; }
  }
  function renderDock(html) {
    const a = document.activeElement;
    // A card's text entry in the middle of an input method's composition: drawn again once it ends
    // (replacing the field would drop what is being composed).
    if (entryComposing && a && a.matches && a.matches('#dock-activity .yq-text')) { lastDock = null; return; }
    const keepFocus = a && a.id === 'composer-input';
    // A control of a card keeps the keyboard when the card is drawn again (same request, same control);
    // a text entry its caret, selection and scroll too.
    const card = a && a.closest && a.closest('#dock-activity .yx-card.req');
    const fk = card && a.dataset.fk ? [card.dataset.req, a.dataset.fk] : null;
    const caret = fk && a.tagName === 'TEXTAREA' ? [a.selectionStart, a.selectionEnd, a.selectionDirection, a.scrollTop] : null;
    // A strip's control (its row, its Dismiss, a row of its card) reached by keyboard keeps it too: the
    // same control, else the strip's own toggle (a dismissed task's ✕ is gone), else the composer (the
    // strip is gone). A click or a tap leaves the focus as it was (the phone's keyboard stays down).
    const st = !fk && a && a.closest && a.matches(':focus-visible') && a.closest('#dock-activity [data-strip]');
    const sf = st ? { strip: st.dataset.strip, act: a.dataset.act, target: a.dataset.target } : null;
    // The goal's ✕ reached by keyboard: the composer once the goal is gone.
    const gx = !fk && !sf && a && a.matches && a.matches('#dock-activity .goal-x:focus-visible');
    drawDock($('#dock-activity'), html);
    tickElapsed($('#dock-activity'));
    fillEntries();
    if (keepFocus) $('#composer-input').focus();
    else if (fk) {
      const c2 = $('#dock-activity .yx-card.req[data-req="' + CSS.escape(fk[0]) + '"]');
      const t = c2 && (c2.querySelector('[data-fk="' + CSS.escape(fk[1]) + '"]:not([disabled])') || [...c2.querySelectorAll('.yx-choice, button')].find(x => !x.disabled));
      if (t) t.focus(); else if (!c2) focusComposer();
      if (t && caret && t.tagName === 'TEXTAREA') { t.setSelectionRange(caret[0], caret[1], caret[2]); t.scrollTop = caret[3]; }
    } else if (sf) {
      const dock = $('#dock-activity'), k = CSS.escape(sf.strip);
      const t = (sf.act && sf.target != null && dock.querySelector(`[data-strip="${k}"] [data-act="${CSS.escape(sf.act)}"][data-target="${CSS.escape(sf.target)}"], [data-strip="${k}"][data-act="${CSS.escape(sf.act)}"][data-target="${CSS.escape(sf.target)}"]`))
        || dock.querySelector(`[data-strip="${k}"][data-act="strip"], [data-strip="${k}"] [data-act="strip"]`);
      if (t) t.focus({ preventScroll: true }); else focusComposer();
    } else if (gx) {
      const t = $('#dock-activity .goal-x');
      if (t) t.focus({ preventScroll: true }); else focusComposer();
    }
  }
  // A card's text entries (`.yq-text`): their text is this page's (ptexts, qpicks), filled in once the dock
  // is drawn; each grows with its lines up to its max-height, then scrolls.
  function entryText(ta) {
    const rid = ta.dataset.target;
    if (ta.dataset.q != null) return ((qpicks.get(rid) || {})[ta.dataset.q] || {}).text || '';
    return (ptexts.get(rid) || {})[ta.dataset.opt] || '';
  }
  function fitEntry(ta) { ta.style.height = 'auto'; ta.style.height = ta.scrollHeight + ta.offsetHeight - ta.clientHeight + 'px'; }
  // An entry kept as it was (its card not drawn again) already holds its text: not set again (its caret stays).
  function fillEntries() { for (const ta of document.querySelectorAll(':is(#dock-activity, #launch) .yq-text')) { const v = entryText(ta); if (ta.value !== v) ta.value = v; fitEntry(ta); } }
  /** What a card shows that typing can change: whether each question is answered and its entry chosen, and Submit. */
  function entryLook(r) {
    const c = Q.card(r, cardEnv(r));
    return JSON.stringify([c.submit && [c.submit.disabled, c.submit.why], (c.questions || []).map(q => [q.answered, q.entry && q.entry.on])]);
  }
  /** Takes what is typed in a text entry into this page's answer. On a question of one choice, typing makes
   *  the text its answer (`other`). The card is drawn again only when what it shows changes (the entry
   *  ticked, Submit enabled), and not while an input method composes. */
  function takeEntry(ta, composing) {
    fitEntry(ta);
    const rid = ta.dataset.target, r = liveRequest(rid);
    if (!r) return;
    const before = entryLook(r);
    if (ta.dataset.q != null) {
      const qid = ta.dataset.q, q = (r.questions || []).find(x => x.id === qid);
      const cur = (qpicks.get(rid) || {})[qid] || {};
      qpicks.set(rid, Object.assign({}, qpicks.get(rid), { [qid]: Object.assign({}, cur, { text: ta.value }, q && q.multi_select !== true ? { other: true } : {}) }));
    } else ptexts.set(rid, Object.assign({}, ptexts.get(rid), { [ta.dataset.opt]: ta.value }));
    if (!composing && entryLook(r) !== before) schedule(true);
  }
  const isEntry = t => !!(t && t.matches && t.matches(':is(#dock-activity, #launch) .yq-text'));
  document.addEventListener('input', ev => { if (isEntry(ev.target)) takeEntry(ev.target, ev.isComposing || entryComposing); });
  document.addEventListener('compositionstart', ev => { if (isEntry(ev.target)) entryComposing = true; });
  document.addEventListener('compositionend', ev => { if (!isEntry(ev.target)) return; entryComposing = false; takeEntry(ev.target, false); schedule(true); });

  // A send refused for what the terminal showed (text in its input box, a
  // menu, a screen not recognised) says so until the terminal no longer
  // shows it: once the capabilities named that reason after the refusal and
  // then stopped (the draft deleted in the terminal), the refusal is
  // dismissed. Not before they named it: the refusal comes first.
  const SCREEN_REFUSALS = new Set(['draft_present', 'menu_open', 'screen_unknown']);
  const screenRefusals = new Map();
  function settleScreenRefusals() {
    const now = composer.mode === 'send' && !composer.canSend ? composer.sendReason : null;
    const live = new Set();
    const check = (key, reason, gone) => {
      live.add(key);
      let s = screenRefusals.get(key);
      if (!s) screenRefusals.set(key, s = { seen: false, done: false });
      if (now === reason) s.seen = true;
      else if (s.seen && !s.done) { s.done = true; gone(); }
      return s.done;
    };
    if (receipt && SCREEN_REFUSALS.has(receipt.reason) && check('receipt:' + receipt.reason, receipt.reason, () => {})) receipt = null;
    for (const o of outbox) {
      const id = o.command_id || o.commandId;
      if (o.receipt === 'refused' && SCREEN_REFUSALS.has(o.reason)) check(id, o.reason, () => { post({ type: 'dismiss', commandId: id }); schedule(true); });
    }
    for (const k of [...screenRefusals.keys()]) if (!live.has(k)) screenRefusals.delete(k);
  }
  // Entries Retry was pressed on (the host replaces them; a second click posts nothing).
  const retried = new Set();
  const settledRefusal = o => { const s = screenRefusals.get(o.command_id || o.commandId); return !!(s && s.done); };

  // The outbox tray and the composer: drawn apart from the activity stack so typing never redraws them.
  // The tray holds only what waits on the agent or on the user: why Send is off, the
  // messages the agent holds (Queued, Steering), a stop, steer, edit or answer whose result is unknown,
  // unconfirmed or refused, and the messages held until sign-in. A prompt is the composer's until it is
  // delivered or refused, then a user message in the transcript (`sentNow`); a message the agent turns
  // out to hold moves here.
  function renderOutbox() {
    const e = R.esc;
    const t = $('#tray');
    settleScreenRefusals();
    // "Check session" not offered any more (the session is clear): what the last check said goes with it.
    if (verify && !verify.busy && !verifyState()) verify = null;
    const hint = sendHint(), line = hintLine(hint) && !nativeBox();
    const shown = outbox.filter(o => place(o) === 'tray' && !settledRefusal(o));
    // One line per refusal: once the outbox's "Not delivered" entry says what the receipt would, the entry
    // owns it (its Dismiss is the one), so the receipt goes rather than coming back after that Dismiss.
    if (receipt && shown.some(o => o.receipt === 'refused' && o.reason === receipt.reason)) receipt = null;
    renderStatus(hint);
    // Not the composer's send refused (a held message's Send, a stop, a steer, a Retry from the transcript):
    // said here, as before.
    const trayReceipt = receipt && receipt.tray && !(hint && hint.reason === receipt.reason);
    const confirm = anyway && !nativeBox();
    if (!shown.length && !line && !trayReceipt && !heldMsgs.length && !confirm) { t.innerHTML = ''; return; }
    const term = may('open-terminal') ? '<a class="lnk" data-act="open-terminal">Open terminal</a>' : '';
    const anywayLnk = act => `<a class="lnk" role="button" tabindex="0" data-act="${act}">Send anyway</a>`;
    let h = '';
    // Send anyway, asked: its one sentence and the two buttons, first.
    if (confirm) {
      h += `<div class="tb anyway" role="alertdialog" aria-label="Send anyway?"><span>${e(anyway.text)}</span><span class="sp"></span>` +
        `<button type="button" class="yx-btn" data-act="anyway-cancel">Cancel</button><button type="button" class="yx-btn primary" data-act="anyway-go">Send anyway</button></div>`;
    }
    // Why Send is off, in words (P0-17): a warning with the way out when the terminal is it, else a quiet line.
    // The native box draws it itself (nativeState `hint`). Another device's send with its result unknown: Unblock,
    // as on an entry of this page's own.
    if (line) {
      const unblock = hint.unblock ? `<span class="sp"></span><a class="lnk" data-act="resolve-gate" data-target="${e(hint.unblock)}" title="Takes input again. This will not resend and does not mean it succeeded.">Unblock</a>` : '';
      const force = hint.anyway ? anywayLnk('anyway') : '';
      const check = verifyHtml();
      h += hint.terminal
        ? `<div class="tb warn hint" role="status"><span class="ki g-term"></span><b>${e(hint.text)}</b><span class="sp"></span>${check}${meta.canOpenTerminal !== false ? term : ''}${force}</div>`
        : `<div class="tb hint" role="status"><span>${e(hint.text)}</span>${unblock}${check || force ? (unblock ? '' : '<span class="sp"></span>') + check + force : ''}</div>`;
    }
    if (trayReceipt) {
      h += `<div class="unkb bad" role="alert"><b>Not sent</b><span>· ${e(refusalText(receipt))}</span>${Q.helpsInTerminal(receipt.reason) ? term : ''}` +
        `${receiptAnyway() ? anywayLnk('anyway') : ''}<a class="lnk" data-act="dismiss-receipt">Dismiss</a>${R.diagnosisHtml(receipt.diagnosis, meta.agentName)}</div>`;
    }
    // "Send now" is pressed: off until the agent took it.
    const steering = outbox.some(o => o.kind === 'agent.steer' && o.receipt === 'pending' && !o.unconfirmed);
    for (const o of shown) {
      o.command_id = o.command_id || o.commandId;
      const what = o.kind === 'agent.interrupt' ? 'Stop' : o.kind === 'request.answer' ? 'Answer · ' + (answerLabels.get(o.command_id) || '')
        : o.kind === 'agent.steer' ? 'Send now' : o.kind === 'agent.edit_queued' ? 'Edit queued message' : o.kind === 'agent.verify_session' ? 'Check session' : (o.text || '');
      if (o.unconfirmed) {
        // The client stopped following the send without a final record (03.03 §9): the conversation was read
        // again and does not show it. Not a failure: the user retries it (a new command) or lets it go; never resent by itself.
        const retry = o.kind !== 'agent.edit_queued' && o.kind !== 'request.answer' && !meta.readOnly && may('retry')
          ? `<a class="lnk" data-act="retry" data-target="${e(o.command_id)}" title="Sends it again as a new message">Retry</a>` : '';
        h += `<div class="unkb" role="status" data-unconfirmed="${e(o.unconfirmed)}"><b>Couldn't confirm delivery</b><span>· ${e(R.firstLine(what).slice(0, 80))} · ${e(meta.agentName)} may not have it</span>` +
          `${retry}<a class="lnk" data-act="dismiss" data-target="${e(o.command_id)}">Dismiss</a></div>`;
      } else if (o.receipt === 'unknown' && o.typed) {
        // Typed into the agent's input box, the submit key not pressed (03.03 §7.3): the text waits there.
        h += `<div class="unkb" role="status" data-typed="1"><b>${TYPED_HEAD}</b><span>· ${e(R.firstLine(what).slice(0, 80))} · ${e(typedWords())}</span>` +
          (meta.canOpenTerminal !== false ? term : '') +
          (o.resolved || !may('resolve') ? '' : `<a class="lnk" data-act="resolve" data-target="${e(o.command_id)}" title="${e(TYPED_UNBLOCK)}">Unblock</a>`) + `</div>`;
      } else if (o.receipt === 'unknown') {
        h += `<div class="unkb" role="status"><b>Result unknown</b><span>· ${e(R.firstLine(what).slice(0, 80))} · may or may not have reached ${e(meta.agentName)}</span>` +
          (may('check') ? `<a class="lnk" data-act="check" data-target="${e(o.command_id)}">Check status</a>` : '') +
          (o.resolved || !may('resolve') ? '' : `<a class="lnk" data-act="resolve" data-target="${e(o.command_id)}" title="Takes input again. This will not resend and does not mean it succeeded.">Unblock</a>`) + `</div>`;
      } else if (o.receipt === 'refused') {
        h += `<div class="unkb bad" role="status"><b>Not delivered</b><span>· ${e(reasonText(o.reason, o.message))}</span>${Q.helpsInTerminal(o.reason) ? term : ''}<a class="lnk" data-act="dismiss" data-target="${e(o.command_id)}">Dismiss</a></div>`;
      } else if (heldWord(o) === 'steer') {
        h += `<div class="yx-queue"><div class="yx-qi" data-q="steer"><span class="state steer">Steering</span><span class="tx">${e(what)}</span><span class="state">Will be sent at the next opening</span></div></div>`;
      } else {
        // Held by the agent until its turn ends; "Send now" is the agent's own steer gesture (agent.steer).
        const btn = editButton(o.command_id, o.text) + (canSteer() ? `<button type="button" class="yx-steer" data-act="steer" data-target="${e(o.command_id)}" title="${e(steerTitle())}"${steering ? ' disabled' : ''}>Send now</button>` : '');
        h += `<div class="yx-queue"><div class="yx-qi" data-q="queued"><span class="state" title="Sent after this turn ends">Queued</span><span class="tx">${e(what)}</span>${btn}</div></div>`;
      }
    }
    // Held while signed out (never typed into the terminal): Edit and Dismiss are local; once
    // sending is possible again, "Signed in" and Send (the user's tap sends it, nothing else).
    const ready = canSendHeld();
    for (const m of heldMsgs) {
      if (m.why === 'launch') { h += launchHeldHtml(m); continue; }
      const busy = !!own && own.held === m.id;
      const force = !ready && capsAnyway() ? `<button type="button" class="yx-steer" data-act="anyway-held" data-target="${e(m.id)}"${own ? ' disabled' : ''}>Send anyway</button>` : '';
      const btns = (ready ? `<button type="button" class="yx-btn primary yx-held-send" data-act="send-held" data-target="${e(m.id)}"${own ? ' disabled' : ''} title="Send it to ${e(meta.agentName)} now">${busy ? 'Sending…' : 'Send'}</button>` : force) +
        `<button type="button" class="yx-steer yx-edit" data-act="edit-held" data-target="${e(m.id)}" title="Back into the composer"${busy ? ' disabled' : ''}><span class="ki k-edit" aria-hidden="true"></span>Edit</button>` +
        `<button type="button" class="yx-steer" data-act="dismiss-held" data-target="${e(m.id)}" title="Remove it; it is not sent"${busy ? ' disabled' : ''}>Dismiss</button>`;
      h += `<div class="yx-queue"><div class="yx-qi held" data-q="${ready ? 'signed-in' : 'held'}"><span class="state${ready ? ' ok' : ''}">${ready ? 'Signed in' : 'Held until sign-in'}</span><span class="tx">${e(m.text)}</span><span class="held-acts">${btns}</span></div></div>`;
    }
    t.innerHTML = h;
    if (confirm && anyway.focus) { anyway.focus = false; const b = t.querySelector('[data-act="anyway-go"]'); if (b) b.focus(); }
  }

  /** A message waiting for the agent to start (heldMsgs, why 'launch'): "Sends when ready" with Edit and Dismiss
   *  (local: it was never typed); then Sending…, Sent, or Result unknown with Unblock (never sent again). */
  function launchHeldHtml(m) {
    const e = R.esc;
    const st = m.state || (own && own.held === m.id ? 'sending' : 'waiting');
    const word = { waiting: 'Sends when ready', sending: 'Sending…', sent: 'Sent', unknown: 'Result unknown' }[st];
    const tip = st === 'unknown' ? ` title="${e(`May or may not have reached ${meta.agentName}`)}"` : '';
    const acts = st === 'waiting'
      ? `<button type="button" class="yx-steer yx-edit" data-act="edit-held" data-target="${e(m.id)}" title="Back into the composer"><span class="ki k-edit" aria-hidden="true"></span>Edit</button>` +
        `<button type="button" class="yx-steer" data-act="dismiss-held" data-target="${e(m.id)}" title="Remove it; it is not sent">Dismiss</button>`
      : st === 'unknown' ? `<button type="button" class="yx-steer" data-act="launch-unblock" data-target="${e(m.id)}" title="Takes input again. This will not resend and does not mean it succeeded.">Unblock</button>` : '';
    return `<div class="yx-queue"><div class="yx-qi held lc-held" data-q="${st}"><span class="state${st === 'unknown' ? ' unknown' : st === 'sent' ? ' ok' : ''}"${tip}>${word}</span><span class="tx">${e(m.text)}</span><span class="held-acts">${acts}</span></div></div>`;
  }

  // ----------------------------------------------------------------
  // Where a send is drawn: the composer's own send in the composer, a message the agent
  // holds in the tray, any other prompt as a user message in the transcript until the record shows it.

  const cid = o => o.command_id || o.commandId;
  const lastPos = () => store.items.length ? store.items[store.items.length - 1].position : null;
  const squash = s => String(s || '').split(/\s+/).filter(Boolean).join(' ');
  // The source's command text (`/name …`, `! …`): it leaves the outbox on other evidence than a user message.
  const isCommandText = t => /^\s*(!|\/[^\s/]*(\s|$))/.test(t || '');
  /** The composer's own send: its command, or before the receipt names it, a prompt entry that came after it was sent. */
  function isOwn(o) {
    if (!own) return false;
    return own.id ? cid(o) === own.id : o.kind === 'prompt.submit' && !own.snap.has(cid(o));
  }
  /** A delivered prompt the agent holds: the outbox's `queue`, or the agent's queue showing it before the outbox says so. */
  function heldWord(o) {
    if (o.kind !== 'prompt.submit' || o.receipt !== 'delivered' || o.unconfirmed) return null;
    if (HELD.has(o.queue)) return o.queue;
    const q = heldPairs().bySend.get(cid(o));
    return q ? q.delivery : null;
  }
  /** The delivery words of a held message (`live.queue[].delivery`, the outbox's `queue`). */
  const HELD = new Set(['queued', 'steer']);
  /** The agent's held messages (`live.queue`) paired with this page's sends, at most one each way. A held message
   *  that names its command pairs with that send only. One that names none is weaker evidence: it pairs by its
   *  exact text (white space run together) with the earliest send not paired yet. Candidates: delivered prompts
   *  and the composer's own; not one the record already shows without the outbox saying it is held (that one is
   *  in the transcript, and a held message with its text is another). {bySend: command id → held message,
   *  taken: ids of the held messages paired}. */
  function heldPairs() {
    const live = ((store.header.live && store.header.live.queue) || []).filter(q => HELD.has(q.delivery));
    const bySend = new Map(), taken = new Set();
    if (!live.length) return { bySend, taken };
    const sends = outbox.filter(o => o.kind === 'prompt.submit' && (o.receipt === 'delivered' || isOwn(o)) && !recordedSend(o));
    const pair = (o, q) => { bySend.set(cid(o), q); taken.add(q.id); };
    for (const q of live) {
      if (!q.command_id) continue;
      const o = sends.find(o => cid(o) === q.command_id && !bySend.has(cid(o)));
      if (o) pair(o, q);
    }
    for (const q of live) {
      if (q.command_id || taken.has(q.id)) continue;
      const t = squash(q.text && q.text.text);
      const o = t && sends.find(o => !bySend.has(cid(o)) && squash(o.text) === t);
      if (o) pair(o, q);
    }
    return { bySend, taken };
  }
  /** A delivered prompt the outbox does not say is held, whose user message the record shows after it was sent. */
  function recordedSend(o) {
    if (o.receipt !== 'delivered' || HELD.has(o.queue)) return false;
    const id = cid(o);
    if (!sentAfter.has(id)) sentAfter.set(id, isOwn(o) && own.after !== undefined ? own.after : lastPos());
    return recordOf(o.text, sentAfter.get(id), id);
  }
  function place(o) {
    // A session check refused: the warning's line says why (its entry is let go when the answer comes).
    if (o.kind === 'agent.verify_session' && o.receipt === 'refused') return null;
    const mine = isOwn(o);
    if (!mine && (letGo.has(cid(o)) || settledRefusal(o))) return null;
    const held = heldWord(o);
    if (!mine && !held && takingBack.has(cid(o))) return null;
    return P.sendPlace(o, mine, held);
  }
  /** A prompt's lines as the outbox compares them: line ends as `\n`, white space trimmed at both ends of the whole. */
  const promptLines = s => { const t = String(s || '').replace(/\r\n?/g, '\n').trim(); return t ? t.split('\n') : []; };
  /** Whether a recorded user message's text (`have`) holds the prompt `want` as whole lines, in order, among other
   *  lines: prompts the agent took together and recorded as one message (the test the outbox lets each go by). */
  function holdsLines(have, want) {
    const h = promptLines(have), w = promptLines(want);
    if (!w.length || h.length <= w.length) return false;
    for (let i = 0; i + w.length <= h.length; i++) if (w.every((l, j) => h[i + j] === l)) return true;
    return false;
  }
  /** After `after` (a position; null: the start), whether the record has a user message that shows send `id`: one with
   *  its text, one that holds its lines among others' (several sends the agent took together: that message shows each
   *  of them), or one that carries every attachment it was sent with (an attachments-only message has no text). */
  function recordOf(text, after, id) {
    const want = squash(text), ids = (sentAtts.get(id) || []).map(b => b.attachment_id);
    for (let i = store.items.length - 1; i >= 0; i--) {
      const it = store.items[i];
      if (after != null && P.cmpPos(it.position, after) <= 0) break;
      if (it.kind !== 'user_message') continue;
      const has = (it.blocks || []).filter(b => b.type === 'text').map(b => (b.body && b.body.text) || '').join('\n');
      if (want && squash(has) === want) return true;
      if (!ids.length && holdsLines(has, text)) return true;
      if (ids.length && ids.every(a => (it.blocks || []).some(b => b.attachment_id === a))) return true;
    }
    return false;
  }
  // A prompt whose text was typed into the agent's input box and whose submit key was not pressed (an `unknown`
  // outbox entry with `typed`, 03.03 §7.3): the text waits in the terminal; the gate holds until Unblock.
  const TYPED_HEAD = 'Typed, not submitted';
  const TYPED_UNBLOCK = "Takes input again. Nothing is resent; the text stays in the terminal's input box until you send or clear it there.";
  const typedWords = () => `still in ${meta.agentName}'s input box in the terminal`;
  /** Its line (the transcript's note, the composer's status line): Open terminal where this device can, and Unblock. */
  function typedNote(o, term) {
    return { bad: false, head: TYPED_HEAD, words: typedWords(),
      acts: offered([...(term ? [{ act: 'open-terminal', label: 'Open terminal' }] : []), ...(o.resolved ? [] : [{ act: 'resolve', label: 'Unblock', title: TYPED_UNBLOCK }])]) };
  }
  /** A send in the transcript, and what is known of it in a line under it. */
  function sentEntry(o) {
    const n = meta.agentName, ro = meta.readOnly, term = meta.canOpenTerminal !== false;
    const a = (act, label, title) => title ? { act, label, title } : { act, label };
    let note = null;
    if (o.unconfirmed) note = { head: "Couldn't confirm delivery", words: `${n} may not have it`, acts: [...(ro ? [] : [a('retry', 'Retry', 'Sends it again as a new message')]), a('dismiss', 'Dismiss')] };
    else if (o.receipt === 'unknown' && o.typed) note = typedNote(o, term);
    else if (o.receipt === 'unknown') note = { head: 'Result unknown', words: `may or may not have reached ${n}`, acts: [a('check', 'Check status'), ...(o.resolved ? [] : [a('resolve', 'Unblock', 'Takes input again. This will not resend and does not mean it succeeded.')])] };
    // Never typed into the terminal: Edit is local (the text and attachments back into the composer).
    else if (o.receipt === 'refused') note = { cls: 'bad', head: 'Not delivered', words: refusalText(o), details: o.diagnosis || null, agent: n,
      acts: [...(term && Q.helpsInTerminal(o.reason) ? [a('open-terminal', 'Open terminal')] : []), ...(entryAnyway(o) ? [a('anyway-entry', 'Send anyway')] : []), ...(ro ? [] : [a('edit-local', 'Edit')]), a('dismiss', 'Dismiss')] };
    // The agent worked and waits again, holds it no more and the conversation does not show it (e.g. a stop put it back into its box).
    else if (o.unseen) note = { head: 'Not in the conversation', words: `${n} doesn't show it`, acts: [...(term ? [a('open-terminal', 'Open terminal')] : []), a('dismiss', 'Dismiss')] };
    // Answered only in the agent's terminal: nothing in the chat to wait for.
    else if (o.receipt === 'delivered' && C.answeredInTerminal(o.text, cmd.list)) note = { cls: 'ok', head: 'Sent', words: `${n} answers it in its terminal`, acts: term ? [a('open-terminal', 'Open terminal')] : [] };
    if (note) note.acts = offered(note.acts);
    return { id: cid(o), text: o.text || '', state: o.unconfirmed ? 'unconfirmed' : o.receipt, note, atts: sentAtts.get(cid(o)) || null };
  }
  /** The sends drawn in the transcript now, for `project`. A delivered one whose record is drawn already is not drawn again. */
  function sentNow() {
    const out = [], drawn = new Map(), now = Date.now(), last = lastPos();
    for (const o of outbox) {
      if (place(o) !== 'transcript') continue;
      const id = cid(o);
      if (!sentAfter.has(id)) sentAfter.set(id, last);
      const s = sentEntry(o);
      if (s.state === 'delivered' && recordOf(s.text, sentAfter.get(id), id)) { sendShown(id); continue; }
      out.push(s); drawn.set(id, s);
    }
    for (const [id, h] of handoff) {
      const shown = recordOf(h.text, h.after, id);
      if (shown || now >= h.until) { handoff.delete(id); if (shown) sendShown(id); continue; }
      const s = { id, text: h.text, state: 'delivered', note: null, atts: sentAtts.get(id) || null, leftAfter: h.leftAfter };
      out.push(s); drawn.set(id, s);
    }
    sentDrawn = drawn;
    return out;
  }

  // The composer's own send follows its entry: delivered, the composer is cleared; refused, its text is
  // editable again with the reason; unknown or unconfirmed, it stays with what the user can do.
  function followOwn() {
    if (!own || !own.id) return;
    const e = outbox.find(o => cid(o) === own.id);
    if (!e) {
      if (!own.seen) return;   // the receipt came before the outbox
      // Let go here (Unblock, Dismiss): its text is the user's again, not sent again. Gone without a word
      // from here: the agent's state settled it (03.03 §9), so the record shows it.
      // (A message that waited for an agent to start is never sent again: its row goes.)
      if (letGo.has(own.id)) { if (own.held && heldMsgs.some(h => h.id === own.held && h.why === 'launch')) dropHeld(own.held); own = null; } else ownDone(true);
      return;
    }
    own.seen = true;
    if (e.receipt === 'refused') ownRefused(e.reason, e.message, e);
    else if (e.receipt === 'delivered' && !e.unconfirmed) ownDone(false);
    // A held message's row goes; the transcript says what is known of it.
    else if (own.held && (e.unconfirmed || e.receipt === 'unknown')) ownDone(false, true);
    else own.state = e.unconfirmed ? 'unconfirmed' : e.receipt === 'unknown' ? 'unknown' : 'pending';
  }
  /** Before the receipt names it: the one prompt entry that came after the send. */
  function presumedOwn() {
    const c = outbox.filter(o => o.kind === 'prompt.submit' && !own.snap.has(cid(o)));
    return c.length === 1 ? cid(c[0]) : null;
  }
  /** A delivered send gone from the outbox before its record is drawn: drawn until it is, or for HANDOFF_MS, where it
   *  was drawn then (`leftAfter`: the record's last position; rows recorded since go under it). */
  function handOff(id, text, after) {
    if (handoff.has(id) || isCommandText(text)) return;
    if (recordOf(text, after, id)) { sendShown(id); return; }
    handoff.set(id, { text, after, leftAfter: lastPos(), until: Date.now() + HANDOFF_MS });
    setTimeout(() => schedule(true), HANDOFF_MS + 50);
  }
  /** Delivered (or for a held message, out of its row): its text leaves the composer (only its text); unlocked.
   *  In the transcript from here, placed after what was recorded when it was sent; `gone`: already out of the outbox. */
  function ownDone(gone, unknown) {
    const o = own; own = null;
    if (o.id && !sentAfter.has(o.id)) sentAfter.set(o.id, o.after);
    if (gone && o.id) handOff(o.id, o.text, o.after);
    if (o.held) {
      // A message that waited for an agent to start, its result unknown: those after it are not sent by themselves.
      const ln = (dropHeld(o.held) || {}).why === 'launch';
      if (ln && unknown) returnWaiting();
      keepDraftNow(); return;
    }
    if (draft === o.text) draft = '';
    else if (o.text && draft.endsWith('\n' + o.text)) draft = draft.slice(0, -(o.text.length + 1));
    const ta = $('#composer-input'); if (ta) { ta.value = draft; autosize(ta); }
    keepDraftNow();
  }
  /** Refused: the text is editable again, the reason said; the outbox's entry for it is let go (one line, not two).
   *  `x`: the refusal's fields (whether it may be sent anyway, `overridable`; its `diagnosis`). */
  function ownRefused(reason, message, x) {
    const o = own; own = null;
    // A message that waited for the agent to start: it and those after it back into the composer, the reason there.
    const ln = o.held ? heldMsgs.find(h => h.id === o.held && h.why === 'launch') : null;
    receipt = refused(reason, message, x, { tray: !!o.held && !ln, held: o.held && !ln ? o.held : null });
    if (o.id) { letGo.add(o.id); post({ type: 'dismiss', commandId: o.id }); }
    if (ln) { heldMsgs = heldMsgs.filter(h => h !== ln); returnWaiting(ln); }
  }
  /** The composer read-only while its own send is on its way or its result is not known; Send in step. */
  function renderLock() {
    const ta = $('#composer-input');
    if (ta) { ta.readOnly = locked(); $('#composer').classList.toggle('locked', locked()); }
    renderSend();
  }
  // The composer's status line, above the text inside the composer: its own send's result unknown or
  // unconfirmed, or why the last send was not sent. Made when first needed. `statusLine` says what it
  // holds (the web composer's line and the native box's): {bad, head, words, acts: [{act, label, title?}]}.
  function statusLine(hint) {
    const s = statusLineOf(hint);
    if (s) s.acts = offered(s.acts);
    return s;
  }
  function statusLineOf(hint) {
    const n = meta.agentName, a = (act, label, title) => (title ? { act, label, title } : { act, label });
    const ent = own && own.id ? outbox.find(o => cid(o) === own.id) : null;
    if (locked() && own.state === 'unknown' && ent && ent.typed) return typedNote(ent, meta.canOpenTerminal !== false);
    if (locked() && own.state === 'unknown') {
      return { bad: false, head: 'Result unknown', words: `may or may not have reached ${n}`,
        acts: [a('check', 'Check status'), ...(ent && ent.resolved ? [] : [a('resolve', 'Unblock', 'Takes input again. This will not resend and does not mean it succeeded.')])] };
    }
    if (locked() && own.state === 'unconfirmed') {
      return { bad: false, head: "Couldn't confirm delivery", words: `${n} may not have it`,
        acts: [...(meta.readOnly ? [] : [a('retry', 'Retry', 'Sends it again as a new message')]), a('dismiss', 'Dismiss')] };
    }
    // The hint in the tray already says what the receipt would.
    if (receipt && !receipt.tray && !(hint && hint.reason === receipt.reason)) {
      return Object.assign({ bad: true, head: 'Not sent', words: refusalText(receipt),
        acts: [...(Q.helpsInTerminal(receipt.reason) && meta.canOpenTerminal !== false ? [a('open-terminal', 'Open terminal')] : []),
          ...(receiptAnyway() ? [a('anyway', 'Send anyway')] : []), a('dismiss-receipt', 'Dismiss')] },
        receipt.diagnosis ? { details: receipt.diagnosis } : {});
    }
    return null;
  }
  function renderStatus(hint) {
    if (nativeBox()) { syncNative(); return; }
    const box = $('#composer');
    if (!box || !box.querySelector('textarea')) return;
    const e = R.esc;
    const lnk = x => `<a class="lnk" role="button" tabindex="0" data-act="${x.act}"${own && own.id ? ` data-target="${e(own.id)}"` : ''}${x.title ? ` title="${e(x.title)}"` : ''}>${x.label}</a>`;
    const s = statusLine(hint), bad = !!(s && s.bad);
    const h = s ? `<b>${s.head}</b><span>· ${e(s.words)}</span>` + s.acts.map(lnk).join('') + R.diagnosisHtml(s.details, meta.agentName) : '';
    let st = box.querySelector('#composer-st');
    if (!h) { if (st && !st.hidden) { st.hidden = true; st.innerHTML = ''; st.dataset.h = ''; } return; }
    if (!st) { st = document.createElement('div'); st.id = 'composer-st'; box.insertBefore(st, box.firstChild); }
    st.className = 'unkb mc-st' + (bad ? ' bad' : '');
    st.setAttribute('role', bad ? 'alert' : 'status');
    st.hidden = false;
    if (st.dataset.h !== h) { st.innerHTML = h; st.dataset.h = h; }
  }

  function renderComposer() {
    if (nativeBox()) { renderNative(); return; }
    const c = composer, e = R.esc;
    const box = $('#composer');
    box.hidden = false;
    box.className = 'mc' + (c.mode === 'readonly' ? ' ro' : '');
    const model = ctxFor(store).setting('model'), effort = ctxFor(store).setting('effort');
    if (c.mode === 'readonly') {
      hideTip(); closeCtxPop();
      box.innerHTML = `<span class="ki g-lock" aria-hidden="true"></span><span class="ph" id="composer-reason">${e(c.reason)}</span>`;
      box.setAttribute('aria-label', c.reason);
      return;
    }
    if (!box.querySelector('textarea')) {
      // "+" (01.07): shown only when the conversation takes attachments (the host's policy).
      box.innerHTML = `<div class="mc-att" id="composer-att" role="list" aria-label="Attachments" hidden></div>` +
        `<textarea id="composer-input" rows="1" aria-label="Message"></textarea>` +
        `<span class="mc-ctl"><button class="mc-add" id="composer-add" type="button" aria-label="Attach files" title="Attach Files…" hidden></button>` +
        `<span class="mc-links" hidden></span><span class="chips-c"></span><button type="button" class="mc-ctx" hidden></button>` +
        `<button class="snd send" id="composer-send" type="button" aria-label="Send"></button></span>`;
      const ta = box.querySelector('textarea');
      ta.value = draft;
      ta.addEventListener('compositionstart', () => { promptHistoryComposing = true; });
      ta.addEventListener('compositionend', () => { promptHistoryComposing = false; });
      ta.addEventListener('input', () => { promptHistory = null; draft = ta.value; sizeAfterInput(ta); saveDraft(); cmd.sel = 0; cmd.chipMenu = null; renderMenu(); renderSend(); });
      ta.addEventListener('keydown', ev => {
        if (menuKey(ev)) return;
        if (ev.key === 'Escape' && atts.queued) { ev.preventDefault(); atts.queued = false; renderAtts(); renderSend(); announce('Send cancelled'); return; }
        if (historyKey(ev, ta)) return;
        if (ev.key === 'Enter' && !ev.shiftKey && !imeKey(ev)) { ev.preventDefault(); send(); }
      });
      // Files or image data pasted (⌘V): attachments, not text.
      ta.addEventListener('paste', ev => {
        const files = [...((ev.clipboardData && ev.clipboardData.files) || [])];
        if (!files.length || !atts.policy || locked()) return;
        ev.preventDefault();
        attachFiles(files);
      });
      box.querySelector('#composer-add').addEventListener('click', ev => addClick(ev.currentTarget));
      // The links chip: a mouse over it opens its popover; leaving it closes the popover after a delay.
      const lk = box.querySelector('.mc-links');
      lk.addEventListener('pointerover', ev => { const c = ev.pointerType === 'mouse' && ev.target.closest('.lk-sum'); if (c) openLinksPop(c, false); });
      lk.addEventListener('pointerout', ev => {
        const c = ev.pointerType === 'mouse' && ev.target.closest('.lk-sum');
        if (c && !(ev.relatedTarget && c.contains(ev.relatedTarget))) closeLinksSoon();
      });
      box.querySelector('#composer-att').addEventListener('click', ev => {
        const x = ev.target.closest('[data-att-x]'), r = ev.target.closest('[data-att-retry]');
        if (locked()) return;   // they go with the message on its way
        if (x) post({ type: 'attachRemove', id: x.dataset.attX });
        else if (r) post({ type: 'attachRetry', id: r.dataset.attRetry });
      });
      // mousedown: a patch may draw the chips again between press and release.
      box.querySelector('.chips-c').addEventListener('mousedown', ev => {
        const b = ev.target.closest('[data-chip]');
        if (b && !b.disabled) { ev.preventDefault(); chipClick(b.dataset.chip); }
      });
      box.querySelector('#composer-send').addEventListener('click', () => (sendIsStop() ? stop() : send()));
      watchTip(box.querySelector('#composer-send'));
      watchCtxRing(box.querySelector('.mc-ctx'));
      autosize(ta);
      watchComposerWidths(box);
    }
    const ta = box.querySelector('textarea');
    const { asking, moved } = composerGates();
    ta.disabled = c.mode === 'disabled' || asking;
    // Its own send on its way or its result not known: the text stays, read-only.
    ta.readOnly = locked(); box.classList.toggle('locked', locked());
    ta.placeholder = placeholderText(asking, moved, true);
    box.classList.toggle('moved', moved);
    // (A launch has no conversation to list commands for: asked once it is handed over.)
    if (c.mode === 'send' && !cmd.asked && !launch) { cmd.asked = true; post({ type: 'commands' }); }
    // The attachment policy follows the capabilities (an unbound terminal, a sub-agent: none).
    const ck = JSON.stringify(store.header.capabilities || null) + c.mode;
    if (ck !== atts.capsKey) { atts.capsKey = ck; post({ type: 'attachPolicy' }); }
    renderAtts();
    box.classList.toggle('asking', asking);
    if (ta.value !== draft && document.activeElement !== ta) { ta.value = draft; autosize(ta); }
    const chips = chipsHtml(model, effort), cc = box.querySelector('.chips-c');
    if (cc.dataset.html !== chips) { cc.innerHTML = chips; cc.dataset.html = chips; }
    renderLinks(box.querySelector('.mc-links'));
    renderMenu();
    const cr = ctxRing();
    const ring = box.querySelector('.mc-ctx');
    renderOutbox();
    if (cr) {
      ring.hidden = false; ring.style.setProperty('--p', cr.percent + '%');
      ring.setAttribute('aria-label', cr.label);
      setTip(ring, cr.label);
    } else { ring.hidden = true; ring.removeAttribute('aria-label'); setTip(ring, ''); }
    // The agent's breakdown (`breakdown`): the ring opens it; without one it is not offered.
    const bd = cr && cr.breakdown;
    if (bd) { ring.setAttribute('aria-haspopup', 'dialog'); ring.setAttribute('aria-expanded', String(!!ctxPop.el)); }
    else { ring.removeAttribute('aria-haspopup'); ring.removeAttribute('aria-expanded'); ring.removeAttribute('aria-controls'); }
    if (ctxPop.el) { if (bd && ctxPop.ring === ring) renderCtxPop(); else closeCtxPop(); }
    renderSend();
    autosize(ta, true);   // the classes were reset with className above; the chips' width may have changed
  }
  /** A dialog open (the capabilities this page holds, or the composer state: answer it, not a message), and a
   *  session the chat no longer follows (the reason is the placeholder). */
  function composerGates() {
    const c = composer;
    const capsWhy = ((store.header.capabilities || {}).unavailable || {})['prompt.submit'];
    return {
      asking: c.mode === 'send' && (capsWhy === 'request_pending' || (!c.canSend && c.sendReason === 'request_pending')),
      moved: c.mode === 'send' && !c.canSend && (c.sendReason === 'session_moved' || c.sendReason === 'session_unclear' || c.sendReason === 'session_unverified'),
    };
  }
  /** Why Send is off now, as `prompt.submit`'s capability reason in words (requests.js composerHint), or null.
   *  Not while something else here says it: its own send on its way or unknown (the composer's spinner and
   *  status), a launch (its card), a message held until sign-in (its row); for the terminal's write gate
   *  (`input_busy`, `outcome_unknown`), a write of this page's own on its way or unknown (its entry, with Unblock).
   *  Whose write holds the gate: `gate_command` says it; a source that does not name it, whether this page has one.
   *  Another device's with its result unknown: `unblock`, that command, which the line offers to let go (03.03 §7.3).
   *  Send on: why the button is not Stop (stopHint). */
  function sendHint() {
    const c = composer;
    if (c.mode !== 'send' || locked() || launch || holdsForSignIn()) return null;
    if (c.canSend) return stopHint();
    const gated = c.sendReason === 'input_busy' || c.sendReason === 'outcome_unknown';
    const g = gated ? gateCommand() : null;
    if (gated && (g ? ownGate(g) : ownWrite())) return null;
    // This page's change of the model or the effort on its way holds the terminal (the page does not know its
    // command's id): the line says that change, not a message on its way.
    if (c.sendReason === 'input_busy' && cmd.busy) return { reason: c.sendReason, text: C.settingBusyWords(cmd.busy.category), terminal: false };
    const h = Q.composerHint(c.sendReason, meta.agentName);
    if (h && g && c.sendReason === 'outcome_unknown' && !meta.readOnly) h.unblock = g;
    // The capabilities let it be sent anyway (`overridable` lists prompt.submit): the line offers it.
    if (h && capsAnyway()) h.anyway = true;
    return h;
  }
  /** While the main session works and the capabilities give `agent.interrupt` a reason (it is not in `available`),
   *  that reason in words on the same line: the button is Send, and this says why it is not Stop. The activity
   *  only decides whether it is said; the button goes by the capability alone (sendIsStop). */
  function stopHint() {
    const why = ((store.header.capabilities || {}).unavailable || {})['agent.interrupt'];
    return why && agentWorks() ? Q.composerHint(why, meta.agentName) : null;
  }
  /** `capabilities.overridable` lists `prompt.submit`: while Send is off, a message may still be sent anyway
   *  (03.03 §7.3, §9). Never on a device that may only view (the source lists none for it either). */
  function capsAnyway() {
    const o = (store.header.capabilities || {}).overridable;
    return !meta.readOnly && Array.isArray(o) && o.includes('prompt.submit');
  }
  /** The composer's refusal may be sent anyway: its `overridable`, on a device that may write, while the machine
   *  can be reached. */
  function receiptAnyway() { return !!(receipt && receipt.overridable && !meta.readOnly && composer.mode === 'send') && !unreachable(); }
  /** A refused message in the transcript that may be sent anyway (its refusal's `overridable`), while the machine
   *  can be reached. */
  function entryAnyway(o) { return o.kind === 'prompt.submit' && o.overridable === true && !meta.readOnly && cid(o) !== anywayEntry && !unreachable(); }
  /** No hub reaches the machine: the client holds every intent off for `unreachable` (03.03 §8 "Unreachable"). */
  function unreachable() { return Object.values((store.header.capabilities || {}).unavailable || {}).includes('unreachable'); }
  /** What a note or the tray offers that needs the machine (a command to the source, its terminal): not offered while
   *  no hub reaches it. What is the page's own stays (Dismiss, Edit of a message never typed). */
  function may(act) { return !(['retry', 'check', 'resolve', 'resolve-gate', 'open-terminal'].includes(act) && unreachable()); }
  function offered(acts) { return acts.filter(a => may(a.act)); }
  /** A refusal as the page keeps it: its word and message, whether it may be sent anyway and its diagnosis. */
  function refused(reason, message, x, extra) {
    return Object.assign({ reason, message, overridable: !!(x && x.overridable === true), diagnosis: (x && x.diagnosis) || null }, extra || {});
  }
  /** A refusal in one sentence: with the agent's version (`diagnosis.agent_version`), that it isn't supported yet. */
  function refusalText(x) { return Q.refusalWords(x, meta.agentName); }

  /** Send anyway pressed (`kind`, see `anyway`): asks once before anything is sent. The composer's text (or the
   *  launch's) must not be empty: else it says so and the composer takes the keyboard. */
  function askAnyway(kind, target) {
    if (meta.readOnly || composer.mode === 'readonly') return;
    let reason = null;
    if (kind === 'entry') {
      const o = outbox.find(x => cid(x) === target);
      if (!o || !entryAnyway(o) || o.receipt !== 'refused') return;
      reason = o.reason;
    } else if (kind === 'held') {
      const m = heldMsgs.find(h => h.id === target && !h.state);
      if (!m || own) return;
      reason = composer.sendReason;
    } else if (kind === 'launch') {
      const v = launch && Q.launchView(launch, meta.agentName);
      const r = receipt && receipt.overridable ? receipt : null;
      if (!(v && v.anyway) && !r) return;
      if (heldMsgs.some(h => h.why === 'launch' && (h.state === 'sending' || h.state === 'unknown'))) return;
      reason = r ? r.reason : launch.reason;
    } else {
      if (own) return;
      reason = receipt && receipt.overridable ? receipt.reason : composer.sendReason;
    }
    if ((kind === 'composer' || kind === 'launch') && !draft.trim() && !(kind === 'composer' && atts.chips.length)) {
      announce(reasonText('empty_text')); focusComposer(); return;
    }
    anyway = { kind, target: target || null, reason, text: Q.anywayWords(reason, meta.agentName), focus: true };
    renderOutbox();
  }
  /** The confirmation answered: sent anyway, or not. */
  function answerAnyway(go) {
    const a = anyway;
    anyway = null;
    if (!a) return;
    if (go) {
      if (a.kind === 'entry') { anywayEntry = a.target; post({ type: 'sendAnyway', commandId: a.target }); schedule(true); }
      else if (a.kind === 'held') sendHeld(a.target, true);
      else if (a.kind === 'launch' && launch) sendLaunchAnyway();
      else send(true);
    }
    renderOutbox(); renderComposer();
    if (!go) focusComposer();
  }
  /** The command holding the terminal's write gate, whichever device sent it (`capabilities.gate_command`), or null. */
  function gateCommand() {
    const g = (store.header.capabilities || {}).gate_command;
    return typeof g === 'string' && g ? g : null;
  }
  /** The gate's command is this page's: its own send (also before its id is known), an entry of its outbox, a held
   *  message's, its answer on its way (its card's pending line says it; also before its id is known), or the one
   *  it just let go or whose answer just ended (gateLetGo). */
  function ownGate(g) {
    const f = answerOnItsWay();
    return (!!own && (!own.id || own.id === g)) || gateLetGo === g || outbox.some(o => cid(o) === g)
      || heldMsgs.some(h => h.commandId === g || (h.state === 'sending' && !h.commandId))
      || (!!f && (!f.commandId || f.commandId === g));
  }
  /** This page's answer to a request, sent and not delivered yet (requests.js `reduce`), or null. */
  function answerOnItsWay() { const f = answerState.inflight; return f && !f.delivered ? f : null; }
  /** The hint drawn as a line above the box (the tray's, the native box's): not a dialog's, which the
   *  placeholder and the card say. */
  function hintLine(h) { return h && h.reason !== 'request_pending' ? h : null; }
  /** A write of this page's own to the terminal on its way or with its result unknown (or just unblocked). */
  function ownWrite() {
    return !!own || unblocked || !!answerOnItsWay() || heldMsgs.some(h => h.state === 'sending' || h.state === 'unknown')
      || outbox.some(o => !o.unconfirmed && (o.receipt === 'pending' || (o.receipt === 'unknown' && !o.resolved)));
  }
  /** The message box's placeholder; `keys`: with the key into the card (a box in the page). */
  function placeholderText(asking, moved, keys) {
    const c = composer;
    return c.mode === 'disabled' ? c.reason : asking ? reasonText('request_pending') + (keys ? ' · ⌥⌘↓' : '') : moved ? reasonText(c.sendReason)
      : holdsForSignIn() ? `Message ${meta.agentName} · held until you sign in` : (c.placeholder || 'Message ' + meta.agentName);
  }
  /** The context ring: {percent, label, breakdown} once the window is known, else null. A window the source
   *  derived (`window_estimated`), not reported: approximate, "~". `breakdown`: the agent's report opens from it. */
  function ctxRing() {
    const ci = store.header.info && store.header.info.context;
    if (!(ci && ci.used_tokens && ci.window_tokens)) return null;
    const p = Math.round(ci.used_tokens / ci.window_tokens * 100), est = ci.window_estimated ? '~' : '';
    return { percent: p, label: `Context ${R.fmtTokens(ci.used_tokens)} / ${est}${R.fmtTokens(ci.window_tokens)} · ${est}${p}%${est ? ' · window estimated' : ''}`,
      breakdown: !!(ci.breakdown && ci.breakdown.content) };
  }
  /** The native composer (meta.nativeComposer): the page's composer is not drawn; everything it follows still runs. */
  function renderNative() {
    const c = composer, box = $('#composer');
    // The web composer's controls (and their listeners) go once.
    if (box.firstChild || !box.hidden) { hideTip(); box.innerHTML = ''; box.hidden = true; box.className = 'mc'; box.removeAttribute('aria-label'); }
    // (A launch has no conversation to list commands for: asked once it is handed over.)
    if (c.mode === 'send' && !cmd.asked && !launch) { cmd.asked = true; post({ type: 'commands' }); }
    const ck = JSON.stringify(store.header.capabilities || null) + c.mode;
    if (ck !== atts.capsKey) { atts.capsKey = ck; post({ type: 'attachPolicy' }); }
    renderMenu();
    renderOutbox();
    // The box's context popover: closed once there is no reading; a new report read while it is open.
    if (ctxNative.open) {
      const bd = ctxNow().breakdown;
      if (c.mode === 'readonly' || !ctxRing()) closeNativeCtx();
      else if (bd && bd.content) readBreakdown(bd, false);
    }
    syncNative();
  }
  /** What the native box draws: the same rules as the web composer's, as data. */
  function nativeState() {
    const c = composer, g = composerGates(), s = sendState(), ctx = ctxFor(store), cr = ctxRing();
    if (draft !== native.seen) { native.seen = draft; native.rev++; }
    const hint = sendHint(), line = hintLine(hint);
    // "Check session" as the warning draws it (verifyHtml): offered while the capability lists it, off with its
    // reason as the hint's note while it is in `unavailable` or a check runs.
    const vs = verifyState(), vbusy = !!(verify && verify.busy);
    return {
      mode: c.mode, reason: c.mode === 'send' ? '' : (c.reason || ''), agent: meta.agentName || '',
      text: draft, textRev: native.rev, focusRev: native.focus,
      placeholder: placeholderText(g.asking, g.moved, false),
      editable: c.mode === 'send' && !g.asking, locked: locked(), asking: g.asking, moved: g.moved,
      send: { kind: s.kind, busy: s.busy, halting: s.halting, uploading: s.uploading, progress: s.progress, enabled: !s.disabled, label: s.label, why: s.off },
      status: c.mode === 'send' ? statusLine(hint) : null,
      // Why Send is off, the tray's line in the page (renderOutbox): `terminal`, the terminal is the way out;
      // Unblock for another device's send whose result is unknown (`resolve-gate`).
      hint: line ? { text: line.text, terminal: line.terminal,
        note: verifySaid(vs) || null,
        acts: [...(vs ? [{ act: 'verify-session', label: vbusy ? 'Checking…' : 'Check session', enabled: vs.on && !vbusy }] : []),
          ...(line.terminal && meta.canOpenTerminal !== false ? [{ act: 'open-terminal', label: 'Open terminal' }] : []),
          ...(line.unblock ? [{ act: 'resolve-gate', label: 'Unblock' }] : []),
          ...(line.anyway ? [{ act: 'anyway', label: 'Send anyway' }] : [])] } : null,
      // Send anyway asked: the box asks it (its one sentence; Send anyway or Cancel → composer.act).
      confirm: anyway ? { text: anyway.text } : null,
      attach: { can: !!atts.policy && c.mode === 'send', queued: !!atts.queued, waits: attachWaits() },
      chips: c.mode === 'readonly' ? [] : chipStates(ctx.setting('model'), ctx.setting('effort')).map(x => ({
        cat: x.cat, label: x.label, busy: x.busy, failed: x.failed, unconfirmed: x.unk, action: x.act.kind,
        current: x.act.current == null ? null : x.act.current, command: x.act.command || null, note: x.act.note || null,
        options: (x.act.options || []).map(o => ({ value: o.value, label: o.label || o.value, description: o.description || null })),
      })),
      context: c.mode !== 'readonly' && cr ? nativeContext(cr) : null,
      rateLimits: nativeRateLimits(),
      links: c.mode === 'readonly' ? [] : sessionLinks().map(({ l, t }) => ({ url: t.url, label: l.label || (l.kind === 'pull_request' ? 'Pull request' : l.kind || l.url), kind: l.kind || null })),
      tasks: nativeTasks(native.work),
    };
  }
  /** The work strip's tasks as the box's button and sheet draw them (null: no task, no button): how many run,
   *  and a row per task in the order the strip draws them (P.taskList: the groups in turn, each in the source's
   *  order, a parent before the rows beneath it), each with its name, its kind (`Task.kind`, raw and in words),
   *  its state (`state`, the protocol word, for its words), its group (`group`: P.taskGroup, 'running', 'waiting'
   *  or 'done'; the box counts, sections and times by it alone, so this page is the one place states are grouped),
   *  when a running one started (the box counts its time; none for one waiting on background work),
   *  a finished one's duration (none when not recorded), the sub-agent conversation it opens
   *  (`child_conversation`), if any, and `parent`: the id of the listed task it is drawn beneath, as the strip
   *  decides it (P.taskList: its `parent_task_id` when that task is among the rows, unless that task has finished
   *  and this one has not; else null), so the sheet nests as the strip does (03.03 §7.1). */
  function nativeTasks(w) {
    if (!w || !w.tasks.length) return null;
    // A row at depth d is drawn beneath the nearest row above it at depth d - 1: its listed parent.
    return { running: w.running, rows: w.list.map(({ task: t, depth }) => {
      const group = P.taskGroup(t);
      return { id: t.id, name: taskName(t), kind: t.kind || null, kindLabel: P.taskKind(t), state: t.state || null, group,
        since: taskSince(t),
        duration: group === 'done' && t.duration_ms != null ? P.fmtDur(t.duration_ms) : null,
        child: t.child_conversation || null, parent: depth ? t.parent_task_id : null };
    }) };
  }
  /** The session's own rate limits (`info.rate_limits`, 03.03 §7.2) for the box, each window as the protocol has it
   *  ([] without any), its quota group and period included (null when absent). Account level: the page draws none;
   *  the box's context popover shows them under Account Usage as this session's, a section per group, the period
   *  mark on each bar, by the app's rule (protocol/account-usage.md › What the client shows). */
  function nativeRateLimits() {
    const rl = store.header.info && store.header.info.rate_limits;
    if (!Array.isArray(rl)) return [];
    return rl.map(w => ({ window: w.window, group: w.group || null, group_name: w.group_name || null,
      used_percent: w.used_percent == null ? null : w.used_percent, resets_at: w.resets_at || null,
      period_s: w.period_s == null ? null : w.period_s, observed_at: w.observed_at || null }));
  }
  function closeNativeCtx() {
    if (!ctxNative.open) return;
    clearInterval(ctxNative.timer);
    ctxNative.open = false; ctxNative.timer = 0;
    syncNative();
  }
  /** The ring and its popover as the box draws them: the reading ("25% used", "50k / 200k") always; while the
   *  popover is open and the agent has a breakdown, `detail`: its state (loading, ready, failed, gone), the
   *  report's head, bar, rows and lists, stale, the foot. */
  function nativeContext(cr) {
    const c = ctxNow(), bd = c.breakdown;
    const out = { percent: cr.percent, label: cr.label, breakdown: cr.breakdown, open: ctxNative.open,
      top: ctxHead(c.used_tokens, c.window_tokens, c.window_estimated ? '~' : ''), detail: null };
    if (!ctxNative.open || !bd || !bd.content) return out;
    const st = bdCache.get(ckey(bd.content));
    const stale = bd.at_used_tokens != null ? c.used_tokens != null && c.used_tokens !== bd.at_used_tokens : c.used_tokens != null;
    const foot = `${st && st.data && st.data.estimated ? 'Estimated as of ' : 'As of '}${bdAgo(bd.observed_at)}`;
    const d = { state: !st || st.loading ? 'loading' : st.error ? (st.gone ? 'gone' : 'failed') : 'ready', stale, foot,
      update: stale ? 'Run /context to update' : null, message: null, bar: null, rows: [], groups: [] };
    if (d.state === 'gone') d.message = 'No longer available';
    else if (d.state === 'failed') d.message = 'Couldn\'t load it';
    else if (d.state === 'ready') {
      const p = breakdownParts(st.data, c);
      if (p.top) out.top = p.top;
      Object.assign(d, { bar: p.bar, rows: p.rows, groups: p.groups.map(g => ({ key: g.key, head: g.head, count: g.count, rows: g.rows.map(r => ({ name: r.name, source: r.source, tokens: r.tokens })) })) });
    }
    out.detail = d;
    return out;
  }
  /** Posts the native box's state when it changed (once per turn of the event loop). */
  function syncNative() {
    if (!nativeBox() || native.queued) return;
    native.queued = true;
    queueMicrotask(() => {
      native.queued = false;
      if (!nativeBox()) return;
      const s = JSON.stringify(nativeState());
      if (s !== native.last) { native.last = s; post({ type: 'composerState', json: s }); }
    });
  }
  // The session's links (`info.links`, such as its pull request), before the chips: web links only,
  // opened like any other link; the source's label, else its kind (a narrow pane: the mark only).
  // Two or more are one chip, their count and kind ("7 PRs"; "3 links" when not all are pull requests),
  // whose popover lists them (openLinksPop): the message box keeps its room however many there are.
  function sessionLinks() {
    return ((store.header.info && store.header.info.links) || []).map(l => ({ l, t: R.linkTarget(l.url) })).filter(x => x.t && x.t.kind === 'web');
  }
  function renderLinks(el) {
    if (!el) return;
    const ls = sessionLinks(), e = R.esc;
    let html = '';
    if (ls.length === 1) {
      const { l, t } = ls[0];
      html = R.linkHtml(t, `<span class="lt">${e(l.label || (l.kind === 'pull_request' ? 'Pull request' : l.kind || l.url))}</span>`);
    } else if (ls.length > 1) {
      const word = ls.every(x => x.l.kind === 'pull_request') ? 'PRs' : 'links';
      html = `<button type="button" class="lk-sum lk-web" data-act="links" aria-haspopup="menu" aria-expanded="false"><span class="lc">${ls.length}</span><span class="lt"> ${word}</span></button>`;
    }
    // The popover lists the links as they were: other links (the same count) close it.
    const key = ls.map(x => x.l.url + ' ' + (x.l.label || '')).join('\n');
    if (el.dataset.key !== key && linkMenu.owner && el.contains(linkMenu.owner)) closeLinkMenu();
    el.dataset.key = key;
    if (el.dataset.html === html) return;
    el.dataset.html = html;
    el.innerHTML = html;
    el.hidden = !html;
  }
  // The links chip's popover (the one floating menu, linkMenu): a mouse over the chip opens it, and it
  // closes a moment after the pointer leaves both (time to cross into it); a click, a tap or the keyboard
  // opens it to stay (`pinned`) until Esc, a press outside, a link chosen or the chip pressed again.
  const LINKS_CLOSE_MS = 250;
  function openLinksPop(owner, pinned) {
    clearTimeout(linkMenu.timer);
    if (linkMenu.el && linkMenu.owner === owner) { if (pinned) linkMenu.pinned = true; return linkMenu.el; }
    closeLinkMenu();
    const e = R.esc;
    const el = document.createElement('div');
    el.className = 'cmdm lkm lks';
    el.setAttribute('role', 'menu');
    el.setAttribute('aria-label', owner.textContent.trim());
    // Each link: its label (the number), else its address.
    el.innerHTML = sessionLinks().map(({ l, t }) => `<a href="${e(t.url)}" class="r lk lk-web" role="menuitem" data-link="${e(t.url)}" data-kind="web" title="${e(t.url)}">` +
      `<b>${e(l.label || t.url.replace(/^https?:\/\//, ''))}</b></a>`).join('');
    // Above the composer (the phone's chip is under the message: the message stays in view), as tall as
    // the room there allows.
    const b = owner.getBoundingClientRect(), box = owner.closest('#composer');
    const above = Math.min(b.top, box ? box.getBoundingClientRect().top : b.top) - 6;
    el.style.maxHeight = Math.max(120, above - 4) + 'px';
    document.body.appendChild(el);
    el.style.left = Math.max(4, Math.min(b.left, innerWidth - el.offsetWidth - 4)) + 'px';
    el.style.top = Math.max(4, above - el.offsetHeight) + 'px';
    Object.assign(linkMenu, { el, a: null, token: null, owner, pinned: !!pinned });
    owner.setAttribute('aria-expanded', 'true');
    el.addEventListener('pointerover', () => clearTimeout(linkMenu.timer));
    el.addEventListener('pointerleave', ev => { if (ev.pointerType === 'mouse') closeLinksSoon(); });
    el.addEventListener('click', ev => {
      const a = ev.target.closest('a[data-link]');
      if (!a) return;
      ev.preventDefault(); ev.stopPropagation();
      closeLinkMenu();
      openLink(a);
    });
    el.addEventListener('keydown', ev => {
      const items = [...el.querySelectorAll('[data-link]')], n = items.length, i = items.indexOf(document.activeElement);
      const d = { ArrowDown: 1, ArrowUp: -1 }[ev.key];
      if (d && n) { ev.preventDefault(); items[i < 0 ? (d > 0 ? 0 : n - 1) : (i + d + n) % n].focus(); }
      // Tab goes on from the chip (the popover sits after it, in the body).
      else if (ev.key === 'Tab') closeLinkMenu();
    });
    return el;
  }
  function closeLinksSoon() {
    clearTimeout(linkMenu.timer);
    if (!linkMenu.owner || linkMenu.pinned) return;
    linkMenu.timer = setTimeout(() => { if (linkMenu.owner && !linkMenu.pinned) closeLinkMenu(); }, LINKS_CLOSE_MS);
  }
  // The composer's tooltips (the context ring's, Send's): the page's own (the design's `.tip`), not the
  // system's, which waits its fixed delay and keeps the words it took when the pointer last moved. A
  // control watched here shows its `data-tip` TIP_MS after a mouse comes over it or it takes the
  // keyboard, above it; it goes when the pointer leaves (not while the control holds the keyboard from
  // the keyboard), on blur and on Esc. setTip changes the words, a shown tip's too, at once. While the
  // context breakdown is open, no tooltip.
  const TIP_MS = 150;
  const tip = { el: null, timer: 0, owner: null };
  function watchTip(owner) {
    owner.addEventListener('pointerenter', ev => { if (ev.pointerType !== 'touch') showTipSoon(owner); });
    owner.addEventListener('pointerleave', ev => { if (ev.pointerType !== 'touch' && !(document.activeElement === owner && owner.matches(':focus-visible'))) hideTip(); });
    owner.addEventListener('focus', () => showTipSoon(owner));
    owner.addEventListener('blur', hideTip);
    owner.addEventListener('keydown', ev => { if (ev.key === 'Escape' && tip.owner === owner) { ev.preventDefault(); ev.stopPropagation(); hideTip(); } });
  }
  function setTip(owner, text) {
    if (text) owner.dataset.tip = text; else delete owner.dataset.tip;
    if (tip.owner !== owner) return;
    if (!text) hideTip();
    else if (tip.el.textContent !== text) { tip.el.textContent = text; placeTip(); }
  }
  function showTipSoon(owner) {
    clearTimeout(tip.timer);
    if (ctxPop.el || tip.owner === owner) return;
    tip.timer = setTimeout(() => showTip(owner), TIP_MS);
  }
  function showTip(owner) {
    const text = owner.dataset.tip;
    if (!owner.isConnected || owner.hidden || !text || ctxPop.el) return;
    hideTip();
    const el = document.createElement('div');
    el.className = 'tip own-tip';
    el.id = 'own-tip';
    el.setAttribute('role', 'tooltip');
    el.textContent = text;
    document.body.appendChild(el);
    owner.setAttribute('aria-describedby', el.id);
    Object.assign(tip, { el, owner });
    placeTip();
  }
  function placeTip() {
    const el = tip.el, b = tip.owner.getBoundingClientRect();
    el.style.left = Math.max(4, Math.min(b.left + b.width / 2 - el.offsetWidth / 2, innerWidth - el.offsetWidth - 4)) + 'px';
    el.style.top = Math.max(4, b.top - el.offsetHeight - 6) + 'px';
  }
  function hideTip() {
    clearTimeout(tip.timer);
    if (tip.owner) tip.owner.removeAttribute('aria-describedby');
    if (tip.el) tip.el.remove();
    tip.el = null; tip.owner = null;
  }
  // The context ring: a button: with the agent's breakdown (`info.context.breakdown`) a press opens it
  // (openCtxPop) and the ring looks clickable on hover; without one a press does nothing (the message
  // box keeps the keyboard) and nothing on hover says it can be clicked. Its tooltip is its label.
  function watchCtxRing(ring) {
    ring.addEventListener('mousedown', ev => ev.preventDefault());
    watchTip(ring);
    // A mouse press keeps the message box's keyboard (above); the keyboard (Enter, Space) and an
    // accessibility press move it into the breakdown.
    ring.addEventListener('click', ev => {
      if (!ring.hasAttribute('aria-haspopup')) return;
      if (ctxPop.el) { closeCtxPop(); return; }
      openCtxPop(ring, ev.detail === 0 || document.activeElement === ring);
    });
  }

  // The context breakdown (03.03 §7.2.1): what the context holds, as the agent last
  // reported it. `info.context.breakdown` is a reference; its content (a ContextBreakdown, JSON) is
  // read when the ring opens the popover, never before, and kept by its id@version. The popover sits
  // above the composer at the ring (the phone: the screen's width): "N% used" and used / window, one
  // bar of what is in the context (the counted categories, then free space and the autocompact buffer
  // as room), a row per category (deferred ones apart: outside the bar and the total, "—"), then the
  // detail lists, folded. "As of …" from `observed_at`; once `used_tokens` is not what it was when the
  // agent reported (`at_used_tokens`), it is dimmed as stale and says how to update it. A category's
  // colour comes from its `kind` (chat.css), never from the agent.
  const BD_KINDS = new Set(['system_prompt', 'system_tools', 'mcp_tools', 'agents', 'memory', 'skills', 'messages', 'autocompact_buffer', 'free', 'other']);
  const BD_ROOM = new Set(['free', 'autocompact_buffer']);
  // The detail lists: [field, heading, what a row's `count` counts].
  const BD_GROUPS = [['memory_files', 'Memory files'], ['skills', 'Skills'], ['agents', 'Custom agents'], ['mcp_tools', 'MCP tools'], ['mcp_servers', 'Deferred MCP tools', 'tools']];
  const BD_READ_MAX = 4 * 1024 * 1024;
  const ctxPop = { el: null, ring: null, keyboard: false, open: new Set(), timer: 0, ro: null, body: null, foot: null };
  const bdCache = new Map();  // content id@version -> {loading, text, offset, size, content, data?, error?, gone?}
  const bdReads = new Map();  // req -> content id@version
  const bdKind = k => (BD_KINDS.has(k) ? k : 'other');
  /** Tokens as the agent rounds them: "476", "1.8k", "228.3k". */
  function bdTokens(n) { n = Number(n) || 0; return n >= 999950 ? +(n / 1e6).toFixed(1) + 'M' : n >= 1000 ? +(n / 1000).toFixed(1) + 'k' : String(n); }
  const bdPct = p => +Number(p).toFixed(1) + '%';
  function bdAgo(iso) {
    const t = Date.parse(iso);
    if (isNaN(t)) return '';
    const m = Math.floor((Date.now() - t) / 60000);
    if (m < 1) return 'just now';
    if (m < 60) return m + ' min ago';
    if (m < 24 * 60) return Math.floor(m / 60) + ' h ago';
    return R.fmtDate(iso);
  }
  const ctxNow = () => (store.header.info && store.header.info.context) || {};
  /** The breakdown's content: read once per version; `again`: a failed read is read again. */
  function readBreakdown(ref, again) {
    const c = ref.content, k = ckey(c);
    let st = bdCache.get(k);
    if (st && (!st.error || !again)) return st;
    st = { loading: true, text: '', offset: 0, size: Number(c.size) || 0, content: c };
    bdCache.set(k, st);
    askBreakdown(k, st);
    return st;
  }
  function askBreakdown(k, st) {
    const req = 'b' + (++reqSeq);
    bdReads.set(req, k);
    post({ type: 'readContent', req, id: st.content.id, version: st.content.version, size: st.size, offset: st.offset, max: Math.max(1, st.size - st.offset), as: 'text' });
  }
  function onBreakdownChunk(req, r) {
    const k = bdReads.get(req), st = bdCache.get(k);
    bdReads.delete(req);
    if (!st || !st.loading) return;
    if (r.error) { st.loading = false; st.error = r.error; st.gone = !!r.gone; }
    else {
      st.text += r.text || '';
      // Longer than one read: the rest from where this one stopped.
      if (r.eof === false && r.nextOffset > st.offset && r.nextOffset < st.size && st.text.length < BD_READ_MAX) { st.offset = r.nextOffset; askBreakdown(k, st); return; }
      try {
        const d = JSON.parse(st.text);
        if (!d || !Array.isArray(d.categories)) throw new Error('not a breakdown');
        st.data = d;
      } catch (e) { st.error = 'unreadable'; }
      st.loading = false; st.text = '';
    }
    renderCtxPop();
    syncNative();
  }
  function openCtxPop(ring, keyboard) {
    const bd = ctxNow().breakdown;
    if (!bd || !bd.content) return;
    dismissPopups(); hideTip();
    const el = document.createElement('div');
    el.className = 'cbd';
    el.id = 'ctx-bd';
    el.setAttribute('role', 'dialog');
    el.setAttribute('aria-label', 'Context');
    el.tabIndex = -1;
    el.innerHTML = '<div class="cbd-body"></div><div class="cbd-ft"></div>';
    document.body.appendChild(el);
    Object.assign(ctxPop, { el, ring, keyboard: !!keyboard, body: null, foot: null });
    ring.setAttribute('aria-expanded', 'true'); ring.setAttribute('aria-controls', el.id);
    readBreakdown(bd, true);
    el.addEventListener('click', ev => {
      const g = ev.target.closest('[data-bd-group]');
      if (g) { const k = g.dataset.bdGroup; if (ctxPop.open.has(k)) ctxPop.open.delete(k); else ctxPop.open.add(k); renderCtxPop(); return; }
      if (ev.target.closest('.cbd-retry')) { const b = ctxNow().breakdown; if (b && b.content) { readBreakdown(b, true); renderCtxPop(); } }
    });
    // The keyboard leaving it (Tab past its end) closes it.
    el.addEventListener('focusout', ev => { const to = ev.relatedTarget; if (to && !el.contains(to) && to !== ctxPop.ring) closeCtxPop(); });
    // "As of" stays current; the composer growing (a longer message) moves it up.
    ctxPop.timer = setInterval(renderCtxPop, 30000);
    const box = ring.closest('#composer');
    if (box && window.ResizeObserver) { ctxPop.ro = new ResizeObserver(() => placeCtxPop()); ctxPop.ro.observe(box); }
    renderCtxPop();
    if (keyboard) el.focus({ preventScroll: true });
    syncNative();
  }
  /** Closes the breakdown; the keyboard in it goes back where it came from (the ring, else the message
   *  box; touch: not the message box, which would raise the keyboard). Returns whether it was open. */
  function closeCtxPop() {
    const el = ctxPop.el;
    if (!el) return false;
    const inside = el.contains(document.activeElement), ring = ctxPop.ring, keyboard = ctxPop.keyboard;
    clearInterval(ctxPop.timer);
    if (ctxPop.ro) ctxPop.ro.disconnect();
    el.remove();
    if (ring) { if (ring.hasAttribute('aria-haspopup')) ring.setAttribute('aria-expanded', 'false'); ring.removeAttribute('aria-controls'); }
    Object.assign(ctxPop, { el: null, ring: null, keyboard: false, timer: 0, ro: null, body: null, foot: null });
    if (inside) {
      const byTouch = touch();
      const back = (keyboard || byTouch) && ring && ring.isConnected && !ring.hidden ? ring : byTouch ? null : $('#composer-input');
      if (back && !back.disabled) back.focus({ preventScroll: true });
    }
    syncNative();
    return true;
  }
  function renderCtxPop() {
    const el = ctxPop.el;
    if (!el) return;
    const c = ctxNow(), bd = c.breakdown;
    if (!bd || !bd.content) { closeCtxPop(); return; }
    const st = readBreakdown(bd, false);
    // Stale: the reading is not what it was when the agent reported (none then: once there is one).
    const stale = bd.at_used_tokens != null ? c.used_tokens != null && c.used_tokens !== bd.at_used_tokens : c.used_tokens != null;
    el.classList.toggle('cbd-stale', stale);
    el.setAttribute('aria-busy', String(!!st.loading));
    const body = st.loading ? '<div class="cbd-st cbd-loading" role="status"><span class="yx-spin" aria-hidden="true"></span>Loading…</div>'
      : st.error ? `<div class="cbd-st bad" role="status">${st.gone ? 'No longer available' : 'Couldn\'t load it<button type="button" class="cbd-retry">Try Again</button>'}</div>`
      : breakdownHtml(st.data, c);
    const foot = `${st.data && st.data.estimated ? 'Estimated as of ' : 'As of '}${R.esc(bdAgo(bd.observed_at))}${stale ? ' · Run <code>/context</code> to update' : ''}`;
    const b = el.firstElementChild, f = el.lastElementChild;
    if (ctxPop.body !== body) {
      const top = b.scrollTop, had = b.contains(document.activeElement), g = had && document.activeElement.dataset.bdGroup;
      b.innerHTML = body; ctxPop.body = body; b.scrollTop = top;
      if (had) { const x = g && b.querySelector(`[data-bd-group="${g}"]`); (x || el).focus({ preventScroll: true }); }
    }
    if (ctxPop.foot !== foot) { f.innerHTML = foot; ctxPop.foot = foot; }
    placeCtxPop();
  }
  /** "N% used" and used / window (`est`: "~" before a derived window), or used alone; null without a reading. */
  function ctxHead(used, win, est) {
    if (used != null && win > 0) {
      const p = used / win * 100;
      return { head: `${p > 0 && p < 1 ? '<1' : Math.round(p)}% used`, amount: `${bdTokens(used)} / ${est}${bdTokens(win)}` };
    }
    return used != null ? { head: `${bdTokens(used)} used`, amount: null } : null;
  }
  /** The breakdown as words and numbers, for the page's popover (breakdownHtml) and the native box's
   *  (nativeContext): the head, the bar's segments and the room left in it, the category rows (`part`: counted,
   *  room, deferred) and the detail lists. */
  function breakdownParts(d, c) {
    const cats = (d.categories || []).filter(x => x && isFinite(x.tokens));
    // The report's own total and window, else the live reading's.
    const used = d.used_tokens != null ? d.used_tokens : c.used_tokens;
    const win = d.window_tokens != null ? d.window_tokens : c.window_tokens;
    const est = d.window_tokens == null && c.window_estimated ? '~' : '';
    const counted = cats.filter(x => !x.deferred && !BD_ROOM.has(bdKind(x.kind)));
    const room = cats.filter(x => !x.deferred && BD_ROOM.has(bdKind(x.kind)));
    const later = cats.filter(x => x.deferred);
    const inBar = counted.concat(room), sum = inBar.reduce((n, x) => n + Number(x.tokens), 0);
    const full = win > 0 ? win : sum;
    const pct = x => x.deferred ? '—' : x.percent != null ? bdPct(x.percent) : win > 0 ? bdPct(x.tokens / win * 100) : '';
    const row = part => x => ({ kind: bdKind(x.kind), label: x.label == null ? '' : String(x.label), tokens: bdTokens(x.tokens), percent: pct(x), part });
    const cwd = store.header.info && store.header.info.cwd, ctx = ctxFor(store);
    const groups = [];
    for (const [key, head, unit] of BD_GROUPS) {
      const list = Array.isArray(d[key]) ? d[key].filter(r => r && r.name != null) : [];
      if (!list.length) continue;
      groups.push({ key, head,
        // How many things the rows stand for (a row's `count`, else one).
        count: list.reduce((s, r) => s + (r.count != null ? Number(r.count) : 1), 0),
        rows: list.map(r => ({
          name: key === 'memory_files' ? ctx.displayPath(R.rel(String(r.name), cwd)) : String(r.name), full: String(r.name),
          source: [r.source, r.count != null ? r.count + (unit ? ' ' + unit : '') : ''].filter(Boolean).join(' · '),
          tokens: bdTokens(r.tokens),
        })) });
    }
    return {
      top: ctxHead(used, win, est),
      bar: full > 0 && inBar.length ? { segs: inBar.filter(x => x.tokens > 0).map(x => ({ kind: bdKind(x.kind), tokens: Number(x.tokens) })), rest: full > sum ? full - sum : 0 } : null,
      rows: counted.map(row('counted')).concat(room.map(row('room')), later.map(row('deferred'))),
      groups,
    };
  }
  function breakdownHtml(d, c) {
    const e = R.esc, p = breakdownParts(d, c);
    let h = '';
    if (p.top) h += `<div class="cbd-h"><b>${e(p.top.head)}</b>${p.top.amount ? `<span>${e(p.top.amount)}</span>` : ''}</div>`;
    if (p.bar) {
      h += '<div class="cbd-bar" aria-hidden="true">' + p.bar.segs.map(x => `<i data-k="${x.kind}" style="flex-grow:${x.tokens}"></i>`).join('') +
        (p.bar.rest > 0 ? `<i class="rest" style="flex-grow:${p.bar.rest}"></i>` : '') + '</div>';
    }
    const rows = (part, cls) => {
      const list = p.rows.filter(x => x.part === part);
      return !list.length ? '' : `<ul class="cbd-cats${cls}">` + list.map(x => `<li data-k="${x.kind}"><i class="sw" aria-hidden="true"></i>` +
        `<span class="l">${e(x.label)}</span><span class="n">${x.tokens}</span><span class="p">${x.percent}</span></li>`).join('') + '</ul>';
    };
    h += rows('counted', '') + rows('room', ' room') + rows('deferred', ' def');
    let groups = '';
    for (const g of p.groups) {
      const open = ctxPop.open.has(g.key);
      groups += `<div class="cbd-g"><button type="button" class="cbd-gh" data-bd-group="${g.key}" aria-expanded="${open}"><i class="dis${open ? ' open' : ''}" aria-hidden="true"></i>` +
        `<span class="l">${g.head}</span><span class="c">${g.count}</span></button>`;
      if (open) groups += '<ul class="cbd-gl">' + g.rows.map(r =>
        `<li><span class="nm" title="${e(r.full)}">${e(r.name)}</span><span class="src">${e(r.source)}</span><span class="n">${r.tokens}</span></li>`).join('') + '</ul>';
      groups += '</div>';
    }
    return h + (groups ? `<div class="cbd-gs">${groups}</div>` : '');
  }
  function placeCtxPop() {
    const el = ctxPop.el, ring = ctxPop.ring;
    if (!el || !ring || !ring.isConnected) return;
    // In the page's CSS pixels (the text size on touch zooms the page: boxScale). Narrow on touch: across
    // the pane (chat.css).
    const k = boxScale(), rb = ring.getBoundingClientRect(), box = ring.closest('#composer');
    const edge = Math.min(rb.top, box ? box.getBoundingClientRect().top : rb.top);
    const above = edge / k - 6;
    el.style.maxHeight = Math.max(140, above - 8) + 'px';
    if (!narrowTouch()) {
      const w = el.offsetWidth;
      el.style.left = Math.max(8, Math.min(rb.right / k + 12 - w, innerWidth / k - w - 8)) + 'px';
    }
    el.style.top = Math.max(8, above - el.offsetHeight) + 'px';
  }
  document.addEventListener('pointerdown', ev => { if (ctxPop.el && !ctxPop.el.contains(ev.target) && !(ctxPop.ring && ctxPop.ring.contains(ev.target))) closeCtxPop(); }, true);
  window.addEventListener('resize', () => placeCtxPop());

  /** The capabilities list `agent.interrupt` (03.03 §7.3). */
  const interruptAvailable = () => ((store.header.capabilities || {}).available || []).includes('agent.interrupt');
  /** Stop can be sent: `agent.interrupt` available with a composer that sends, never decided by the activity. */
  function canInterrupt() {
    return !launch && composer.mode === 'send' && interruptAvailable();
  }
  /** With an empty draft and no attachment the button is Stop only while Stop can be sent; otherwise Send. */
  function sendIsStop() {
    return !draft.trim() && !atts.chips.length && canInterrupt();
  }
  /** Send as it is now (the web composer's button and the native box's): {kind: 'send' | 'stop', busy (its own
   *  send on its way: the spinner), halting (a stop on its way: Stop dimmed), uploading, progress
   *  (percent), disabled, why, label}. */
  function sendState() {
    const c = composer;
    const stopping = !locked() && sendIsStop();
    const busy = locked() && (own.state === 'sending' || own.state === 'pending');
    const halting = stopping && outbox.some(o => o.kind === 'agent.interrupt' && !o.unconfirmed && (o.receipt === 'pending' || o.receipt === 'delivered'));
    // `off`: why the arrow is off, where no line, placeholder, card or row says it already (the native box draws
    // it next to the box, as the tray's line); `why` is the button's tooltip.
    let disabled, why, off = null, up = false;
    if (c.mode !== 'send') { disabled = true; why = c.reason; }
    // No key: Esc in the page closes what is open, it sends no interrupt (03.03 §7.3).
    else if (stopping) { disabled = false; why = halting ? 'Stopping…' : 'Interrupt'; }
    else if (locked()) { disabled = true; why = busy ? 'Sending…' : 'Its result is not known yet'; }
    else if (dialogOpen()) { disabled = true; why = reasonText('request_pending'); }
    else if (holdsForLaunch()) {
      // It waits in the page until the agent can take it (launch.send in ready: at once). Not with attachments.
      disabled = !draft.trim() || atts.chips.length > 0;
      why = atts.chips.length ? `Attachments can't wait for ${meta.agentName} to start` : Q.launchView(launch, meta.agentName).ready ? 'Send (↩)' : 'Sends when ready (↩)';
      if (atts.chips.length) off = why;
    } else if (holdsForSignIn()) {
      disabled = !!own || !draft.trim() || atts.chips.length > 0;
      why = atts.chips.length ? reasonText('signed_out') : 'Held until you sign in (↩)';
      if (atts.chips.length && !own) off = why;
    } else {
      const bad = atts.chips.some(x => x.state === 'failed');
      up = attsUploading();
      disabled = !c.canSend || (!draft.trim() && !atts.chips.length) || !!own || bad;
      why = !c.canSend ? reasonText(c.sendReason) : own ? 'Sending…' : bad ? 'Remove or retry the attachment that failed' : up ? (atts.queued ? 'Sends when the upload finishes · esc cancels' : 'Uploading…') : 'Send (↩)';
      // Not for `!c.canSend`: the hint says it (or its own entry, a card, a row).
      if (c.canSend && !own && bad) off = why;
    }
    return { kind: stopping ? 'stop' : 'send', busy, halting, uploading: up, progress: up ? Math.round(attsProgress() * 100) : 0,
      disabled: !!disabled, why: why || '', off: disabled ? off : null, label: stopping ? 'Stop response' : busy ? 'Sending' : 'Send' };
  }
  function renderSend() {
    if (nativeBox()) { syncNative(); return; }
    const b = $('#composer-send');
    if (!b) return;
    const s = sendState();
    b.className = 'snd ' + s.kind + (s.busy ? ' sending' : '') + (s.halting ? ' stopping' : '');
    b.setAttribute('aria-label', s.label);
    b.classList.toggle('uploading', s.uploading);
    if (s.uploading) b.style.setProperty('--p', s.progress + '%');
    b.disabled = s.disabled;
    // Its tooltip is the page's own (watchTip): a shown one follows the state while the pointer rests.
    setTip(b, s.why);
  }
  // The composer (Mac): the text uses the box's full width; the controls (model, effort, usage, Send)
  // sit at the bottom right, on the text's last line while that line ends before them, else on a row
  // of their own under the text (`.below`). Kept below too once the text scrolls (max height): a
  // visible line other than the last one could run under them. Empty: the placeholder (one line) the
  // same, as if it were the text: it stops before the controls when it ends before them (`.mc-empty`;
  // not `.empty`, the design's empty-conversation block), else the controls go below, so in a narrow
  // pane it is never squeezed into a sliver under them and a click on the text row is a click in the
  // box. Narrow on touch the text has its own row anyway (chat.css).
  const CTL_GAP = 12;
  let mirror = null, composerRO = null, composerWidths = '';
  /** The composer's line height as laid out, in CSS px. The Mac's is `normal` (chat.css: the font's own line,
   *  so the caret is as tall as the text on every line), which no computed style gives as a number: it is the
   *  height of a line of a probe in the textarea's font. Measured again when the font changes, and when the
   *  text size changes (the probe's height changes: the composer is sized again). Touch's is a number. */
  let lineProbe = null, lineFont = '', lineUsed = 0;
  function lineHeightOf(cs) {
    const n = parseFloat(cs.lineHeight);
    if (n > 0) return n;
    if (!lineProbe) {
      lineProbe = document.createElement('div');
      lineProbe.setAttribute('aria-hidden', 'true');
      lineProbe.style.cssText = 'position:absolute;left:-100000px;top:0;visibility:hidden;white-space:pre;padding:0;border:0;';
      lineProbe.textContent = 'Hg';
      document.body.appendChild(lineProbe);
      new ResizeObserver(() => requestAnimationFrame(() => {
        lineUsed = 0;
        const t = $('#composer-input');
        if (t) autosize(t);
      })).observe(lineProbe);
    }
    const font = `${cs.fontStyle} ${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
    if (font !== lineFont) { lineFont = font; lineProbe.style.font = font; lineUsed = 0; }
    if (!lineUsed) lineUsed = css(lineProbe.getBoundingClientRect().height);
    return lineUsed;
  }
  /** Where the last line of `text` ends, laid out as the textarea lays it out in `width`, the textarea
   *  showing `lines` lines. A marker after the text gives the end, unless it lands past the last of those
   *  lines: a space hanging at the end of a full line stays on that line in the textarea, the marker after
   *  it goes to a line of its own that the textarea does not have. Then the end is where the text on the
   *  last line ends. */
  function lastLineEnd(text, cs, width, lines) {
    if (!mirror) {
      mirror = document.createElement('div');
      mirror.setAttribute('aria-hidden', 'true');
      mirror.style.cssText = 'position:absolute;left:-100000px;top:0;visibility:hidden;padding:0;border:0;box-sizing:content-box;';
      document.body.appendChild(mirror);
    }
    for (const p of ['fontFamily', 'fontSize', 'fontWeight', 'fontStyle', 'fontStretch', 'fontFeatureSettings', 'fontKerning', 'fontVariantLigatures',
      'letterSpacing', 'wordSpacing', 'lineHeight', 'whiteSpace', 'overflowWrap', 'wordBreak', 'lineBreak', 'tabSize', 'textTransform', 'textIndent'])
      mirror.style[p] = cs[p];
    mirror.style.width = width + 'px';
    mirror.textContent = text;
    const end = document.createElement('span');
    end.textContent = '​';
    mirror.appendChild(end);
    const m = mirror.getBoundingClientRect(), e = end.getBoundingClientRect(), lh = lineHeightOf(cs) * boxScale();
    const lineOf = r => Math.floor(((r.top + r.bottom) / 2 - m.top) / lh);
    if (!(lh > 0) || lineOf(e) < lines) return e.left - m.left;
    const range = document.createRange();
    range.setStart(mirror, 0);
    range.setEndBefore(end);
    let x = 0;
    for (const r of range.getClientRects()) if (lineOf(r) === lines - 1) x = Math.max(x, r.right - m.left);
    return x;
  }
  // A pane resized or a model's name changed: where the last line must end moved.
  function watchComposerWidths(box) {
    if (composerRO) return;
    // A frame later (measuring in the observer changes the box it observes). A pane shown again keeps
    // the height it had (it is never measured without a width), so nothing changes when it appears.
    composerRO = new ResizeObserver(() => requestAnimationFrame(() => {
      const t = box.querySelector('textarea'), k = box.querySelector('.mc-ctl');
      if (!t || !k) return;
      const w = `${t.clientWidth}/${k.getBoundingClientRect().width}`;
      if (w !== composerWidths || composerStale) { composerWidths = w; autosize(t); }
    }));
    composerRO.observe(box);
  }
  // A composer with no width (its pane hidden behind another workspace or tab, the web view laid out
  // at zero) is never measured: every character would be a line of its own, the box several hundred
  // pixels tall, shown so for a frame when the pane came back. It keeps its height
  // until it has a width again (the observer above measures it then).
  let composerStale = false;
  // What the last autosize measured, and from what: the text, the box's classes, the placeholder and
  // everything in the controls and the chips row (their widths), the page zoom. `reuse` (a composer drawn again on
  // every patch): the same inputs give the same result, so it is put back without measuring (each
  // measurement is a forced layout). A pane resized measures again (watchComposerWidths).
  let sized = null;
  const SIZED = ['mc-empty', 'multi', 'below'];
  function sizedKey(ta, box, ctl) {
    if (!box || !ctl) return null;
    const att = box.querySelector('#composer-att');
    return [ta.value, box.className.split(' ').filter(c => !SIZED.includes(c)).join(' '), ta.placeholder, ta.disabled, ctl.innerHTML,
      att ? att.hidden + (att.dataset.html || '') : '', document.documentElement.style.zoom].join('\u0001');
  }
  // Keep typing, commands and draft handoff synchronous. Several input events
  // before the next paint need just the layout of the final text.
  let pendingSize = null;
  function sizeAfterInput(ta) {
    if (pendingSize) return;
    pendingSize = requestAnimationFrame(() => {
      pendingSize = null;
      if (ta.isConnected) autosize(ta);
    });
  }
  function autosize(ta, reuse) {
    if (pendingSize != null) { cancelAnimationFrame(pendingSize); pendingSize = null; }
    const box = ta.closest('#composer'), ctl = box && box.querySelector('.mc-ctl');
    const key = sizedKey(ta, box, ctl);
    if (reuse && key != null && sized && sized.key === key && !composerStale) {
      SIZED.forEach((c, i) => box.classList.toggle(c, sized.on[i]));
      return;
    }
    sized = null;
    // No width (or a sliver during a switch): keep the height. The box's width too: the empty text's
    // room for the controls (padding) keeps the textarea wide in a box of no width.
    if (ta.clientWidth < 40 || (box && box.clientWidth < 40)) { composerStale = true; return; }
    composerStale = false;
    const wide = !!(box && ctl && !narrowTouch());
    if (box) {
      const empty = wide && ta.value === '';
      if (wide) {
        // The placeholder's room: the controls' width (their right is 6 px in, the text's 12 px), from
        // their size, not their position (laid out late after a switch, a position of 0 made it the
        // whole width: a placeholder one character wide, the box 248 px tall for a frame).
        const kw = ctl.getBoundingClientRect().width;
        if (kw > 0) box.style.setProperty('--ctl-w', Math.ceil(kw - 6 + CTL_GAP) + 'px');
      }
      box.classList.toggle('mc-empty', empty);
    }
    // The height first, measured with no scroll bar: a classic scroll bar shown while the box was
    // still one line high narrows the text and wraps it differently (more lines, another last line).
    ta.style.overflowY = 'hidden';
    ta.style.height = 'auto';
    const csh = getComputedStyle(ta);
    const max = parseFloat(csh.maxHeight) || 200;   // 200px, 30vh narrow on touch
    // Empty: one line whatever the placeholder (a long or squeezed placeholder wraps; it never grows the box).
    const one = Math.ceil(lineHeightOf(csh) + parseFloat(csh.paddingTop) + parseFloat(csh.paddingBottom));
    const sh = ta.value === '' && one > 0 ? one : ta.scrollHeight;
    const scrolls = sh > max + 1;
    // Whole lines exactly (line height × lines + padding, not the engine's rounded scroll height), so
    // the box's rows add up the same in every engine (composer-rows test; WebKit's rounding differed).
    const lh = lineHeightOf(csh), pv = parseFloat(csh.paddingTop) + parseFloat(csh.paddingBottom);
    const lines = ta.value === '' ? 1 : Math.max(1, Math.round((Math.min(sh, max) - pv) / lh));
    ta.style.height = (scrolls ? max : lines * lh + pv) + 'px';
    // The rows in chat.css (`.multi`) count in this line.
    if (box) box.style.setProperty('--mc-line', lh + 'px');
    ta.style.overflowY = scrolls ? '' : 'hidden';
    const done = () => { if (key != null) sized = { key, on: SIZED.map(c => box.classList.contains(c)) }; };
    if (!wide) { if (box) box.classList.remove('below', 'multi'); done(); return; }
    box.classList.toggle('multi', lines >= 2);
    let below = scrolls;
    const k = ctl.getBoundingClientRect();
    if (!below && k.width > 0) {
      const cs = getComputedStyle(ta), r = ta.getBoundingClientRect();
      const left = r.left + ta.clientLeft + parseFloat(cs.paddingLeft);
      const width = ta.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
      // Empty: the placeholder on one line (chat.css), as wide as it is.
      const end = ta.value !== '' ? lastLineEnd(ta.value, cs, width, lines) : lastLineEnd(ta.placeholder, cs, 100000, 1);
      below = left + end > k.left - CTL_GAP;
    }
    box.classList.toggle('below', below);
    done();
  }
  // The conversation the draft belongs to (the host's key, reset({draftKey})): every save names it,
  // so text typed for one conversation is never saved as another's.
  let draftTimer = null, draftKey = null;
  function postDraft() { draftTimer = null; post(draftKey == null ? { type: 'draft', text: draftToKeep() } : { type: 'draft', text: draftToKeep(), key: draftKey }); }
  function saveDraft() { clearTimeout(draftTimer); draftTimer = setTimeout(postDraft, 300); }
  function dialogOpen() { return ((store.header.capabilities || {}).unavailable || {})['prompt.submit'] === 'request_pending'; }

  // Messages held while the agent is signed out (03.03 §7, sign-in): one rule. Sending is off
  // for `signed_out` → the message is held here, never typed into the terminal. Nothing is sent
  // by itself: once sending is possible again the row says "Signed in" with Send, and only that
  // tap sends it. The saved draft carries the held texts (above the composer's own), so after a
  // restart, or when the pane shows the conversation again, they are a draft the user can send.
  // A message with attachments is not held (Send stays off).
  // The same path holds a message sent while the agent is starting (`launch`, 03.03 §2.2; why 'launch'),
  // except that it goes by itself, in order, one at a time (`pump`): with launch.send once the launch is
  // `ready`, with prompt.submit once the conversation it was handed over to can take it. Its `state`:
  // none (waiting), 'sending' (its launch.send on its way), 'sent', 'unknown' (never sent again, and nothing
  // after it goes); `lid`: the launch it was typed for ('' while the host's placeholder has no id). Only that
  // launch, or the conversation it hands over to, sends it: waiting ones go back to the composer, as a draft,
  // when the launch needs the terminal, ends without a conversation or is replaced, or a send is refused.
  let heldMsgs = [], heldSeq = 0;
  const holdsForSignIn = () => composer.mode === 'send' && !composer.canSend && composer.sendReason === 'signed_out';
  const canSendHeld = () => composer.mode === 'send' && !!composer.canSend && !dialogOpen();
  /** Sending now holds the message until the agent started (starting, asking, ready). */
  const holdsForLaunch = () => !!launch && !meta.readOnly && Q.launchView(launch, meta.agentName).holds;
  const waitingLaunch = () => heldMsgs.filter(h => h.why === 'launch' && !h.state);
  function draftToKeep() { return [...heldMsgs.filter(h => !h.state).map(h => h.text), draft].filter(t => t && t.trim()).join('\n'); }
  function keepDraftNow() { clearTimeout(draftTimer); postDraft(); }
  function hold(why) {
    heldMsgs.push({ id: 'h' + (++heldSeq), text: draft, why: why || 'sign_in', state: null, lid: why === 'launch' && launch ? launch.id : null });
    draft = '';
    const ta = $('#composer-input'); if (ta) { ta.value = ''; autosize(ta); }
    keepDraftNow(); renderOutbox(); renderSend();
    announce(why === 'launch' ? 'Sends when ready' : 'Held until sign-in');
    if (why === 'launch') pump();
  }
  const heldBusy = id => { const h = heldMsgs.find(x => x.id === id); return !!(h && h.state); };
  function dropHeld(id) {
    const h = heldMsgs.find(x => x.id === id);
    heldMsgs = heldMsgs.filter(x => x.id !== id);
    return h;
  }
  /** A held message's Send; `force`: Send anyway, confirmed (03.03 §9), also while Send is off. */
  function sendHeld(id, force) {
    const h = heldMsgs.find(x => x.id === id);
    if (!h || h.state || own || !(force ? composer.mode === 'send' && !dialogOpen() : canSendHeld())) return;
    own = { id: null, snap: new Set(outbox.map(cid)), state: 'sending', seen: false, text: h.text, held: id, after: lastPos() };
    receipt = null; renderSend(); renderOutbox();
    post(force ? { type: 'send', text: h.text, force: true } : { type: 'send', text: h.text });
  }
  /** The composer's text sent anyway to the launch (`launch.send` with force, confirmed): it is the launch's
   *  message on its way, as one that waited (its row says Sending…, then Sent or what became of it). */
  function sendLaunchAnyway() {
    if (!launch || !draft.trim() || meta.readOnly) return;
    const m = { id: 'h' + (++heldSeq), text: draft, why: 'launch', state: 'sending', lid: launch.id, sendId: 'ls' + (++launchSendSeq), force: true };
    heldMsgs.push(m);
    draft = ''; receipt = null;
    const ta = $('#composer-input'); if (ta) { ta.value = ''; autosize(ta); }
    keepDraftNow();
    post({ type: 'launchSend', launch_id: launch.id, text: m.text, id: m.sendId, force: true });
  }
  /** The launch as it is now, to tell whether it changed since a send was refused for it. */
  const launchSig = () => (launch ? JSON.stringify(launch) : null);
  /** The first waiting launch message goes when it can (see heldMsgs): never while one is on its way or one's
   *  outcome is unknown (the gate stays held until resolved, 03.03 §9). */
  function pump() {
    const next = waitingLaunch()[0];
    if (!next || own || meta.readOnly) return;
    if (heldMsgs.some(h => h.why === 'launch' && (h.state === 'sending' || h.state === 'unknown'))) return;
    if (launch) {
      if (!Q.launchView(launch, meta.agentName).ready || launchStall === launchSig()) return;
      next.state = 'sending'; next.sendId = 'ls' + (++launchSendSeq);
      keepDraftNow(); renderOutbox();
      post({ type: 'launchSend', launch_id: launch.id, text: next.text, id: next.sendId });
    } else if (launchCarried) {
      // Handed over: as the held message's own Send (the outbox follows it), after any send still open, and only
      // while the conversation's capabilities list prompt.submit (a request pending: `request_pending`, it waits;
      // its state not come yet: the composer may still be another conversation's).
      if (!((store.header.capabilities || {}).available || []).includes('prompt.submit')) return;
      if (outbox.some(o => o.kind === 'prompt.submit' && !o.unconfirmed && (o.receipt === 'pending' || (o.receipt === 'unknown' && !o.resolved)))) return;
      sendHeld(next.id);
    }
  }
  /** Waiting launch messages (those `of` keeps, else all; and `first`, refused) back into the composer, in
   *  their order, above its text. */
  function returnWaiting(first, of) {
    const back = [...(first ? [first] : []), ...waitingLaunch().filter(h => !of || of(h))];
    if (!back.length) return;
    heldMsgs = heldMsgs.filter(h => !back.includes(h));
    const add = back.map(h => h.text).join('\n');
    draft = draft ? add + '\n' + draft : add;
    const ta = $('#composer-input'); if (ta) { ta.value = draft; autosize(ta); }
    keepDraftNow();
  }
  /** The composer while there is a launch: messages are taken (and wait) unless the terminal is needed. */
  function launchComposer() {
    if (meta.readOnly) return { mode: 'readonly', reason: reasonText('view_only'), canSend: false };
    return { mode: 'send', canSend: false, sendReason: 'not_ready' };
  }
  function syncComposer() { composer = launch ? launchComposer() : hostComposer; }
  /** Send; `force`: Send anyway, confirmed (03.03 §9): the same message with `force`, also while Send is off
   *  (never held for a launch or a sign-in; uploads must have finished). */
  function send(force) {
    force = force === true;
    if (!force && holdsForLaunch() && draft.trim() && !atts.chips.length) { hold('launch'); return; }
    if (!force && holdsForSignIn() && !own && draft.trim() && !atts.chips.length) { hold(); return; }
    if (composer.mode !== 'send' || !(composer.canSend || force) || own || (!draft.trim() && !atts.chips.length) || dialogOpen()) return;
    if (atts.chips.some(x => x.state === 'failed')) { announce('Remove or retry the attachment that failed'); return; }
    // Uploads still running: the send waits for them (Esc cancels it); sent anyway, once they finished.
    // It waits for these chips (their ids) in this conversation only (setAttachments, reset).
    if (attsUploading()) {
      if (force) { announce('Wait for the upload to finish'); return; }
      atts.queued = atts.chips.map(x => x.id); renderAtts(); renderSend(); announce('Sends when the upload finishes'); return;
    }
    atts.queued = false;
    // Until it is delivered or refused the text stays here, read-only.
    own = { id: null, snap: new Set(outbox.map(cid)), state: 'sending', seen: false, text: draft, held: null, after: lastPos() };
    receipt = null; cmd.chipMenu = null; renderMenu(); renderLock(); renderOutbox();
    const m = atts.chips.length ? { type: 'send', text: draft, attachments: atts.chips.map(x => x.id) } : { type: 'send', text: draft };
    if (force) m.force = true;
    post(m);
    if (meta.scrollToBottomOnSend) jumpToLatest();
  }
  function stop() {
    if (!canInterrupt()) return;
    paintWait.stop = tracing && { before: new Set(outbox.filter(o => o.kind === 'agent.interrupt').map(cid)), last: null };
    post({ type: 'stop' });
  }

  // ----------------------------------------------------------------
  // Attachments (docs/01-overview/01.07): the chips row above the text. The host
  // uploads and pushes the chips (`setAttachments`); limits are checked before any upload.

  const attsUploading = () => atts.chips.some(x => x.state === 'preparing' || x.state === 'uploading');
  function attsProgress() {
    const up = atts.chips.filter(x => x.state !== 'failed');
    const total = up.reduce((a, x) => a + (x.size || 0), 0);
    return total ? up.reduce((a, x) => a + (x.state === 'ready' ? x.size : Math.min(x.sent || 0, x.size || 0)), 0) / total : 0;
  }
  /** A long name with its middle left out (the extension stays). */
  function midName(n, max) {
    if (n.length <= max) return n;
    const dot = n.lastIndexOf('.'), ext = dot > 0 && n.length - dot <= 8 ? n.slice(dot) : '';
    const keep = max - ext.length - 1, head = Math.ceil(keep * 0.6);
    return n.slice(0, head) + '…' + n.slice(n.length - ext.length - (keep - head), n.length);
  }
  function chipHtml(x) {
    const e = R.esc, img = x.thumb && x.state !== 'failed';
    const busy = x.state === 'preparing' || x.state === 'uploading';
    const p = x.size ? Math.round(100 * Math.min(1, (x.sent || 0) / x.size)) : 0;
    const ext = (x.name.split('.').pop() || '').slice(0, 4).toUpperCase();
    const sub = x.state === 'failed' ? x.error || 'Failed' : busy ? (x.state === 'preparing' ? 'Preparing…' : `${p}% · ${R.fmtBytes(x.size)}`) : R.fmtBytes(x.size);
    // Failed: one line, the error cut with an ellipsis; the whole error in the tooltip and read out.
    const fail = x.state === 'failed';
    return `<div class="att-c${img ? ' img' : ''}${fail ? ' fail' : ''}${busy ? ' busy' : ''}" role="listitem" data-att="${e(x.id)}"${fail ? ` aria-label="${e(x.name)}: ${e(x.error || 'Failed')}"` : ''} title="${e(x.name)}${x.size ? ' · ' + e(R.fmtBytes(x.size)) : ''}${x.local ? ' · attached where it is' : ''}${x.state === 'failed' && x.error ? '\n' + e(x.error) : ''}">` +
      `<span class="att-t" aria-hidden="true">${img ? `<img src="${x.thumb}" alt="">` : `<span class="att-g">${e(ext || 'FILE')}</span>`}${busy ? `<span class="att-ring" style="--p:${p}%"></span>` : ''}</span>` +
      `<span class="att-n"><b>${e(midName(x.name, 26))}</b><i>${e(sub)}</i></span>` +
      (x.state === 'failed' && x.retry ? `<button class="lnk att-r" type="button" data-att-retry="${e(x.id)}">Retry</button>` : '') +
      `<button class="att-x" type="button" data-att-x="${e(x.id)}" aria-label="Remove ${e(x.name)}" title="${busy ? 'Cancel upload' : 'Remove'}"></button></div>`;
  }
  function renderAtts() {
    const row = $('#composer-att'), add = $('#composer-add');
    if (!row) return;
    if (add) {
      const waits = attachWaits();
      add.hidden = !waits && (!atts.policy || composer.mode !== 'send');
      add.disabled = waits;
      add.title = waits ? 'Attachments can be added after the first message' : 'Attach Files…';
    }
    const h = atts.chips.map(chipHtml).join('') + (atts.queued ? '<div class="att-q" role="status">Sends when the upload finishes · esc cancels</div>' : '');
    if (row.dataset.html !== h) { row.innerHTML = h; row.dataset.html = h; }
    row.hidden = !atts.chips.length && !atts.queued;
  }
  function setAttachments(o) {
    atts.chips = (o && o.chips) || [];
    atts.policy = (o && o.policy) || null;
    // A waiting send goes only once the chips it waited for are ready: a list without one of them
    // (removed, or the chips of another conversation) ends the wait instead.
    if (atts.queued && !atts.queued.every(id => atts.chips.some(x => x.id === id))) atts.queued = false;
    if (atts.queued && !attsUploading()) { atts.queued = false; if (!atts.chips.some(x => x.state === 'failed')) { renderAtts(); send(); } }
    renderAtts(); renderSend();
    const ta = $('#composer-input'); if (ta) autosize(ta);
  }
  const NO_ATTACHMENTS = 'This agent takes no attachments';
  /** A refused file: read out; on touch also shown by the host (its notice). */
  function refuseFile(text) {
    announce(text);
    if (touch()) post({ type: 'attachRefused', reason: text });
  }
  /** Dropped or pasted files: checked against the limits, then their bytes to the host. */
  function attachFiles(files) {
    const pol = atts.policy;
    if (!pol) { refuseFile(NO_ATTACHMENTS); return; }
    let n = atts.chips.filter(x => x.state !== 'failed').length;
    for (const f of files) {
      if (n >= pol.maxCount) { refuseFile(`At most ${pol.maxCount} attachments per message`); break; }
      if (f.size > pol.maxBytes) { refuseFile(`${f.name || 'The file'} is larger than ${R.fmtBytes(pol.maxBytes)}: too large to attach`); continue; }
      n++;
      const r = new FileReader();
      r.onload = () => { const u = String(r.result || ''); post({ type: 'attachData', name: f.name || 'Pasted image.png', mime: f.type || null, data: u.slice(u.indexOf(',') + 1) }); };
      r.readAsDataURL(f);
    }
  }
  /** "+": the file picker; on touch a menu (Photo Library, Choose Files). */
  function addClick(btn) {
    if (!touch()) { post({ type: 'attachPick', source: 'files' }); return; }
    closeLinkMenu();
    const el = document.createElement('div');
    el.className = 'cmdm lkm';
    el.setAttribute('role', 'menu');
    el.innerHTML = `<div class="r" role="menuitem" tabindex="-1" data-src="photos"><span></span><b>Photo Library</b></div>` +
      `<div class="r" role="menuitem" tabindex="-1" data-src="files"><span></span><b>Choose Files</b></div>`;
    document.body.appendChild(el);
    const b = btn.getBoundingClientRect();
    el.style.left = Math.max(4, Math.min(b.left, innerWidth - el.offsetWidth - 4)) + 'px';
    el.style.top = Math.max(4, b.top - el.offsetHeight - 6) + 'px';
    linkMenu.el = el; linkMenu.a = null; linkMenu.token = null;
    el.addEventListener('click', e => { const r = e.target.closest('[data-src]'); if (!r) return; e.stopPropagation(); closeLinkMenu(); post({ type: 'attachPick', source: r.dataset.src }); });
  }
  // Files dragged onto the pane: the composer lights up; a drop attaches them. On touch the whole
  // pane is outlined in the agent's accent, or, when the agent takes no files, says so.
  let dragDepth = 0;
  const hasFiles = ev => !!(ev.dataTransfer && [...(ev.dataTransfer.types || [])].includes('Files'));
  function dragLit(on) {
    $('#composer').classList.toggle('drop', on && !!atts.policy);
    if (!touch()) return;
    const pane = $('#pane');
    pane.classList.toggle('drop-over', on && !!atts.policy);
    pane.classList.toggle('drop-no', on && !atts.policy);
    pane.dataset.dropReason = NO_ATTACHMENTS;
  }
  document.addEventListener('dragenter', ev => { if (!hasFiles(ev) || (!atts.policy && !touch())) return; dragDepth++; dragLit(true); });
  document.addEventListener('dragleave', ev => { if (!hasFiles(ev)) return; if (--dragDepth <= 0) { dragDepth = 0; dragLit(false); } });
  document.addEventListener('dragover', ev => {
    if (hasFiles(ev)) { ev.preventDefault(); if (ev.dataTransfer) ev.dataTransfer.dropEffect = atts.policy ? 'copy' : 'none'; return; }
    // A quote over a page with the native box: the box's draft takes it (below).
    if (quoteIntoDraft(ev)) { ev.preventDefault(); ev.dataTransfer.dropEffect = 'copy'; }
  });
  document.addEventListener('drop', ev => {
    if (!hasFiles(ev)) return;
    ev.preventDefault(); dragDepth = 0; dragLit(false);
    attachFiles([...ev.dataTransfer.files]);
  });

  // Touch: text dragged out of a transcript carries its quote; dropped in a composer (this pane's or
  // another's) it arrives as a Markdown quote. Other text drops (an @file reference from
  // Inspector › Files, text from another app) go in as typed text. With the native box (no composer in
  // the page) a quote dropped anywhere on the page goes into the box's draft; the host is told the
  // quote as the drag starts, so a drop on the box itself is one too (`quoteDrag`).
  const QUOTE_TYPE = 'application/x-yahui-quote';
  document.addEventListener('dragstart', ev => {
    if (!touch() || !ev.dataTransfer) return;
    const t = ev.target && (ev.target.nodeType === 1 ? ev.target : ev.target.parentElement);
    if (!t || t.closest('#composer')) return;
    const text = String(getSelection() || '').trim();
    if (!text) return;
    ev.dataTransfer.setData(QUOTE_TYPE, text);
    post({ type: 'quoteDrag', text });
  });
  /** A quote carried over the page goes into the native box's draft: not over one of the page's own fields. */
  function quoteIntoDraft(ev) {
    if (!touch() || !nativeBox() || !ev.dataTransfer || hasFiles(ev)) return false;
    if (![...(ev.dataTransfer.types || [])].includes(QUOTE_TYPE)) return false;
    const t = ev.target && (ev.target.nodeType === 1 ? ev.target : ev.target.parentElement);
    return !(t && t.closest('input, textarea, [contenteditable]'));
  }
  document.addEventListener('drop', ev => {
    if (!quoteIntoDraft(ev)) return;
    const text = ev.dataTransfer.getData(QUOTE_TYPE);
    if (!text) return;
    ev.preventDefault();
    dropIntoDraft(text, true);
  });
  document.addEventListener('drop', ev => {
    if (!touch() || !ev.dataTransfer || hasFiles(ev)) return;
    const ta = $('#composer-input');
    const t = ev.target && (ev.target.nodeType === 1 ? ev.target : ev.target.parentElement);
    if (!ta || !t || !t.closest('#composer')) return;
    const text = ev.dataTransfer.getData(QUOTE_TYPE);
    if (!text) return;
    ev.preventDefault();
    insertQuote(ta, text);
  });
  /** Text into the native box's draft, at its end: a quote as a Markdown quote. The box takes the keyboard. */
  function dropIntoDraft(text, quote) {
    if (!nativeBox() || locked() || composer.mode !== 'send') return;
    const add = quote ? R.quoteText(text) : String(text);
    const lead = !draft ? '' : !quote ? (/\s$/.test(draft) ? '' : ' ') : draft.endsWith('\n\n') ? '' : draft.endsWith('\n') ? '\n' : '\n\n';
    draft = draft + lead + add;
    saveDraft(); cmd.sel = 0; cmd.chipMenu = null; renderMenu(); renderSend();
    native.focus++;
    syncNative();
  }
  // One of the page's own fields (a card's answer, an edit) takes or leaves the keyboard on touch: the host
  // keeps which chat holds it (the native box says so for itself).
  const pageField = el => !!(el && el.closest && el.closest('input, textarea, [contenteditable]'));
  document.addEventListener('focusin', ev => { if (touch() && pageField(ev.target)) post({ type: 'pageKeyboard', on: true }); });
  document.addEventListener('focusout', ev => { if (touch() && pageField(ev.target) && !pageField(ev.relatedTarget)) post({ type: 'pageKeyboard', on: false }); });
  /** `text` as a Markdown quote at the field's caret (its end when it is not focused), then a blank line. */
  function insertQuote(ta, text) {
    const at = document.activeElement === ta ? ta.selectionStart : ta.value.length;
    const before = ta.value.slice(0, at);
    const lead = !before ? '' : before.endsWith('\n\n') ? '' : before.endsWith('\n') ? '\n' : '\n\n';
    ta.focus();
    ta.setRangeText(lead + R.quoteText(text), at, at, 'end');
    ta.dispatchEvent(new Event('input', { bubbles: true }));
  }

  // ----------------------------------------------------------------
  // The image viewer: an image of the conversation over the pane, fit to it; zoom
  // (pinch, ⌘+ ⌘−, a double click toggles fit ↔ 100 %), pan by dragging, ← → through the
  // conversation's images, Esc or a click outside closes. The full image comes through the host's
  // controlled read (a body by reference, or an attachment's own path), never a URL.

  const iv = { open: false, list: [], i: 0, scale: 1, fit: 1, x: 0, y: 0, natural: null, key: null };
  /** The images of the conversation the tapped thumbnail is in (the sub-agent panel's, else the
   * pane's), in the order the pane draws them (render.js imageList), and the tapped one's index. */
  function imagesAt(key, el) {
    const inChild = !!(el && el.closest && el.closest('#child'));
    const s = inChild ? child.store : store;
    const list = R.imageList(s.items, ctxFor(s));
    // The same image drawn twice (an attachment and a Markdown image of it): the n-th drawn is the n-th listed.
    const same = [...list.keys()].filter(j => list[j].ref.id + '@' + list[j].ref.version === key);
    let n = 0;
    if (el && same.length > 1) {
      const root = inChild ? $('#child') : document;
      const drawn = [...root.querySelectorAll('.yx-thumb[data-act="img"]')].filter(x => x.dataset.target === key && (inChild || !x.closest('#child')));
      n = Math.max(0, Math.min(same.length - 1, drawn.indexOf(el)));
    }
    return { list, index: same.length ? same[n] : -1, child: inChild };
  }
  function openImage(key, el) {
    const at = imagesAt(key, el);
    if (at.index < 0) return;
    // A host with its own image viewer (iOS: native paging with zoom): it gets the list and the
    // tapped index, and reads each image itself through the same controlled reads as `readContent`.
    if (document.documentElement.dataset.imageViewer === 'native') {
      post({ type: 'openImages', index: at.index, child: at.child,
        images: at.list.map(x => ({ id: x.ref.id, version: x.ref.version, size: x.ref.size || 0, mime: x.ref.mime || null, name: x.name, path: x.path })) });
      return;
    }
    iv.list = at.list;
    iv.i = at.index;
    iv.open = true;
    let ov = $('#imgview');
    if (!ov) {
      ov = document.createElement('div');
      ov.id = 'imgview'; ov.className = 'imgv'; ov.setAttribute('role', 'dialog'); ov.setAttribute('aria-modal', 'true');
      ov.innerHTML = '<div class="imgv-st"><img alt=""></div><div class="imgv-bar"><span class="imgv-n"></span><span class="sp"></span>' +
        '<button type="button" class="imgv-b" data-iv="prev" aria-label="Previous image" title="Previous (←)">‹</button>' +
        '<button type="button" class="imgv-b" data-iv="next" aria-label="Next image" title="Next (→)">›</button>' +
        '<button type="button" class="imgv-b" data-iv="share" aria-label="Share image" title="Share" hidden>⇪</button>' +
        '<button type="button" class="imgv-b" data-iv="close" aria-label="Close" title="Close (esc)">×</button></div>';
      document.body.appendChild(ov);
      wireImageViewer(ov);
    }
    ov.hidden = false;
    ov.querySelector('[data-iv="share"]').hidden = !touch();
    showImage();
    ov.focus && ov.focus();
  }
  function closeImage() { iv.open = false; const ov = $('#imgview'); if (ov) { ov.hidden = true; ov.querySelector('img').removeAttribute('src'); } }
  function showImage() {
    const x = iv.list[iv.i], ov = $('#imgview');
    if (!x || !ov) return;
    iv.key = x.ref.id + '@' + x.ref.version;
    ov.querySelector('.imgv-n').textContent = `${x.name} · ${iv.i + 1} of ${iv.list.length}`;
    ov.querySelector('[data-iv="prev"]').disabled = iv.i === 0;
    ov.querySelector('[data-iv="next"]').disabled = iv.i >= iv.list.length - 1;
    const img = ov.querySelector('img');
    img.alt = x.name;
    let st = contentOf(x.ref);
    // Too large for a thumbnail: the viewer reads it whole.
    if (st && st.tooLarge) { contents.delete(ckey(x.ref)); st = null; }
    // A smaller copy of an image this device sent: shown until the file read whole replaces it.
    if (st && st.preview && !st.loading) readWhole(x.ref, st);
    if (st && st.dataUrl) { if (img.getAttribute('src') !== st.dataUrl) { iv.natural = null; img.src = st.dataUrl; } }
    else { img.removeAttribute('src'); renderingKey = null; requestContent(x.ref, 'imgview', 'image'); }
  }
  function layoutImage() {
    const ov = $('#imgview'), img = ov && ov.querySelector('img');
    if (!img || !iv.natural) return;
    const st = ov.querySelector('.imgv-st').getBoundingClientRect();
    iv.fit = Math.min(1, st.width / iv.natural.w, st.height / iv.natural.h);
    img.style.width = iv.natural.w + 'px'; img.style.height = iv.natural.h + 'px';
    img.style.transform = `translate(${iv.x}px, ${iv.y}px) scale(${iv.scale})`;
    ov.classList.toggle('zoomed', iv.scale > iv.fit + 0.001);
  }
  function zoomTo(s, cx, cy) {
    const ov = $('#imgview'), r = ov.querySelector('.imgv-st').getBoundingClientRect();
    const ns = Math.max(iv.fit * 0.5, Math.min(8, s));
    if (cx != null) { const k = ns / iv.scale; const ox = cx - r.left - r.width / 2, oy = cy - r.top - r.height / 2; iv.x = ox - (ox - iv.x) * k; iv.y = oy - (oy - iv.y) * k; }
    iv.scale = ns;
    if (ns <= iv.fit + 0.001) { iv.x = 0; iv.y = 0; }
    layoutImage();
  }
  function stepImage(d) { const j = iv.i + d; if (j < 0 || j >= iv.list.length) return; iv.i = j; iv.x = iv.y = 0; showImage(); }
  function wireImageViewer(ov) {
    ov.tabIndex = -1;
    const img = ov.querySelector('img');
    img.addEventListener('load', () => { iv.natural = { w: img.naturalWidth, h: img.naturalHeight }; iv.x = iv.y = 0; layoutImage(); iv.scale = iv.fit; layoutImage(); });
    ov.addEventListener('click', ev => {
      const b = ev.target.closest('[data-iv]');
      if (b) { const k = b.dataset.iv; if (k === 'close') closeImage(); else if (k === 'prev') stepImage(-1); else if (k === 'next') stepImage(1); else if (k === 'share') imageAction('imageShare'); return; }
      if (ev.target === ov || ev.target.classList.contains('imgv-st')) closeImage();
    });
    ov.addEventListener('dblclick', ev => { if (ev.target === img) zoomTo(iv.scale > iv.fit + 0.001 ? iv.fit : 1, ev.clientX, ev.clientY); });
    ov.addEventListener('wheel', ev => {
      ev.preventDefault();
      if (ev.ctrlKey || ev.metaKey) zoomTo(iv.scale * Math.exp(-ev.deltaY / 200), ev.clientX, ev.clientY);
      else if (iv.scale > iv.fit) { iv.x -= ev.deltaX; iv.y -= ev.deltaY; layoutImage(); }
    }, { passive: false });
    // Safari's trackpad pinch.
    let g0 = 1;
    ov.addEventListener('gesturestart', ev => { ev.preventDefault(); g0 = iv.scale; });
    ov.addEventListener('gesturechange', ev => { ev.preventDefault(); zoomTo(g0 * ev.scale, ev.clientX, ev.clientY); });
    let drag = null;
    img.addEventListener('pointerdown', ev => { if (ev.pointerType === 'touch') return; drag = { x: ev.clientX - iv.x, y: ev.clientY - iv.y }; img.setPointerCapture(ev.pointerId); });
    img.addEventListener('pointermove', ev => { if (drag && iv.scale > iv.fit) { iv.x = ev.clientX - drag.x; iv.y = ev.clientY - drag.y; layoutImage(); } });
    img.addEventListener('pointerup', () => { drag = null; });
    // Touch: pinch, double tap, a swipe sideways steps, a swipe down closes.
    let t = null, lastTap = 0;
    ov.addEventListener('touchstart', ev => {
      const a = ev.touches;
      if (a.length === 2) t = { pinch: Math.hypot(a[0].clientX - a[1].clientX, a[0].clientY - a[1].clientY), s: iv.scale };
      else if (a.length === 1) {
        const now = Date.now();
        if (now - lastTap < 300 && ev.target === img) { zoomTo(iv.scale > iv.fit + 0.001 ? iv.fit : Math.max(1, iv.fit * 2.5), a[0].clientX, a[0].clientY); lastTap = 0; t = null; return; }
        lastTap = now;
        t = { x: a[0].clientX, y: a[0].clientY, ox: iv.x, oy: iv.y };
      }
    }, { passive: true });
    ov.addEventListener('touchmove', ev => {
      const a = ev.touches;
      if (!t) return;
      ev.preventDefault();
      if (t.pinch && a.length === 2) zoomTo(t.s * Math.hypot(a[0].clientX - a[1].clientX, a[0].clientY - a[1].clientY) / t.pinch, (a[0].clientX + a[1].clientX) / 2, (a[0].clientY + a[1].clientY) / 2);
      else if (!t.pinch && a.length === 1 && iv.scale > iv.fit + 0.001) { iv.x = t.ox + a[0].clientX - t.x; iv.y = t.oy + a[0].clientY - t.y; layoutImage(); }
      else if (!t.pinch && a.length === 1) { t.dx = a[0].clientX - t.x; t.dy = a[0].clientY - t.y; ov.querySelector('.imgv-st').style.transform = `translate(${t.dx > 0 && Math.abs(t.dy) > Math.abs(t.dx) ? 0 : t.dx}px, ${Math.max(0, t.dy)}px)`; }
    }, { passive: false });
    ov.addEventListener('touchend', () => {
      const st = ov.querySelector('.imgv-st'); st.style.transform = '';
      if (t && !t.pinch && iv.scale <= iv.fit + 0.001) {
        if ((t.dy || 0) > 90 && Math.abs(t.dy) > Math.abs(t.dx || 0)) closeImage();
        else if ((t.dx || 0) < -60) stepImage(1);
        else if ((t.dx || 0) > 60) stepImage(-1);
      }
      t = null;
    });
    ov.addEventListener('keydown', ev => {
      if (ev.key === 'Escape') { ev.preventDefault(); ev.stopPropagation(); closeImage(); }
      else if (ev.key === 'ArrowLeft') stepImage(-1);
      else if (ev.key === 'ArrowRight') stepImage(1);
      else if ((ev.metaKey || ev.ctrlKey) && (ev.key === '=' || ev.key === '+')) { ev.preventDefault(); zoomTo(iv.scale * 1.25); }
      else if ((ev.metaKey || ev.ctrlKey) && ev.key === '-') { ev.preventDefault(); zoomTo(iv.scale / 1.25); }
      else if ((ev.metaKey || ev.ctrlKey) && ev.key === '0') { ev.preventDefault(); zoomTo(iv.fit); }
    });
    // Its context menu: Copy Image, Save As…, Show in Finder (an attachment on this Mac).
    ov.addEventListener('contextmenu', ev => {
      if (ev.target !== img) return;
      ev.preventDefault();
      closeLinkMenu();
      const x = iv.list[iv.i];
      const el = document.createElement('div');
      el.className = 'cmdm lkm'; el.setAttribute('role', 'menu');
      el.innerHTML = `<div class="r" role="menuitem" tabindex="-1" data-ia="imageCopy"><span></span><b>Copy Image</b></div>` +
        `<div class="r" role="menuitem" tabindex="-1" data-ia="imageSave"><span></span><b>Save As…</b></div>` +
        (x && x.path && meta.machineLocal ? `<div class="r" role="menuitem" tabindex="-1" data-ia="imageReveal"><span></span><b>Show in Finder</b></div>` : '');
      document.body.appendChild(el);
      el.style.left = Math.max(4, Math.min(ev.clientX, innerWidth - el.offsetWidth - 4)) + 'px';
      el.style.top = Math.max(4, Math.min(ev.clientY, innerHeight - el.offsetHeight - 4)) + 'px';
      linkMenu.el = el; linkMenu.a = null; linkMenu.token = null;
      el.addEventListener('click', e => { const r = e.target.closest('[data-ia]'); if (!r) return; e.stopPropagation(); closeLinkMenu(); imageAction(r.dataset.ia); });
    });
  }
  function imageAction(kind) {
    const x = iv.list[iv.i], st = x && contentOf(x.ref);
    if (!x) return;
    post({ type: kind, name: x.name, path: x.path, dataUrl: kind === 'imageReveal' ? null : st && st.dataUrl });
  }
  window.addEventListener('resize', () => { if (iv.open) { layoutImage(); if (iv.scale < iv.fit) zoomTo(iv.fit); } });

  // ----------------------------------------------------------------
  // The `/` menu, the command warning and the model / effort chips
  // (commands.js holds the logic; this draws it).

  function canSet() { return ((store.header.capabilities || {}).available || []).includes('setting.set'); }
  function canType() { return composer.mode === 'send' && !!composer.canSend && !dialogOpen(); }
  function chipFor(cat) { const l = chipLaunch(); return C.chip(cat, store.header.info || {}, store.header.live || null, cmd.list, l && l.settings); }
  /** The conversation shows a setting of its own. */
  function ownSettings() { return !!(((store.header.live || {}).settings || []).length || ((store.header.info || {}).settings || []).length); }
  /** The launch the chips and "+" stand on: the pane's, else the one handed over (`heldLaunch`) until the
   * conversation shows a setting of its own. */
  function chipLaunch() {
    if (heldLaunch && !launch && ownSettings()) heldLaunch = null;
    return launch || heldLaunch;
  }
  /** "+" off in its place: a ready launch and no setting of the conversation shown yet (not on a device that only views). */
  function attachWaits() {
    const l = chipLaunch();
    return !atts.policy && !meta.readOnly && !!l && l.state === 'ready' && !ownSettings();
  }
  /** The model as the chips have it now: asked (pending), confirmed or asked unconfirmed, else the agent's reading. */
  function modelNow() {
    for (const x of [cmd.busy, cmd.confirmed, cmd.unconfirmed]) if (x && x.category === 'model') return x.value;
    const m = chipFor('model');
    return m && m.value;
  }
  /** What a chip's click does now; the effort chip offers only the efforts of that model (`efforts`). */
  function chipAct(cat, can) {
    return C.chipAction(chipFor(cat), can, canType(), cat === 'effort' ? C.efforts(cmd.list, modelNow()) : undefined);
  }
  /** An option's label (the value when it has none). */
  function optionLabel(ch, value) {
    const o = ch && ch.choices && (ch.choices.options || []).find(x => x.value === value);
    return (o && o.label) || value;
  }
  // Design, Config changes: the chip is the state. Pending: the asked value with a spinner.
  // Failed: back on the observed value, outlined for settle-linger (the line below gives the
  // reason). Not confirmed: "~" before the asked value; the tooltip says when it was asked.
  // Confirmed: the value the agent was seen on, until its reading shows it (or moves).
  function chipsHtml(model, effort) {
    const e = R.esc;
    // The value in its own box (`.cv`), which gives way when the chips have no room (chat.css).
    return chipStates(model, effort).map(({ cat, label, title, busy, failed, unk, act }) =>
      `<button type="button" class="chip${busy ? ' pend' : ''}${failed ? ' fail' : ''}${unk ? ' unk' : ''}${act.kind === 'none' ? ' off' : ''}" data-chip="${cat}" title="${e(title)}"` +
        `${act.kind === 'none' ? ' disabled' : ''} aria-haspopup="${act.kind === 'menu' ? 'menu' : 'false'}"${busy ? ' aria-busy="true"' : ''}><span class="cv">${e(label)}</span></button>`).join('');
  }
  /** The chips as they are now (the web composer's and the native box's): [{cat, label, title, busy, failed, unk, act}]. */
  function chipStates(model, effort) {
    return ['model', 'effort'].map(cat => {
      const ch = chipFor(cat);
      const raw = cat === 'model' ? model : effort;
      if (!ch && !raw) return null;
      let label = ch ? ch.label : raw;
      let act = chipAct(cat, canSet() && composer.mode === 'send');
      const busy = cmd.busy && cmd.busy.category === cat;
      if (ch && !C.drawn(ch, act, busy)) return null;
      const failed = !busy && cmd.failed && cmd.failed.category === cat;
      // Not confirmed until the agent shows the asked value (or another pick replaces it).
      if (cmd.unconfirmed && cmd.unconfirmed.category === cat && ch && ch.value === cmd.unconfirmed.value) cmd.unconfirmed = null;
      const unk = !busy && !failed && cmd.unconfirmed && cmd.unconfirmed.category === cat;
      // Confirmed: shown until the reading names the observed value, or changes from what it was.
      if (cmd.confirmed && cmd.confirmed.category === cat) {
        const seen = ch && (C.option(ch.choices, cmd.confirmed.value) || { value: cmd.confirmed.value }).value;
        if (!ch || ch.value !== cmd.confirmed.was || ch.value === seen) cmd.confirmed = null;
      }
      const done = !busy && !failed && !unk && cmd.confirmed && cmd.confirmed.category === cat;
      let title = act.kind === 'menu' ? `Change ${cat === 'model' ? 'the model' : 'the effort'}${act.note ? ' · ' + act.note.toLowerCase() : ' for this session'}` :
        act.kind === 'terminal' ? `Choose in ${meta.agentName}'s own picker (${act.command}) in the terminal` :
        act.fixed ? 'Not adjustable for this model' : (cat === 'model' ? 'Model' : 'Effort');
      title += ch && ch.from === 'screen' ? ` · as ${meta.agentName} shows it now` : '';
      if (busy) { label = optionLabel(ch, cmd.busy.value); title = `Asked for ${label} · waiting for ${meta.agentName} to confirm`; }
      else if (failed) title = `Still on ${label}`;
      else if (unk) { label = optionLabel(ch, cmd.unconfirmed.value); title = `Asked ${R.fmtTime(cmd.unconfirmed.at)} · ${meta.agentName} hasn't reported it yet · not confirmed`; }
      else if (done) {
        const o = C.option(ch && ch.choices, cmd.confirmed.value);
        label = (o && (o.label || o.value)) || cmd.confirmed.value;
        if (o && act.kind === 'menu') act = Object.assign({}, act, { current: o.value });
      }
      return { cat, label, title, busy: !!busy, failed: !!failed, unk: !!unk, act };
    }).filter(Boolean);
  }
  function chipClick(cat) {
    if (cmd.busy) return;
    const act = chipAct(cat, canSet() && composer.mode === 'send');
    if (act.kind === 'menu') {
      const open = cmd.chipMenu !== cat;
      cmd.chipMenu = open ? cat : null;
      cmd.chipQuery = '';
      cmd.chipSel = Math.max(0, act.options.findIndex(o => o.value === act.current));
      // One popup at a time: the `/` menu closes for its word, as Esc closes it.
      if (open && menuState()) cmd.closedFor = draft;
      renderMenu();
    } else if (act.kind === 'terminal') {
      // The agent's own picker: its command is typed and the terminal shown.
      post({ type: 'pickerInTerminal', text: act.command });
    }
  }
  function chooseSetting(cat, value) {
    cmd.chipMenu = null; cmd.note = null; cmd.busy = { category: cat, value };
    if (cmd.failed && cmd.failed.category === cat) cmd.failed = null;
    if (cmd.unconfirmed && cmd.unconfirmed.category === cat) cmd.unconfirmed = null;
    if (cmd.confirmed && cmd.confirmed.category === cat) cmd.confirmed = null;
    post({ type: 'setSetting', category: cat, value });
    renderComposer();
  }
  function menuState() { return composer.mode === 'send' && !locked() ? C.menu(draft, cmd.list, cmd.closedFor) : null; }
  /** Whether a popup (a chip's menu, the `/` menu) is open. */
  function popupOpen() { return !!cmd.chipMenu || !!menuState(); }
  /** Closes every popup (Esc, a click outside them, the web view losing the keyboard or a click
   *  elsewhere in the window: native calls `yahuiChat.dismissPopups()`). The `/` menu stays
   *  closed for the word it was open on, as Esc did. Returns whether one was open. */
  function dismissPopups() {
    const menu = closeLinkMenu(), bd = closeCtxPop();
    const was = popupOpen();
    if (!was) return menu || bd;
    cmd.chipMenu = null;
    if (menuState()) cmd.closedFor = draft;
    renderMenu();
    return true;
  }
  function insertCommand(c) {
    const ta = $('#composer-input');
    draft = C.insertion(c);
    // A command without arguments is complete: Enter sends it next.
    cmd.closedFor = c.argument_hint ? null : draft;
    if (ta) { ta.value = draft; autosize(ta); ta.focus(); ta.setSelectionRange(draft.length, draft.length); }
    else if (nativeBox()) native.focus++;
    saveDraft(); renderMenu(); renderSend();
  }
  function menuKey(ev) {
    if (imeKey(ev)) return false;
    if (cmd.chipMenu) {
      const opts = chipRows(chipAct(cmd.chipMenu, canSet()));
      if ((ev.key === 'ArrowDown' || ev.key === 'ArrowUp') && !ev.metaKey && !ev.altKey && !ev.ctrlKey) { ev.preventDefault(); cmd.chipSel = (cmd.chipSel + (ev.key === 'ArrowDown' ? 1 : opts.length - 1)) % Math.max(1, opts.length); renderMenu(); return true; }
      if (ev.key === 'Enter' && opts[cmd.chipSel]) { ev.preventDefault(); chooseSetting(cmd.chipMenu, opts[cmd.chipSel].value); return true; }
      return false;
    }
    const m = menuState();
    if (!m) return false;
    const n = m.rows.length;
    if (!n) return false;
    if ((ev.key === 'ArrowDown' || ev.key === 'ArrowUp') && !ev.metaKey && !ev.altKey && !ev.ctrlKey) { ev.preventDefault(); cmd.sel = (cmd.sel + (ev.key === 'ArrowDown' ? 1 : n - 1)) % n; renderMenu(); return true; }
    if ((ev.key === 'Enter' && !ev.shiftKey) || ev.key === 'Tab') { ev.preventDefault(); insertCommand(m.rows[Math.min(cmd.sel, n - 1)].c); return true; }
    return false;
  }
  function renderMenu() {
    renderChipMenu();
    const el = $('#cmdmenu');
    if (!el) return;
    const e = R.esc;
    let h = '';
    const m = menuState();
    if (m) {
      if (m.loading) h += `<div class="cmdm"><div class="empty2"><span class="yx-spin" style="width:9px;height:9px;display:inline-block;vertical-align:-1px"></span> Loading commands from ${e(meta.agentName)}…</div></div>`;
      else if (m.unlisted) h += `<div class="cmdm"><div class="empty2">${e(meta.agentName)}'s commands aren't listed here. Type it and press ↩; it's sent as typed.</div></div>`;
      else if (m.empty) h += `<div class="cmdm"><div class="empty2">No commands match "${e(draft.trim())}". It's sent as typed.</div></div>`;
      else {
        h += `<div class="cmdm" role="listbox" aria-label="Commands">`;
        m.rows.forEach((r, i) => {
          const c = r.c, name = c.text;
          const sig = name[0], body = name.slice(1);
          const b = r.at >= 0 && r.len ? `${e(sig + body.slice(0, r.at))}<mark>${e(body.slice(r.at, r.at + r.len))}</mark>${e(body.slice(r.at + r.len))}` : e(name);
          const kind = c.origin === 'skill' ? 'k-skill' : 'k-slash';
          const tag = c.behavior === 'session_change' ? 'new session' : c.behavior === 'picker' || c.behavior === 'terminal_answer' ? 'terminal' : '';
          h += `<div class="r${i === Math.min(cmd.sel, m.rows.length - 1) ? ' on' : ''}" role="option" data-cmd="${i}" title="${e(C.provenance(c))}"><span class="ki ${kind}"></span><b>${b}</b>` +
            `<small>${c.argument_hint ? `<i>${e(c.argument_hint)}</i> · ` : ''}${e(c.description || '')}</small><span class="src">${e(tag)}</span></div>`;
        });
        h += `<div class="ft"><span>↑↓ choose</span><span class="sp" style="flex:1"></span><span>↩ insert</span><span>esc close</span></div></div>`;
      }
    } else {
      // A command in the box: what it will do that the chat cannot show (it stays while a chip's menu is open).
      const w = canType() ? C.warning(draft, cmd.list, meta.agentName) : null;
      if (w) h += `<div class="tb warn hint cmdwarn" role="status" data-kind="${w.kind}"><span class="ki g-term"></span><b>${e(w.text)}</b><span class="sp"></span>${w.terminal ? '<a class="lnk" data-act="open-terminal">Open terminal</a>' : ''}</div>`;
    }
    if (cmd.note) h += `<div class="unkb bad" role="status"><b>${e(cmd.note.text)}</b>${cmd.note.terminal ? '<a class="lnk" data-act="open-terminal">Open terminal</a>' : ''}<a class="lnk" data-act="dismiss-setting">Dismiss</a></div>`;
    // Drawn on every composer update (patches while paging): touch the DOM only when it changed.
    if (el.dataset.html !== h) {
      el.innerHTML = h; el.dataset.html = h;
      // Every match is listed; the menu scrolls, and a new selection is kept in view.
      const on = el.querySelector('.cmdm .r.on');
      if (on) on.scrollIntoView({ block: 'nearest' });
    }
  }
  // A chip's menu is a popup over the list, not a part of the dock: opening, filtering and closing it leave the
  // list, its reading position and the composer where they are. It hangs from its chip, above the composer
  // (placeChipMenu, chat.css). Drawn in its parts, so its filter keeps its caret while the rows change.
  const chipEl = $('#chipmenu');
  /** The options a chip's menu shows: those its filter keeps (a list long enough to take one), else all. */
  function chipRows(act) { return act.filter ? C.filterOptions(act.options, cmd.chipQuery) : (act.options || []); }
  /** The row highlighted after the filter changed: the first one kept, or the current value with no filter. */
  function chipSelFor(act) {
    const rows = chipRows(act);
    return cmd.chipQuery.trim() ? 0 : Math.max(0, rows.findIndex(o => o.value === act.current));
  }
  function renderChipMenu() {
    const had = chipEl.contains(document.activeElement);
    const cat = cmd.chipMenu, act = cat ? chipAct(cat, canSet()) : null;
    if (!act || act.kind !== 'menu') {
      // Closed, or nothing can be chosen now: no menu; the keyboard back to the composer if it was in it.
      cmd.chipMenu = null;
      if (chipEl.firstChild) { chipEl.innerHTML = ''; if (had) focusComposer(); }
      return;
    }
    const e = R.esc, ch = chipFor(cat), name = cat === 'model' ? 'Model' : 'Effort';
    const rows = chipRows(act);
    cmd.chipSel = Math.min(cmd.chipSel, Math.max(0, rows.length - 1));
    let m = chipEl.firstElementChild;
    const fresh = !m || m.dataset.cat !== cat || m.dataset.filter !== String(!!act.filter);
    if (fresh) {
      chipEl.innerHTML = `<div class="cmdm chipm" data-cat="${cat}" data-filter="${!!act.filter}"><h6></h6>` +
        `<div class="chipm-l" id="chipmenu-list" role="menu" aria-label="${name}"></div>` +
        (act.filter ? '<input class="chipf" id="chipmenu-filter" type="text" placeholder="Filter" aria-label="Filter" aria-controls="chipmenu-list" autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false">' : '') +
        '<div class="dflt" hidden></div><div class="ft"></div></div>';
      m = chipEl.firstElementChild;
      const f = m.querySelector('.chipf');
      if (f) {
        f.addEventListener('input', () => { cmd.chipQuery = f.value; cmd.chipSel = chipSelFor(chipAct(cmd.chipMenu, canSet())); renderChipMenu(); });
        // Arrows, Enter (menuKey) and Esc (dismissPopups) as from the composer; Tab stays in the filter.
        f.addEventListener('keydown', ev => { if (!menuKey(ev) && ev.key === 'Tab') ev.preventDefault(); });
      }
    }
    const put = (el, html) => { if (el.dataset.html !== html) { el.innerHTML = html; el.dataset.html = html; } };
    const list = m.querySelector('.chipm-l'), f = m.querySelector('.chipf'), d = m.querySelector('.dflt');
    // `scope: default`: a choice also becomes the agent's default for new sessions. Said in a line of its own
    // next to where the choice is made (by the filter and the footer), not in the heading.
    put(m.querySelector('h6'), act.note ? name : `${name} for this session`);
    d.hidden = !act.note; d.textContent = act.note || '';
    put(list, rows.length ? rows.map((o, i) => {
      const cur = o.value === act.current;
      return `<div class="r${i === cmd.chipSel ? ' on' : ''}" id="chipmenu-r${i}" role="menuitemradio" aria-checked="${cur}" data-setting="${e(o.value)}" data-i="${i}"><span class="ki ${cur ? 'g-check' : ''}"></span>` +
        `<b>${e(o.label || o.value)}</b><small>${e(o.description || (o.label ? o.value : ''))}</small></div>`;
    }).join('') : `<div class="empty2">No ${name.toLowerCase()} matches "${e(cmd.chipQuery.trim())}"</div>`);
    const src = ch && ch.choices && ch.choices.source, unknown = ch && ch.choices && ch.choices.unknown;
    put(m.querySelector('.ft'), `<span>${e(src ? 'From ' + src : '')}${unknown ? ' · ' + e(unknown) : ''}</span><span class="sp"></span><span>↩ choose</span><span>esc close</span>`);
    const on = list.querySelector('.r.on');
    if (f) { if (on) f.setAttribute('aria-activedescendant', on.id); else f.removeAttribute('aria-activedescendant'); }
    if (!placeChipMenu(fresh)) return;
    // The highlighted row in view: the list scrolls, nothing else does.
    if (on) {
      const lb = list.getBoundingClientRect(), rb = on.getBoundingClientRect();
      if (rb.top < lb.top) list.scrollTop -= css(lb.top - rb.top);
      else if (rb.bottom > lb.bottom) list.scrollTop += css(rb.bottom - lb.bottom);
    }
    // The keyboard: into the filter when a menu with one opens (on touch only when it is tapped, as a search field);
    // back to the composer when it was in the menu and has nowhere to be now.
    if (fresh && f && !touch()) f.focus({ preventScroll: true });
    else if (had && !chipEl.contains(document.activeElement)) focusComposer();
  }
  /** Hangs the open chip's menu from its chip, over the composer's top: its right edge at the chip's, or further
   *  right (up to the composer's) where it would otherwise pass the composer's left edge; no wider than the
   *  composer, no higher than the room above it. `lock` (opened): its width stays what all its options take
   *  while the filter narrows them. Its chip gone (the composer read-only): closed, and false. */
  function placeChipMenu(lock) {
    const m = chipEl.firstElementChild, box = $('#composer');
    const chip = m && box && box.querySelector(`[data-chip="${cmd.chipMenu}"]`);
    if (!chip) { if (m) { cmd.chipMenu = null; renderChipMenu(); } return false; }
    const pr = $('#pane').getBoundingClientRect(), cb = box.getBoundingClientRect(), hb = chip.getBoundingClientRect();
    const s = chipEl.style;
    // Measured against the whole pane's width, then moved to its place.
    s.right = '0px';
    s.bottom = css(pr.bottom - cb.top) + 'px';
    s.setProperty('--chipm-room-w', Math.max(0, css(cb.width)) + 'px');
    s.setProperty('--chipm-room-h', Math.max(0, css(cb.top - pr.top)) + 'px');
    if (lock) { m.style.width = ''; m.style.width = css(m.getBoundingClientRect().width) + 'px'; }
    const w = m.getBoundingClientRect().width;
    s.right = css(pr.right - Math.min(cb.right, Math.max(hb.right, cb.left + w))) + 'px';
    return true;
  }
  window.addEventListener('resize', () => { if (cmd.chipMenu) placeChipMenu(); });
  // The pointer moves a chip menu's highlight too; a press on a row chooses it. A press anywhere in the menu but
  // its filter leaves the keyboard where it is.
  chipEl.addEventListener('mousemove', ev => {
    const r = ev.target.closest('[data-setting]');
    if (r && cmd.chipMenu && +r.dataset.i !== cmd.chipSel) { cmd.chipSel = +r.dataset.i; renderChipMenu(); }
  });
  chipEl.addEventListener('mousedown', ev => {
    if (ev.target.closest('.chipf')) return;
    ev.preventDefault();
    const r = ev.target.closest('[data-setting]');
    if (r && cmd.chipMenu) chooseSetting(cmd.chipMenu, r.dataset.setting);
  });
  // The pointer moves the menu's selection: one highlight for the keyboard and the mouse.
  $('#cmdmenu').addEventListener('mousemove', ev => {
    const r = ev.target.closest('[data-cmd]');
    if (r && +r.dataset.cmd !== cmd.sel) { cmd.sel = +r.dataset.cmd; renderMenu(); }
  });
  // Esc closes a popup wherever the keyboard is in the page; a press outside a popup closes it
  // (a chip's own press toggles its menu, so chips are not "outside").
  document.addEventListener('keydown', ev => {
    if (ev.key === 'Escape' && !ev.isComposing && dismissPopups()) { ev.preventDefault(); ev.stopImmediatePropagation(); }
  }, true);
  // A click too: an accessibility press (VoiceOver, input tools) sends `click` without a pointer press.
  const outsidePress = ev => {
    if (!popupOpen()) return;
    const t = ev.target;
    if (t.closest && (t.closest('#cmdmenu .cmdm') || t.closest('#chipmenu') || t.closest('[data-chip]'))) return;
    dismissPopups();
  };
  document.addEventListener('pointerdown', outsidePress, true);
  document.addEventListener('click', outsidePress, true);
  window.addEventListener('blur', () => { dismissPopups(); });
  $('#cmdmenu').addEventListener('mousedown', ev => {
    const r = ev.target.closest('[data-cmd]');
    if (!r) return;
    ev.preventDefault();
    const m = menuState();
    if (m && m.rows[+r.dataset.cmd]) insertCommand(m.rows[+r.dataset.cmd].c);
  });

  // ----------------------------------------------------------------
  // Elapsed times and countdowns tick in place (no re-layout).

  // The live state as last received while its activity is stale (`activity.freshness`: the source's word, or the
  // client's while no hub reaches the machine, 03.03 §8 "Unreachable"): nothing that draws the agent as working
  // moves. Spinners and tickers stop (chat.css `.stale`); elapsed times count only to when it went stale.
  let staleSince = null;
  function markStale() {
    const a = store.header.live && store.header.live.activity;
    const stale = !!a && a.freshness === 'stale';
    if (!stale) staleSince = null;
    else if (staleSince == null) staleSince = Date.now();
    document.getElementById('pane').classList.toggle('stale', stale);
  }

  function tickElapsed(root) {
    const now = Date.now();
    for (const el of root.querySelectorAll('[data-elapsed]')) {
      const t = Date.parse(el.dataset.elapsed);
      if (isNaN(t)) continue;
      const ms = (staleSince != null ? staleSince : now) - t;
      el.textContent = el.dataset.fmt === 'dur' ? P.fmtDur(ms) : R.fmtClock(ms);
    }
    for (const el of root.querySelectorAll('[data-until]')) {
      const t = Date.parse(el.dataset.until);
      if (isNaN(t)) continue;
      el.textContent = R.fmtClock(Math.max(0, t - now));
      // A countdown whose end changes what the dock says (the limit banner's "about to continue"): drawn again.
      if (t <= now && el.dataset.redraw != null) schedule(true);
    }
    // Words drawn once a time had passed (the limit banner's "about to continue"): the device's clock gone back
    // before it, drawn again (the countdown comes back).
    for (const el of root.querySelectorAll('[data-passed]')) {
      const t = Date.parse(el.dataset.passed);
      if (!isNaN(t) && t > now) schedule(true);
    }
  }
  // Message times say the time alone for today's messages and add the date for older ones; a row
  // keeps what it drew, so when the local date changes (the app left open overnight) they are drawn
  // again.
  let today = new Date().toDateString();
  setInterval(() => {
    if (document.hidden) return;
    tickElapsed(host); tickElapsed(dockEl);
    const d = new Date().toDateString();
    if (d !== today) { today = d; if (meta.showMessageTimes) { list.invalidateAll(); schedule(); } }
  }, 1000);

  // Mermaid diagrams: shared with the file viewer (diagrams.js).
  const drawDiagrams = () => window.YahuiDiagrams.draw();
  const redrawDiagrams = () => window.YahuiDiagrams.redraw();

  // Settings › Chat › Keep scrolling inside output and code (meta.keepInnerScroll).
  // A scroll gesture that starts in an inner scroll area of the transcript (a
  // tool's output, a code block, a table) that can still move that way stays
  // in it: at its end the rest of the gesture stops there instead of moving
  // the conversation. A gesture that starts with the area already at its end
  // (the user stopped, then scrolled again) moves the conversation as usual.
  // Off: the engine's own behaviour. Wheel and trackpad: a gesture is a run
  // of wheel events less than GESTURE_GAP apart (momentum included). Touch:
  // the area's overscroll behaviour is set when the finger comes down.
  const GESTURE_GAP = 250;
  function innerScroller(el, vertical) {
    for (; el && el.nodeType === 1 && el !== scroller && el !== document.body; el = el.parentElement) {
      const cs = getComputedStyle(el);
      const ov = vertical ? cs.overflowY : cs.overflowX;
      if ((ov === 'auto' || ov === 'scroll') && (vertical ? el.scrollHeight > el.clientHeight + 1 : el.scrollWidth > el.clientWidth + 1)) {
        return el.closest('#rows, #child .sa-rows') ? el : null;
      }
    }
    return null;
  }
  function canMove(el, vertical, delta) {
    if (vertical) return delta < 0 ? el.scrollTop > 0.5 : el.scrollTop + el.clientHeight < el.scrollHeight - 0.5;
    return delta < 0 ? el.scrollLeft > 0.5 : el.scrollLeft + el.clientWidth < el.scrollWidth - 0.5;
  }
  let wheelGesture = null;
  function keepWheelInside(ev) {
    const vertical = Math.abs(ev.deltaY) >= Math.abs(ev.deltaX);
    const delta = vertical ? ev.deltaY : ev.deltaX;
    if (!delta) return;
    const now = performance.now();
    if (!wheelGesture || now - wheelGesture.at > GESTURE_GAP || wheelGesture.vertical !== vertical) {
      const el = innerScroller(ev.target, vertical);
      wheelGesture = { el: el && canMove(el, vertical, delta) ? el : null, vertical };
    }
    wheelGesture.at = now;
    if (wheelGesture.el && !canMove(wheelGesture.el, vertical, delta)) ev.preventDefault();
  }
  // A non-passive wheel listener makes the entire document a blocking
  // event region in WebKit. Leave scrolling to the engine while disabled.
  function setInnerScroll(enabled) {
    wheelGesture = null;
    if (enabled) document.addEventListener('wheel', keepWheelInside, { passive: false, capture: true });
    else document.removeEventListener('wheel', keepWheelInside, { capture: true });
  }
  // Touch: which way the finger goes is not known when it comes down, and once a touch scrolls iOS
  // cannot stop it passing on, so the area's overscroll behaviour is set then: kept in (contain),
  // unless the area is at an end and the previous touch on it also ended there (the user reached
  // the end, stopped, and scrolls again). An area at its top that was never scrolled stays kept in:
  // a drag down its length stops at its end (on the phone it passed on).
  let innerTouch = null;
  const endOf = el => (!canMove(el, true, -1) ? 'top' : '') + (!canMove(el, true, 1) ? 'bottom' : '');
  document.addEventListener('touchstart', ev => {
    const el = innerScroller(ev.target, true);
    innerTouch = el;
    if (!el) return;
    if (!meta.keepInnerScroll) { el.style.overscrollBehaviorY = ''; return; }
    const end = endOf(el);
    el.style.overscrollBehaviorY = end && el.__touchEndedAt && end.includes(el.__touchEndedAt) ? 'auto' : 'contain';
  }, { passive: true, capture: true });
  for (const t of ['touchend', 'touchcancel']) {
    document.addEventListener(t, () => {
      const el = innerTouch;
      if (!el) return;
      // Where it ends once the momentum stops (scroll events stop for a moment).
      let timer = null;
      const done = () => { el.removeEventListener('scroll', again); el.__touchEndedAt = endOf(el).replace('topbottom', 'top'); };
      const again = () => { clearTimeout(timer); timer = setTimeout(done, 200); };
      el.addEventListener('scroll', again, { passive: true });
      again();
    }, { passive: true, capture: true });
  }

  // Finished tasks (sub-agents, background tasks) dismissed here, until the host's list (meta.dismissedTasks,
  // kept per conversation) carries them: then they stay dismissed everywhere. Each by P.taskKey (that end). Exactly
  // the ids given: a task dismissed by hand brings the rows drawn beneath it (`dismiss-task`, P.dismissWith);
  // automatic dismissal gives each task at its own time.
  const dismissedHere = new Set();
  function dismissTasks(ids) {
    ids = ids.filter(Boolean);
    if (!ids.length) return;
    for (const id of ids) dismissedHere.add(id);
    post({ type: 'dismissTasks', ids });
    schedule(true);
  }
  // Settings › Chat › Dismiss finished tasks automatically (meta.autoDismissTasks): a finished task
  // (sub-agent, background task; failed and interrupted ones too, as Dismiss Completed takes them)
  // is dismissed AUTO_DISMISS_MS after the page first saw it finished, so the end is still seen: each task by its
  // own time, never with its parent (a task whose parent went first is drawn at the top level until then).
  const AUTO_DISMISS_MS = 5000;
  const doneSeen = new Map();   // task's end (P.taskKey) → when this page first saw it
  let autoDismissTimer = null;
  function autoDismiss() {
    clearTimeout(autoDismissTimer); autoDismissTimer = null;
    if (!meta.autoDismissTasks || launch) { doneSeen.clear(); return; }
    const gone = new Set([...(meta.dismissedTasks || []), ...dismissedHere]);
    const done = ((store.header.live && store.header.live.tasks) || []).filter(P.taskDone).map(P.taskKey).filter(k => !gone.has(k));
    const keys = new Set(done);
    for (const k of [...doneSeen.keys()]) if (!keys.has(k)) doneSeen.delete(k);
    const now = Date.now(), due = [];
    let next = Infinity;
    for (const k of done) {
      if (!doneSeen.has(k)) doneSeen.set(k, now);
      const at = doneSeen.get(k) + AUTO_DISMISS_MS;
      if (at <= now) due.push(k); else next = Math.min(next, at);
    }
    if (due.length) dismissTasks(due);
    if (next < Infinity) autoDismissTimer = setTimeout(autoDismiss, next - now);
  }

  // ----------------------------------------------------------------
  // Links (render.js linkHtml): a web link opens in the browser; a local
  // link is a file on the pane's machine: opened by the host when that
  // machine is this Mac (`meta.machineLocal`), else its path is copied (the
  // file is not here to open). A relative path is the session's folder's.

  /** The local link's file: {path (absolute where it can be), line?}. */
  function localTarget(a) {
    let p = a.dataset.path || '';
    let line = null;
    const m = p.match(/^(.*?)(?::(\d+)(?::\d+)?|#L(\d+)(?:-L?\d+)?)$/);
    if (m && m[1]) { p = m[1]; line = Number(m[2] || m[3]); }
    if (p.startsWith('~/') && meta.home) p = meta.home.replace(/\/$/, '') + p.slice(1);
    else if (!p.startsWith('/')) {
      const cwd = (store.header.info && store.header.info.cwd) || '';
      if (cwd) p = cwd.replace(/\/$/, '') + '/' + p.replace(/^\.\//, '');
    }
    return { path: p, line };
  }
  /** What the link's address is, as the user would copy it: the URL, or the file's full path. */
  function linkAddress(a) { return a.dataset.kind === 'local' ? localTarget(a).path : a.dataset.link; }
  function openLink(a) {
    if (a.dataset.kind !== 'local') { post({ type: 'openLink', url: a.dataset.link, kind: 'web' }); return; }
    const t = localTarget(a);
    // The host opens it in the file viewer on the conversation's machine (files.resolve with the link as
    // written); a host without the viewer (meta.fileViewer false) keeps the old ways.
    if (meta.fileViewer) { post({ type: 'openLink', kind: 'local', link: a.dataset.link, url: a.dataset.link, path: t.path, line: t.line }); return; }
    if (meta.machineLocal && t.path.startsWith('/')) { post({ type: 'openLink', kind: 'local', url: 'file://' + encodeURI(t.path), path: t.path, line: t.line }); return; }
    post({ type: 'copy', text: t.path });
    announce('Path copied: the file is on ' + (meta.machine || "the agent's machine"));
    flashCopied(a);
  }
  // A loopback address (localhost, 127.0.0.1, [::1], …) in a message of another machine opens that
  // machine's service through a forward (docs/01-overview/01.06; the host decides with link_plan).
  function forwardedLink(url) {
    if (meta.machineLocal) return false;
    try {
      const u = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(url) ? url : 'http://' + url);
      if (!/^(https?|wss?):$/.test(u.protocol)) return false;
      const h = u.hostname.toLowerCase();
      return h === 'localhost' || h.endsWith('.localhost') || h === '127.0.0.1' || h === '0.0.0.0' || h === '[::1]' || h === '[::]' || h === '::1';
    } catch (e) { return false; }
  }
  // The full address on hover: a relative path shown with its folder; a forwarded one says so.
  document.addEventListener('mouseover', ev => {
    const w = ev.target.closest && ev.target.closest('a[data-link]:not(.lk-local)');
    if (w && !w.dataset.titled && forwardedLink(w.dataset.link)) { w.dataset.titled = '1'; w.title = w.dataset.link + '\nopens through a forward to ' + (meta.machine || "the agent's machine"); }
    const a = ev.target.closest && ev.target.closest('a.lk-local');
    if (a && !a.dataset.titled) { a.dataset.titled = '1'; a.title = localTarget(a).path + (localTarget(a).line ? ':' + localTarget(a).line : ''); }
  });

  // A link's context menu: Copy Link Address first, then
  // Open. The page's own menu (WebKit's default one has no such first item);
  // closed like the other popups.
  // The links chip's popover is this menu too (`owner`: the chip; `pinned`, `timer`: openLinksPop).
  const linkMenu = { el: null, a: null, token: null, owner: null, pinned: false, timer: 0 };
  let linkMenuSeq = 0;
  /** The host's answer to `linkMenu`: more items for the menu still open for that link. A token belongs to one
   *  opening of one menu: closing clears it, and a menu that does not ask the host has none. */
  function linkMenuAdd(m) {
    if (!linkMenu.el || !m || m.token !== linkMenu.token) return;
    const LABEL = { changes: 'Show Changes', forwardCopy: 'Copy Forwarded Address', forwardStop: 'Stop Forwarding' };
    for (const it of m.items || []) {
      if (!LABEL[it] || linkMenu.el.querySelector(`[data-lk="${it}"]`)) continue;
      const r = document.createElement('div');
      r.className = 'r'; r.setAttribute('role', 'menuitem'); r.tabIndex = -1; r.dataset.lk = it;
      r.innerHTML = `<span></span><b>${LABEL[it]}</b>`;
      linkMenu.el.appendChild(r);
    }
  }
  function closeLinkMenu() {
    if (!linkMenu.el) return false;
    clearTimeout(linkMenu.timer);
    // The keyboard in the links popover goes back to its chip.
    const back = linkMenu.owner && linkMenu.el.contains(document.activeElement) ? linkMenu.owner : null;
    if (linkMenu.owner) linkMenu.owner.setAttribute('aria-expanded', 'false');
    linkMenu.el.remove(); linkMenu.el = null; linkMenu.a = null; linkMenu.token = null; linkMenu.owner = null; linkMenu.pinned = false;
    if (back && back.isConnected) back.focus({ preventScroll: true });
    return true;
  }
  // A message's context menu (native: the web view's own menu, which keeps the system's Copy of a
  // selection first): "Copy" (or "Copy Message" under a selection's Copy) copies the whole message,
  // an agent's as Markdown (its text blocks as written), a user's as its text. The page tells the
  // host which message the menu is for before the menu opens (`contextMessage`, below); on the phone
  // a long press does the same (it fires no contextmenu). Contract: `contextMessage` in the header.
  /** The message (agent or user) an element is in: in the conversation or the sub-agent panel. */
  function messageAt(el) {
    const row = el && el.closest && el.closest('.row');
    if (!row) return null;
    const st = row.closest('#child') ? child.store : store;
    const node = el.closest('.ans[data-item]');
    const id = node ? node.dataset.item : el.closest('.node-user') ? row.dataset.key : null;
    const it = id && st && st.byId.get(id);
    if (!it || (it.kind !== 'assistant_message' && it.kind !== 'user_message')) return null;
    return { it, st };
  }
  function messageCopyText(m) {
    const it = m.it, ctx = ctxFor(m.st);
    return (it.blocks || []).filter(b => b.type === 'text').map(b => R.bodyText(b.body, ctx) || '').join('\n\n');
  }

  // Copying a selection (meta.copyMarkdown, contract in the header). Only messages are copied: prompts,
  // answers and working messages; tool cards, fold summaries, footers and buttons are left out. Messages
  // are joined by a blank line. A message held whole copies as written (an answer's Markdown, a prompt's
  // text); a part of one is rebuilt by copymd.js. A message the virtual list does not draw (the selection
  // reaches past the rows it keeps) is copied whole from the store.
  const CopyMd = window.YahuiCopyMd;
  const MESSAGE = '.ans[data-item], .node-user';
  /** The rows of the selection's ends, as last seen drawn (a removed row moves an end to the list itself). */
  const selEnds = { start: null, end: null };
  /** A selection end's row key; '<' before the rows, '>' after them; at the list itself (a row was removed
   *  under it) the one seen before (`was`), else the row beside it. */
  function endKey(node, offset, side, was) {
    if (node === host) {
      if (was) return was;
      const k = host.childNodes[side === 'start' ? offset : offset - 1];
      return k && k.dataset && k.dataset.key ? k.dataset.key : side === 'start' ? '>' : '<';
    }
    if (host.contains(node)) {
      const el = node.nodeType === 1 ? node : node.parentElement, row = el && el.closest('.row');
      return row && row.dataset.key ? row.dataset.key : was;
    }
    const r = document.createRange();
    r.selectNode(host);
    let p = 0;
    try { p = r.comparePoint(node, offset); } catch (e) { return was; }
    return p < 0 ? '<' : p > 0 ? '>' : side === 'start' ? '<' : '>';
  }
  document.addEventListener('selectionchange', () => {
    const sel = getSelection();
    const r = sel && sel.rangeCount && !sel.isCollapsed ? sel.getRangeAt(0) : null;
    if (!r || !r.intersectsNode(host)) { selEnds.start = selEnds.end = null; return; }
    selEnds.start = endKey(r.startContainer, r.startOffset, 'start', selEnds.start);
    selEnds.end = endKey(r.endContainer, r.endOffset, 'end', selEnds.end);
  });
  const rowIndex = (k, n) => k === '<' ? 0 : k === '>' ? n - 1 : k != null && list.index.has(k) ? list.index.get(k) : null;
  /** The rows from the selection's start to its end: [first, last], or null. */
  list.keepRows = () => {
    const n = list.rows.length;
    const a = rowIndex(selEnds.start, n), b = rowIndex(selEnds.end, n);
    return a == null || b == null ? null : [Math.min(a, b), Math.max(a, b)];
  };
  /** A drawn message's part in the range: {text, rich}. Held whole: as written (a long prompt's preview: its
   *  lines); a prompt so also as plain text, its text being what the user wrote. */
  function messagePart(node, range, md) {
    const m = CopyMd.whole(range, node) ? messageAt(node) : null;
    if (m && m.it.kind === 'user_message') return promptText(m);
    if (m && md) return { text: messageCopyText(m), rich: CopyMd.hasMarkup(node) };
    return CopyMd.serialize(node, range, md);
  }
  /** A prompt as written; a long one not shown whole: its preview's lines. Never rich: the user's text is its own source. */
  function promptText(m) {
    const text = messageCopyText(m);
    const cut = R.lineCount(text) > R.USER_LONG_LINES && !ui.isOpen('long:' + m.it.id);
    return { text: cut ? text.split('\n').slice(0, R.USER_PREVIEW_LINES).join('\n') : text, rich: false };
  }
  /** The messages of a row as items, for a row the list does not draw: a prompt, an answer, an open fold's working messages. */
  function rowMessages(r) {
    if (r.type === 'user' || r.type === 'answer') return r.item ? [r.item] : [];
    if (r.type === 'fold' && ui.isOpen(r.key)) return (r.items || []).filter(it => it.kind === 'assistant_message');
    return [];
  }
  /** A message not drawn, whole: a prompt as written (a long one not shown whole: its preview's lines); an
   *  answer's Markdown, or (plain) its text as drawn. */
  function storedPart(it, md) {
    const m = { it, st: store };
    if (it.kind === 'user_message') return promptText(m);
    const text = messageCopyText(m);
    const box = document.createElement('div');
    box.innerHTML = R.mdBlocks(text, mdCache).map(b => `<div data-assistant-block>${b.html}</div>`).join('');
    if (md) return { text, rich: CopyMd.hasMarkup(box) };
    const r = document.createRange();
    r.selectNodeContents(box);
    return CopyMd.serialize(box, r, false);
  }
  /** The selection's messages, in order: [{text, rich}]. */
  function selectionParts(range, md) {
    const out = [];
    const add = p => { if (p && p.text) out.push(p); };
    const panel = document.querySelector('#child .sa-rows');
    if (panel && panel.contains(range.commonAncestorContainer)) {
      for (const n of panel.querySelectorAll(MESSAGE)) if (CopyMd.touches(range, n)) add(messagePart(n, range, md));
      return out;
    }
    const n = list.rows.length;
    if (!n || !range.intersectsNode(host)) return out;
    let a = rowIndex(endKey(range.startContainer, range.startOffset, 'start', selEnds.start), n);
    let b = rowIndex(endKey(range.endContainer, range.endOffset, 'end', selEnds.end), n);
    if (a == null) a = 0;
    if (b == null) b = n - 1;
    for (let i = a; i <= b; i++) {
      const r = list.rows[i], d = list.dom.get(r.key);
      if (d && d.el.isConnected && range.intersectsNode(d.el)) {
        for (const m of d.el.querySelectorAll(MESSAGE)) if (CopyMd.touches(range, m)) add(messagePart(m, range, md));
      } else for (const it of rowMessages(r)) add(storedPart(it, md));
    }
    return out;
  }
  /** The selection as Markdown ('markdown') or plain text ('plain'): contract in the header. A selection with
   *  no formatting in it copies as its text, never with backslashes added. */
  function selectionText(kind) {
    const sel = getSelection();
    if (!sel || sel.isCollapsed || !sel.rangeCount) return '';
    const range = sel.getRangeAt(0);
    const md = kind !== 'plain';
    let parts = selectionParts(range, md);
    if (md && parts.length && !parts.some(p => p.rich)) parts = selectionParts(range, false);
    const text = parts.map(p => p.text).join('\n\n');
    return text || (md ? '' : String(sel));
  }
  // Ours runs first (the capture phase on the document) and is the only one that writes: KaTeX's copy-tex is
  // not loaded here (a formula's source is its `data-md-atom`). Not in the composer or any field.
  document.addEventListener('copy', ev => {
    if (meta.copyMarkdown === false || !ev.clipboardData) return;
    const t = ev.target && (ev.target.nodeType === 1 ? ev.target : ev.target.parentElement);
    if (t && t.closest && t.closest('input, textarea, [contenteditable], #composer')) return;
    const text = selectionText('markdown');
    if (!text) return;
    ev.clipboardData.setData('text/plain', text);
    ev.clipboardData.setData('text/html', R.copyHtml(text));
    ev.preventDefault();
    ev.stopImmediatePropagation();
  }, true);
  // A right click (or a Control-click) on the Mac selects the word under the pointer before the
  // menu event (WebKit's contextual click). On a message that is not the user's selection: the
  // selection as it was at the press is what counts. None in the message: the word is let go and
  // Copy copies the whole message. One in it: kept (put back if the press moved it), and the
  // system's Copy copies it.
  let menuPress = null;
  document.addEventListener('mousedown', ev => {
    if (ev.button === 2 || (ev.button === 0 && ev.ctrlKey)) {
      const sel = getSelection();
      menuPress = { range: sel && sel.rangeCount && !sel.isCollapsed ? sel.getRangeAt(0).cloneRange() : null };
    } else menuPress = null;
  }, true);
  function postContextMessage(target, how) {
    const press = how === 'contextmenu' ? menuPress : null;
    if (how === 'contextmenu') menuPress = null;
    const m = messageAt(target);
    if (!m) { post({ type: 'contextMessage', id: null, how }); return; }
    const sel = getSelection();
    const node = target.closest('.ans[data-item], .node-user') || target.closest('.row');
    const inNode = r => !!(r && node.contains(r.commonAncestorContainer));
    let selection = !!(sel && !sel.isCollapsed && sel.rangeCount && inNode(sel.getRangeAt(0)));
    if (press && sel) {
      if (inNode(press.range)) {
        const now = sel.rangeCount ? sel.getRangeAt(0) : null;
        if (!now || now.compareBoundaryPoints(Range.START_TO_START, press.range) || now.compareBoundaryPoints(Range.END_TO_END, press.range)) {
          sel.removeAllRanges(); sel.addRange(press.range);
        }
        selection = true;
      } else if (selection) {
        sel.removeAllRanges();
        selection = false;
      }
    }
    post({ type: 'contextMessage', id: m.it.id, role: m.it.kind === 'user_message' ? 'user' : 'agent', text: messageCopyText(m), selection, how });
  }
  document.addEventListener('contextmenu', ev => {
    if (!(ev.target.closest && ev.target.closest('a[data-link]'))) postContextMessage(ev.target, 'contextmenu');
    else menuPress = null;
  }, true);
  // A long press (touch): held still about 450 ms.
  let press = null;
  document.addEventListener('touchstart', ev => {
    const p = ev.touches && ev.touches[0];
    clearTimeout(press && press.timer);
    press = { x: p ? p.clientX : 0, y: p ? p.clientY : 0, target: ev.target, timer: setTimeout(() => { if (press) postContextMessage(press.target, 'longpress'); press = null; }, 450) };
  }, { capture: true, passive: true });
  document.addEventListener('touchmove', ev => {
    const p = ev.touches && ev.touches[0];
    if (press && (!p || Math.abs(p.clientX - press.x) > 8 || Math.abs(p.clientY - press.y) > 8)) { clearTimeout(press.timer); press = null; }
  }, { capture: true, passive: true });
  for (const t of ['touchend', 'touchcancel']) document.addEventListener(t, () => { if (press) { clearTimeout(press.timer); press = null; } }, { capture: true, passive: true });

  document.addEventListener('contextmenu', ev => {
    // Handled already (the image viewer opened its own menu): leave that menu open.
    if (ev.defaultPrevented) return;
    const a = ev.target.closest && ev.target.closest('a[data-link]');
    closeLinkMenu();
    if (!a) return;
    ev.preventDefault();
    const local = a.dataset.kind === 'local';
    const fwd = !local && forwardedLink(a.dataset.link);
    const open = local ? (meta.machineLocal ? 'Open File' : null) : fwd ? 'Open Through Forward' : 'Open Link';
    const el = document.createElement('div');
    el.className = 'cmdm lkm';
    el.setAttribute('role', 'menu');
    el.innerHTML = `<div class="r" role="menuitem" tabindex="-1" data-lk="copy"><span></span><b>Copy Link Address</b></div>` +
      (open ? `<div class="r" role="menuitem" tabindex="-1" data-lk="open"><span></span><b>${open}</b></div>` : '');
    document.body.appendChild(el);
    const w = el.offsetWidth, h = el.offsetHeight;
    el.style.left = Math.max(4, Math.min(ev.clientX, innerWidth - w - 4)) + 'px';
    el.style.top = Math.max(4, Math.min(ev.clientY, innerHeight - h - 4)) + 'px';
    linkMenu.el = el; linkMenu.a = a; linkMenu.token = null;
    if (local && meta.fileViewer) {
      const t = localTarget(a);
      linkMenu.token = 'lm' + (++linkMenuSeq);
      post({ type: 'linkMenu', token: linkMenu.token, link: a.dataset.link, path: t.path, line: t.line });
    } else if (fwd) {
      linkMenu.token = 'lm' + (++linkMenuSeq);
      post({ type: 'linkMenu', kind: 'web', token: linkMenu.token, url: a.dataset.link });
    }
    el.addEventListener('mousemove', e => { const r = e.target.closest('.r'); el.querySelectorAll('.r').forEach(x => x.classList.toggle('on', x === r)); });
    el.addEventListener('click', e => {
      const r = e.target.closest('.r');
      if (!r) return;
      e.stopPropagation();
      const target = linkMenu.a;
      closeLinkMenu();
      if (r.dataset.lk === 'copy') { post({ type: 'copy', text: linkAddress(target) }); announce('Link address copied'); }
      else if (r.dataset.lk === 'forwardCopy') { post({ type: 'copyForwarded', url: target.dataset.link }); announce('Forwarded address copied'); }
      else if (r.dataset.lk === 'forwardStop') { post({ type: 'stopForward', url: target.dataset.link }); announce('Forwarding stopped'); }
      else if (r.dataset.lk === 'changes') { const t = localTarget(target); post({ type: 'showChanges', link: target.dataset.link, path: t.path, line: t.line }); }
      else openLink(target);
    });
  });
  // (A press on the links chip is its own: it toggles the popover.)
  document.addEventListener('pointerdown', ev => { if (linkMenu.el && !linkMenu.el.contains(ev.target) && !(linkMenu.owner && linkMenu.owner.contains(ev.target))) closeLinkMenu(); }, true);
  scroller.addEventListener('scroll', () => closeLinkMenu(), { passive: true });

  // ----------------------------------------------------------------
  // Clicks (one delegated handler).

  document.addEventListener('click', ev => {
    const a = ev.target.closest('[data-act], [data-link], [data-copy-code]');
    if (!a) return;
    if (a.hasAttribute('data-copy-code')) { post({ type: 'copy', text: a.parentElement.querySelector('code').textContent }); flashCopied(a); return; }
    if (a.hasAttribute('data-link') && !a.dataset.act) { ev.preventDefault(); openLink(a); return; }
    ev.preventDefault();
    act(a.dataset.act, a.dataset.target, a);
  });
  // The keyboard handoff (a pane switched from its terminal to this chat while the terminal had the
  // keyboard): a character typed before the composer took the focus, with nothing focused in the page,
  // goes into the composer (it lands there: the focus moves during the key's keydown), or into the filter of a
  // chip's menu that is open. Never a key with a modifier, never while the viewer, the image viewer or the
  // sub-agent panel is open.
  document.addEventListener('keydown', ev => {
    if (ev.metaKey || ev.ctrlKey || ev.altKey || ev.isComposing || !ev.key || ev.key.length !== 1) return;
    const a = document.activeElement;
    if (a && a !== document.body && a !== document.documentElement) return;
    if (viewer || iv.open || child.open) return;
    const f = $('#chipmenu-filter');
    if (f) { f.focus({ preventScroll: true }); return; }
    const ta = $('#composer-input');
    if (ta && !ta.disabled && composer.mode === 'send') ta.focus();
  }, true);
  document.addEventListener('keydown', ev => {
    if ((ev.key === 'Enter' || ev.key === ' ') && ev.target.matches('[role="button"][data-act]')) { ev.preventDefault(); act(ev.target.dataset.act, ev.target.dataset.target, ev.target); }
    else if (ev.key === 'Enter' && ev.target.matches('[role="link"][data-act]')) { ev.preventDefault(); act(ev.target.dataset.act, ev.target.dataset.target, ev.target); }
    if (ev.key === 'ArrowDown' && ev.metaKey && ev.altKey) { ev.preventDefault(); focusCard(); return; }
    // ⌘↓ jumps to the latest message, except in a text field with text after the caret (or with ⇧):
    // there it is macOS's caret key (to the end of the text; ⇧ selects to there).
    if (ev.key === 'ArrowDown' && ev.metaKey && !caretKeyIsTheFields(ev)) { ev.preventDefault(); jumpToLatest(); }
    const inCard = ev.target.closest && ev.target.closest('.yx-card.req');
    if (inCard && cardKey(ev, inCard)) return;
    if (ev.key === 'Escape' && iv.open) { closeImage(); return; }
    if (ev.key === 'Escape') { if (viewer) closeViewer(); else if (child.open) closeChild(); else if (inCard) focusComposer(); else if (dockOpen.card) { dockOpen.card = null; schedule(true); } }
  });
  function caretKeyIsTheFields(ev) {
    const f = ev.target;
    if (!f || !(f.tagName === 'TEXTAREA' || f.tagName === 'INPUT')) return false;
    if (ev.shiftKey) return true;
    return !!f.value && !(f.selectionStart === f.value.length && f.selectionEnd === f.value.length);
  }
  /** ⌥⌘↓ (Overview, keyboard): into the first request card — its chosen answer, else its first enabled control. */
  function focusCard() {
    const card = $('#dock-activity .yx-card.req') || $('#launch .yx-card.req');
    if (!card) return false;
    // Questions answered together: the first question's stop (its choice, else its first row). A question:
    // the text entry of its choice, else its choice.
    const t = (card.dataset.by === 'questions' ? card.querySelector(QSTOP) : card.querySelector('.yq-entry .yq-text:not([disabled])') || card.querySelector('.yx-choice.on')) ||
      [...card.querySelectorAll('.yx-choice, button, [role="button"]')].find(x => !x.disabled && x.getAttribute('tabindex') !== '-1');
    if (t) t.focus();
    return !!t;
  }
  function focusComposer() { const ta = $('#composer-input'); if (ta && !ta.disabled) ta.focus(); else if (document.activeElement) document.activeElement.blur(); }
  // A question's items on a card of questions answered together: its option rows and its text entry; its
  // one stop for Tab is the item with tabindex 0.
  const QITEMS = '[data-act="qpick"], .yq-text';
  const QSTOP = '[data-act="qpick"][tabindex="0"], .yq-text[tabindex="0"]';
  /** An arrow that leaves text entry `ta` for the row before or after: Up with the caret at its start, Down
   *  with the caret at its end. Left and Right, and any arrow with Shift, are its own caret keys. */
  function leavesEntry(ev, ta) {
    if (ev.shiftKey || ta.selectionStart !== ta.selectionEnd) return false;
    return ev.key === 'ArrowUp' ? ta.selectionStart === 0 : ev.key === 'ArrowDown' ? ta.selectionEnd === ta.value.length : false;
  }
  /** Enter in a text entry, not Shift+Enter (a line break) and not the Enter that ends an input method's composition. */
  const entryEnter = ev => ev.key === 'Enter' && !ev.shiftKey && !ev.metaKey && !ev.altKey && !ev.ctrlKey && !imeKey(ev);
  /** Keys inside a card: arrows move between its choices and buttons (on a question they also choose), Enter answers.
   *  In a choice's text entry: its own keys, except Enter (Submit) and an arrow that leaves it (`leavesEntry`). */
  function cardKey(ev, card) {
    if (card.dataset.by === 'questions') return questionsKey(ev, card);
    const entry = isEntry(ev.target) && card.contains(ev.target) ? ev.target : null;
    if (entry) {
      if (entryEnter(ev)) { ev.preventDefault(); act('submit', card.dataset.req, entry); return true; }
      if (!leavesEntry(ev, entry)) return false;
    }
    const items = [...card.querySelectorAll('.yx-choice, .yx-actions button, .ronote button')].filter(x => !x.disabled && x.getAttribute('tabindex') !== '-1');
    // From a text entry: as from its choice's row (the entry is under it).
    const i = items.indexOf(entry ? card.querySelector('[data-fk="' + CSS.escape('o:' + entry.dataset.opt) + '"]') : document.activeElement);
    const dir = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[ev.key];
    if (dir && !ev.metaKey && !ev.altKey && items.length) {
      ev.preventDefault();
      const next = items[i < 0 ? 0 : (i + dir + items.length) % items.length];
      if (next.classList.contains('yx-choice')) act('pick', next.dataset.target, next);
      else next.focus();
      return true;
    }
    if (ev.key === 'Enter' && document.activeElement && document.activeElement.classList.contains('yx-choice')) {
      ev.preventDefault();
      act('submit', card.dataset.req, document.activeElement);
      return true;
    }
    return false;
  }
  /** Keys on a card of questions answered together: arrows move within the focused question (wrapping
   *  inside it; on a question of one choice they choose too), Space chooses (ticks or unticks on one of
   *  several), Enter chooses and goes on (the next question without an answer, else the button); in a text
   *  entry Enter goes on (Shift+Enter: a line break) and its caret keys are its own (`leavesEntry`); Tab and
   *  Shift+Tab go from question to question and to the button, whatever the web view's own Tab reaches.
   *  Enter on the button is the button's own. False: not handled here. */
  function questionsKey(ev, card) {
    if (ev.metaKey || ev.altKey || ev.ctrlKey) return false;
    const a = document.activeElement;
    const item = a && card.contains(a) && a.matches(QITEMS) ? a : null;
    const entry = item && isEntry(item) ? item : null;
    const stops = () => [...card.querySelectorAll('.yx-q')].map(b => b.querySelector(QSTOP)).filter(Boolean);
    const button = () => { const b = card.querySelector('[data-act="submit"]'); return b && !b.disabled ? b : null; };
    const dir = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[ev.key];
    if (item && dir) {
      if (entry && !leavesEntry(ev, entry)) return false;
      ev.preventDefault();
      const items = [...item.closest('.yx-q').querySelectorAll(QITEMS)].filter(x => !x.classList.contains('off') && !x.disabled);
      const i = items.indexOf(item);
      if (items.length) qpick(items[i < 0 ? 0 : (i + dir + items.length) % items.length], 'move');
      return true;
    }
    if (entry && entryEnter(ev)) { ev.preventDefault(); qpick(entry, 'enter'); return true; }
    if (item && !entry && (ev.key === ' ' || ev.key === 'Enter')) {
      ev.preventDefault();
      if (!item.classList.contains('off')) qpick(item, ev.key === 'Enter' ? 'enter' : 'space');
      return true;
    }
    if (dir && a && a.tagName === 'BUTTON' && card.contains(a)) {
      // On the card's buttons: arrows go from button to button.
      ev.preventDefault();
      const bs = [...card.querySelectorAll('.yx-actions button, .ronote button')].filter(x => !x.disabled);
      const i = bs.indexOf(a);
      if (bs.length) bs[i < 0 ? 0 : (i + dir + bs.length) % bs.length].focus();
      return true;
    }
    if (ev.key === 'Tab') {
      const list = stops(), b = button();
      if (b) list.push(b);
      const at = list.indexOf(item ? item.closest('.yx-q').querySelector(QSTOP) : a);
      const next = at < 0 ? null : list[at + (ev.shiftKey ? -1 : 1)];
      if (!next) return false;
      ev.preventDefault();
      next.focus();
      return true;
    }
    return false;
  }
  /** Answers the question `el` belongs to with `el` (an option row; or its text entry, or the entry's mark)
   *  as `how` says. An option: 'click' and 'space' choose it (tick or untick it on a question of several
   *  choices); 'move' (an arrow) chooses it on a question of one choice and only goes to it on one of
   *  several; 'enter' chooses it (on a question of several choices only while it has no answer). The entry:
   *  on a question of one choice its text becomes the answer ('enter': only when it holds text); on one of
   *  several it is ticked by its text alone. Then the keyboard is on `el` (the entry: in it), or after
   *  'enter' on the next question without an answer, else the button. */
  function qpick(el, how) {
    const target = el.dataset.target, qid = el.dataset.q;
    const oid = el.matches('[data-act="qpick"]') ? el.dataset.opt : null;
    const r = liveRequest(target);
    const q = r && (Q.card(r, cardEnv(r)).questions || []).find(x => x.id === qid);
    if (!q) return;
    const o = oid != null ? q.options.find(x => x.id === oid) : null;
    if (oid != null ? !o || o.disabled : !q.entry || q.entry.disabled) return;
    let next = null;
    if (oid == null) { if (!q.multi && (how !== 'enter' || q.entry.value.trim())) next = { other: true }; }
    else if (!q.multi) next = { ids: [oid], other: false };
    else if (how === 'click' || how === 'space') next = { ids: o.on ? q.chosen.filter(x => x !== oid) : [...q.chosen, oid] };
    else if (how === 'enter' && !q.answered) next = { ids: [...q.chosen, oid] };
    if (next) {
      qpicks.set(target, Object.assign({}, qpicks.get(target), { [qid]: Object.assign({}, (qpicks.get(target) || {})[qid], next) }));
      schedule(true);
    }
    const fk = oid != null ? 'q:' + qid + ':' + oid : 't:' + qid;
    requestAnimationFrame(() => requestAnimationFrame(() => {
      const card = $(':is(#dock-activity, #launch) .yx-card.req[data-req="' + CSS.escape(target) + '"]');
      if (!card) return;
      let t = card.querySelector('[data-fk="' + CSS.escape(fk) + '"]');
      if (how === 'enter') t = goOn(card, qid) || t;
      if (t && t !== document.activeElement) t.focus();
    }));
  }
  /** Where Enter goes from question `qid`: the stop of the next question without an answer, else the
   *  button when it can be pressed; null: nowhere. */
  function goOn(card, qid) {
    const r = liveRequest(card.dataset.req);
    const qs = (r && Q.card(r, cardEnv(r)).questions) || [];
    const here = qs.findIndex(q => q.id === qid);
    const open = [...qs.slice(here + 1), ...qs.slice(0, Math.max(here, 0))].find(q => !q.answered);
    const block = open && [...card.querySelectorAll('.yx-q')].find(b => b.dataset.q === open.id);
    if (open) return block ? block.querySelector(QSTOP) : null;
    const b = card.querySelector('[data-act="submit"]');
    return b && !b.disabled ? b : null;
  }
  // Copied: a copy button (one style everywhere: chat.css `.cpy`) shows a check for 2 s, its label
  // (the tooltip) stays; any other element says Copied for a moment.
  function flashCopied(el) {
    if (el.classList.contains('cpy')) {
      el.classList.add('done');
      clearTimeout(el.__copied);
      el.__copied = setTimeout(() => el.classList.remove('done'), 2000);
      announce('Copied');
      return;
    }
    const t = el.textContent; el.textContent = 'Copied'; setTimeout(() => { el.textContent = t; }, 1200);
  }

  function findBody(key) {
    // key = itemId[:part] → the body it names (copy, viewer, more).
    // `task:<id>:out`: a background task's output file (`Task.output`), read on demand.
    const tk = /^task:(.*):out$/.exec(key);
    if (tk) {
      const task = ((store.header.live && store.header.live.tasks) || []).find(t => t.id === tk[1]);
      return task && task.output ? { content: task.output } : null;
    }
    const m = /^(.*):(out|in|sum|body|diff\d+|text|paste|plan)$/.exec(key);
    const id = m ? m[1] : key, part = m ? m[2] : null;
    const it = store.byId.get(id) || child.store.byId.get(id);
    if (!it) return null;
    if (part === 'plan') return it.display && it.display.body;
    if (part === 'out') return it.output;
    if (part === 'in') return it.input;
    if (part === 'sum') return it.summary;
    if (part === 'body') return it.body;
    if (part && part.startsWith('diff')) { const f = (it.display.files || [])[+part.slice(4)]; return f && f.diff; }
    if (it.kind === 'tool_call') return it.output;
    return it.body || it.output || null;
  }
  function bodyString(b) {
    if (!b) return null;
    if (b.text != null) return b.text;
    const st = contentOf(b.content);
    return st && st.whole ? st.text : null;
  }

  /** A fold or a changes card (`key`) or a row (`item`) opened, or a changes card's or a row's Retry: what it needs
   *  is asked now (what could not be read before, again: a fold's runs; a card's runs, and its edits still heads that
   *  nothing reads; a row's whole item that nothing reads), then what an open fold reads ahead (members a changes
   *  card read while it was closed). The subagent panel asks when it is drawn again. */
  function openWork(key, inChild, item) {
    const wl = inChild ? child.loads : workLoads;
    if (key) {
      const r = (inChild ? child.rows || [] : list.rows).find(x => x.key === key);
      wl.retry(!r ? [] : r.type === 'changes' ? r.items.map(m => m.id) : r.runs || []);
      if (r && r.type === 'changes') wl.again(r.items.filter(m => m.head).map(m => m.id));
    }
    if (item) { wl.retry([item]); wl.again([item]); }
    if (!inChild) { askWork(wl, list.rows); readAhead(wl, list.rows); }
  }

  function act(kind, target, el) {
    const rowEl = el.closest('.row');
    const rowKey = rowEl && rowEl.dataset.key;
    // A row in the subagent panel is drawn by the panel.
    const inChild = !!el.closest('#child');
    const redraw = () => { if (inChild) { renderChild(); return; } if (rowKey) list.invalidate(rowKey); schedule(); };
    // A control of a list row seen on the screen: that row keeps its place through the change (`anchor`).
    if (rowKey && !inChild && host.contains(rowEl)) {
      const r = el.getBoundingClientRect(), v = scroller.getBoundingClientRect();
      if (r.bottom > v.top && r.top < v.bottom) { list.acted = rowKey; schedule(); }
    }
    switch (kind) {
      case 'fold': ui.toggle(target); openWork(target, inChild); redraw(); break;
      // A Herdr address in a message (render.js herdrText): the host finds the pane and jumps there.
      case 'herdr': post({ type: 'herdrAddress', address: target }); break;
      // A task's ↑ in the open work card: the card closes and the fold that launched it opens at the top.
      case 'jump-task': dockOpen.card = null; schedule(true); showLaunch(target, el && el.dataset.call); break;
      case 'tool': ui.toggle('tool:' + target); openWork(null, inChild, target); redraw(); break;
      case 'peer': ui.toggle('peer:' + target); openWork(null, inChild, target); redraw(); break;
      case 'think': ui.toggle('think:' + target); openWork(null, inChild, target); redraw(); break;
      // An opened row's whole item that could not be loaded (render.js headWait): asked again.
      case 'head-retry': openWork(null, inChild, target); redraw(); break;
      case 'ev': ui.toggle('ev:' + target); redraw(); break;
      // "Edited N files" or a file in it opened or closed (read on opening: 03.03 §8.1), or its Retry.
      case 'chg': ui.toggle('ev:' + target); openWork(rowKey, inChild); redraw(); break;
      case 'chg-retry': openWork(rowKey, inChild); redraw(); break;
      case 'paste': ui.toggle('paste:' + target); redraw(); break;
      case 'long': ui.toggle('long:' + target); redraw(); break;
      case 'sup': ui.toggle('sup:' + target); redraw(); break;
      case 'more': ui.moreBy.set(target, ui.more(target) + 500); redraw(); break;
      case 'retry-content': retryContent(target); break;
      case 'copy': post({ type: 'copy', text: el.dataset.text || '' }); flashCopied(el); break;
      case 'mmd-source': {
        // A diagram's source, shown under it (and hidden again); Copy on it.
        window.YahuiDiagrams.toggleSource(el);
        break;
      }
      // The session's links chip: its popover, to stay (on its first link when by keyboard); pressed again, closed.
      case 'links': {
        if (linkMenu.owner === el && linkMenu.pinned) { closeLinkMenu(); break; }
        const pop = openLinksPop(el, true);
        if (el.matches(':focus-visible')) { const f = pop.querySelector('[data-link]'); if (f) f.focus(); }
        break;
      }
      // One finished task (its end, P.taskKey); Dismiss Completed / Dismiss All: the strip's finished tasks (the others stay).
      // With the rows drawn beneath it in the strip as last projected (native.work: the strip the ✕ is in).
      case 'dismiss-task': dismissTasks(P.dismissWith(native.work ? native.work.list : [], [target])); break;
      // A goal no longer pursued: dismissed with the conversation's finished tasks.
      case 'dismiss-goal': dismissTasks([target]); break;
      case 'dismiss-tasks':
        dismissTasks(((store.header.live && store.header.live.tasks) || []).filter(P.taskDone).map(P.taskKey));
        break;
      case 'copy-body': { const t = bodyString(findBody(target)); if (t != null) { post({ type: 'copy', text: t }); flashCopied(el); } break; }
      case 'copy-answer': {
        // The message as Markdown: its text blocks as the agent wrote them.
        const it = store.byId.get(target);
        if (it) {
          const ctx = ctxFor(store);
          post({ type: 'copy', text: (it.blocks || []).filter(b => b.type === 'text').map(b => R.bodyText(b.body, ctx) || '').join('\n\n') });
          flashCopied(el);
        }
        break;
      }
      case 'details': post({ type: 'copy', text: el.dataset.text || '' }); flashCopied(el); break;
      case 'viewer': openViewer(target); break;
      case 'img': if (target) openImage(target, el); break;
      case 'att-file': post({ type: 'openAttachment', path: target }); break;
      case 'open-terminal': post({ type: 'openTerminal' }); break;
      // What a turn changed (P1-07): Open in Diff, the host's Changes view at that file (as a local link's Show Changes).
      case 'chg-open': if (meta.fileViewer) post({ type: 'showChanges', link: target, path: target }); break;
      case 'send-held': sendHeld(target); break;
      // Send anyway (03.03 §9): asked once, then sent with force. The composer's refusal or the line above the
      // box; a held message; a refused message in the transcript; the launch card.
      case 'anyway': {
        const r = receipt && receipt.overridable ? receipt : null;
        if (r && r.held) askAnyway('held', r.held);
        else askAnyway(launch ? 'launch' : 'composer');
        break;
      }
      case 'anyway-held': askAnyway('held', target); break;
      case 'anyway-entry': askAnyway('entry', target); break;
      case 'anyway-launch': askAnyway('launch'); break;
      case 'anyway-go': answerAnyway(true); break;
      case 'anyway-cancel': answerAnyway(false); break;
      // (Not while it is on its way, nor once sent: only a message never typed is the user's again.)
      case 'edit-held': { if ((own && own.held === target) || heldBusy(target)) break; const m = dropHeld(target); if (m) { takeBackIntoComposer([m.text]); renderOutbox(); } break; }
      case 'dismiss-held': { if ((own && own.held === target) || heldBusy(target)) break; if (dropHeld(target)) { keepDraftNow(); renderOutbox(); announce('Dismissed'); } break; }
      // A launch.send whose outcome is unknown, let go: never sent again; the host resolves its command.
      case 'launch-unblock': {
        const m = heldMsgs.find(h => h.id === target && h.state === 'unknown');
        if (!m) break;
        dropHeld(target);
        unblocked = hostComposer.sendReason === 'outcome_unknown';
        if (m.commandId) { gateLetGo = m.commandId; post({ type: 'launchResolve', commandId: m.commandId }); }
        renderOutbox(); pump();
        break;
      }
      case 'dismiss-setting': cmd.note = null; renderMenu(); break;
      case 'earlier': maybeLoadEarlier(); break;
      // A gap the source marks retryable (P0-16): the host reads that range again (retryGap {id}).
      case 'retry-gap': {
        if ((gapRetries.get(target) || {}).busy) break;
        gapRetries.set(target, { busy: true });
        post({ type: 'retryGap', id: target }); announce('Reading it again'); redraw(); break;
      }
      case 'open-child': openChild(target, el.dataset.title); break;
      case 'close-child': closeChild(); break;
      case 'retry-child': if (child.open) watchChild(); break;
      case 'strip': dockOpen.card = dockOpen.card === target ? null : target; schedule(true); break;
      case 'check': post({ type: 'check', commandId: target }); break;
      // Let go here: drawn nowhere again (the composer's own send: its text is the user's again, not sent).
      case 'resolve': letGo.add(target); unblocked = hostComposer.sendReason === 'outcome_unknown'; gateLetGo = target; post({ type: 'resolve', commandId: target }); break;
      // Another device's send with its result unknown holds the terminal (`gate_command`, 03.03 §7.3): let go here,
      // as its own device could; nothing is resent. Only the command the line names now.
      case 'resolve-gate': {
        const h = sendHint();
        if (!h || !h.unblock || h.unblock !== target) break;
        gateLetGo = target;
        post({ type: 'resolve', commandId: target });
        renderOutbox();
        break;
      }
      case 'dismiss': letGo.add(target); post({ type: 'dismiss', commandId: target }); renderOutbox(); schedule(true); break;
      // "Couldn't confirm delivery": the same text and attachments as a new command, once per click of the row.
      // The composer's own: it follows the new command as it did the first (its text stays until delivered).
      case 'retry': {
        if (retried.has(target)) break;
        retried.add(target);
        if (own && own.id === target) {
          letGo.add(target);
          own = { id: null, snap: new Set(outbox.map(cid)), state: 'sending', seen: false, text: own.text, held: own.held, retry: true, after: own.after };
          renderLock(); renderOutbox();
        }
        post({ type: 'retry', commandId: target });
        break;
      }
      // "Check session": the agent's own command that names its session (agent.verify_session); the host answers with
      // verifyResult. Offered by the capability only; once at a time.
      case 'verify-session': {
        const st = verifyState();
        if (!st || !st.on || (verify && verify.busy)) break;
        verify = { busy: true, commandId: null };
        post({ type: 'verifySession' }); announce('Checking the session');
        renderComposer();
        break;
      }
      // "Send now": the agent's own steer gesture; it sends every held message (agy: at its turn's next opening; Claude Code: at once).
      case 'steer': if (canSteer()) { post({ type: 'steer' }); el.disabled = true; dockTouched(el); } break;
      // "Edit": the agent's own take-back gesture; the host answers with takenBack (the texts, its chips).
      case 'edit-queued': if (editQueuedState() === 'on') {
        for (const o of outbox) if (heldWord(o)) takingBack.add(cid(o));
        post({ type: 'editQueued', commandId: target || null, text: el.dataset.text || '' }); el.disabled = true; dockTouched(el); } break;
      // A prompt never typed into the terminal: taken back here alone.
      case 'edit-local': post({ type: 'editQueued', commandId: target, text: (outbox.find(o => (o.command_id || o.commandId) === target) || {}).text || '', local: true }); break;
      case 'dismiss-receipt': receipt = null; renderOutbox(); break;
      case 'answer': answer(target, el.dataset.opt); break;
      case 'pick': {
        const r = liveRequest(target);
        if (!r) break;
        // Only a choice that can be answered from here is chosen (never on a card answered in the terminal).
        const co = Q.card(r, cardEnv(r)).options.find(x => x.id === el.dataset.opt);
        if (!co || co.disabled) break;
        picks.set(target, el.dataset.opt); schedule(true);
        // Keep the keyboard on the chosen row once the dock is drawn again; a choice typed on the card: in its text entry.
        requestAnimationFrame(() => requestAnimationFrame(() => {
          const c2 = $(':is(#dock-activity, #launch) .yx-card.req[data-req="' + CSS.escape(target) + '"]');
          const x = c2 && (c2.querySelector('[data-fk="' + CSS.escape('t:o:' + el.dataset.opt) + '"]:not([disabled])') || c2.querySelector('[data-fk="' + CSS.escape('o:' + el.dataset.opt) + '"]'));
          if (x && x !== document.activeElement) x.focus();
        }));
        break;
      }
      // A question's choice on a card of questions answered together; the mark of its text entry.
      case 'qpick': case 'qtext': qpick(el, 'click'); break;
      case 'submit': {
        const r = liveRequest(target);
        if (r && r.answer_by === 'questions') { answerTogether(target); break; }
        const o = picks.get(target); if (o) answer(target, o); break;
      }
      case 'plan': ui.toggle('plan:' + target); schedule(true); break;
    }
  }

  // ----------------------------------------------------------------
  // The viewer (P0-14, up to 10 MB): fixed-height lines, virtualized, with find.

  let viewer = null;
  const LINE = 17;
  function openViewer(key) {
    const b = findBody(key);
    if (!b) return;
    const ov = $('#viewer');
    viewer = { key, body: b, text: b.text != null ? b.text : '', lines: [], done: b.text != null, offset: 0, req: null, find: '' };
    ov.hidden = false;
    ov.innerHTML = `<div class="vw-hd"><b>${R.esc(key.split(':').pop() === 'out' ? 'Output' : 'Content')}</b><span class="vw-size"></span><input type="search" placeholder="Find" aria-label="Find"><span class="sp"></span><button class="cpy" type="button" data-vw="copy" title="Copy" aria-label="Copy"><i aria-hidden="true"></i></button><button class="yx-icobtn" data-vw="close" aria-label="Close (esc)">✕</button></div><div class="vw-bd" tabindex="0"><div class="vw-sp"></div><pre class="vw-lines"></pre></div>`;
    ov.querySelector('[data-vw="close"]').onclick = closeViewer;
    ov.querySelector('[data-vw="copy"]').onclick = ev => { post({ type: 'copy', text: viewer.text }); flashCopied(ev.currentTarget); };
    ov.querySelector('input').oninput = ev => { viewer.find = ev.target.value; findNext(); };
    ov.querySelector('.vw-bd').onscroll = paintViewer;
    if (viewer.done) { viewer.lines = viewer.text.split('\n'); paintViewer(); }
    else viewerNext();
  }
  function viewerNext() {
    const ref = viewer.body.content;
    viewer.req = 'v' + (++reqSeq);
    post({ type: 'readContent', req: viewer.req, id: ref.id, version: ref.version, size: ref.size, offset: viewer.offset, max: 1024 * 1024, as: 'text' });
  }
  function viewerChunk(r) {
    if (!viewer) return;
    if (r.error) { viewer.error = r.error; paintViewer(); return; }
    viewer.text += r.text;
    viewer.offset = r.nextOffset;
    viewer.done = r.eof;
    viewer.lines = viewer.text.split('\n');
    paintViewer();
    if (!viewer.done) viewerNext();
  }
  function paintViewer() {
    if (!viewer) return;
    const ov = $('#viewer'), bd = ov.querySelector('.vw-bd'), pre = ov.querySelector('.vw-lines');
    const ref = viewer.body.content;
    ov.querySelector('.vw-size').textContent = `· ${R.fmtNum(viewer.lines.length)} lines${viewer.done ? '' : ' so far'} · ${R.fmtBytes(ref ? ref.size : viewer.text.length)}${viewer.error ? ' · ' + viewer.error : ''}`;
    ov.querySelector('.vw-sp').style.height = (viewer.lines.length * LINE) + 'px';
    const first = Math.floor(bd.scrollTop / LINE), n = Math.ceil(bd.clientHeight / LINE) + 2;
    pre.style.top = (first * LINE) + 'px';
    const w = String(viewer.lines.length).length;
    pre.innerHTML = viewer.lines.slice(first, first + n).map((l, i) => `<span class="ln">${String(first + i + 1).padStart(w)}</span>${R.esc(l)}`).join('\n');
  }
  function findNext() {
    if (!viewer || !viewer.find) return;
    const q = viewer.find.toLowerCase();
    const i = viewer.lines.findIndex(l => l.toLowerCase().includes(q));
    if (i >= 0) { $('#viewer .vw-bd').scrollTop = i * LINE; paintViewer(); }
  }
  function closeViewer() { viewer = null; const ov = $('#viewer'); ov.hidden = true; ov.innerHTML = ''; }

  // ----------------------------------------------------------------
  // A subagent's conversation: a read-only panel from the right (Subagents).

  // `opening`: the number of the panel's current watch (Open, Try Again); the host gives it back with every push.
  const child = { open: false, store: new Store(), title: '', loads: new WorkLoads(true), noticeKeys: new Map(), opening: 0, buildingTimer: null };
  // Touch: a sub-agent opens in the app's native sheet, not in the page;
  // the page says which, with its task's state, and keeps that state current while it is shown.
  let sheetChild = null;
  function taskStateOf(id) {
    const t = (((store.header.live || {}).tasks) || []).find(x => x.child_conversation === id);
    return t ? t.state : null;
  }
  function syncSheetChild() {
    if (!sheetChild) return;
    const s = taskStateOf(sheetChild.id);
    if (s !== sheetChild.state) { sheetChild.state = s; post({ type: 'childState', conversationId: sheetChild.id, state: s }); }
  }
  function openChild(id, title) {
    if (touch()) {
      sheetChild = { id, state: taskStateOf(id) };
      post({ type: 'openChild', conversationId: id, title: title || 'Subagent', sheet: true, state: sheetChild.state });
      return;
    }
    child.open = true; child.title = title || 'Subagent'; child.id = id;
    watchChild();
  }
  /** A new watch of the panel's conversation (Open, Try Again) under a number of its own: a push for an earlier
   *  one changes nothing, and what an earlier one left (its record, its wait for a record being read) goes. */
  function watchChild() {
    child.opening++;
    clearTimeout(child.buildingTimer); child.buildingTimer = null;
    child.store = new Store(); child.loads = new WorkLoads(true); child.noticeKeys = new Map(); child.loaded = false; child.error = null;
    renderChild();
    post({ type: 'openChild', conversationId: child.id, open: child.opening });
  }
  /** The panel's rows read their bodies from the sub-agent's conversation. */
  const childRequest = (ref, key, tier, cap) => requestContent(ref, key, tier, cap, true);
  // Loading (shown after 200 ms, so a quick load does not flash), "Working… nothing recorded yet"
  // (loaded, empty: R.subagentEmpty) and failed (with Try Again) are three different states.
  function childLoading() {
    return '<div class="loading-c sa-loading" role="status" aria-label="Loading the sub-agent"><div class="loading-h"><span class="yx-spin" style="width:11px;height:11px"></span>Loading…</div>' +
      '<div class="skel" style="width:84%"></div><div class="skel" style="width:66%"></div><div class="skel" style="width:74%"></div></div>';
  }
  function childFailed() {
    return `<div class="sa-failed" role="alert"><b>Couldn't load this sub-agent</b><div>${R.esc(child.error)}</div>` +
      '<div class="acts2"><button class="yx-btn" type="button" data-act="retry-child">Try Again</button></div></div>';
  }
  function closeChild() {
    if (!child.open) return;
    child.open = false;
    clearTimeout(child.buildingTimer); child.buildingTimer = null;
    $('#child').hidden = true; $('#child').innerHTML = ''; child.html = null;
    layoutChildBeside();
    post({ type: 'closeChild' });
  }
  // A wide pane: the message column stays where it is without the panel
  // (centred, same x: nothing shifts when the panel opens or closes) and the panel, at its normal
  // width, attaches to the column's right side in the free space there. Too little space: the
  // column moves left only as far as needed (keeping its width, down to the pane's left edge);
  // still too little: the panel covers the column's right part from the pane's right edge, as
  // on a narrow pane. The dock (strips, composer) follows the column.
  const SA_GAP = 12, SA_W = 440, SA_EDGE = 8;
  function layoutChildBeside() {
    const root = document.documentElement, sc = $('.scroller'), body = document.body;
    const off = () => { body.classList.remove('sa-beside', 'sa-shift'); };
    if (!child.open || !sc || touch()) return off();
    const W = sc.clientWidth;
    // The message width's maximum (Settings › Chat); Full has none (the pane's width).
    const max = getComputedStyle(root).getPropertyValue('--chat-content-max-width').trim();
    const colMax = max.endsWith('px') ? parseFloat(max) : Infinity;
    const col = Math.min(colMax, W), centred = (W - col) / 2;
    // Where the column would have to start for the panel to fit at its right.
    const fit = W - SA_EDGE - SA_W - SA_GAP - col;
    if (fit < 0) return off();
    const left = Math.min(centred, fit);
    body.classList.toggle('sa-shift', left < centred);
    root.style.setProperty('--sa-col-left', left + 'px');
    root.style.setProperty('--sa-col-w', col + 'px');
    root.style.setProperty('--sa-left', (left + col + SA_GAP) + 'px');
    root.style.setProperty('--sa-w', SA_W + 'px');
    body.classList.add('sa-beside');
  }
  window.addEventListener('resize', layoutChildBeside);
  function renderChild() {
    const el = $('#child');
    el.hidden = !child.open;
    layoutChildBeside();
    if (!child.open) return;
    const e = R.esc;
    const out = P.project({ noticeKeys: child.noticeKeys, items: child.store.items, turns: child.store.turns, live: null, info: child.store.header.info, agentName: meta.agentName, hasMore: false, showUnrenderable: !!meta.showUnrenderable, showHooks: !!meta.showHooks });
    child.rows = out.rows;
    askWork(child.loads, out.rows);
    readAhead(child.loads, out.rows);
    const ctx = ctxFor(child.store, { canOpenTerminal: false, loads: child.loads, request: childRequest });
    const rows = out.rows.filter(r => r.type !== 'top' && r.type !== 'empty').map(r => `<div class="row${r.dim ? ' dimc' : ''}" data-key="${R.esc(r.key)}">${R.renderRow(r, ctx)}</div>`).join('');
    // The sub-agent's state as the parent knows it (its task).
    const task = (((store.header.live || {}).tasks) || []).find(t => t.child_conversation === child.id) || null;
    const st = task ? childState(task.state) : '';
    // A patch redraws the panel: keep the reading position, follow the end while it is in view.
    const old = el.querySelector('.bd');
    const atEnd = !old || old.scrollHeight - old.scrollTop - old.clientHeight < 24;
    const top = old ? old.scrollTop : 0;
    const html = `<div class="sa-panel" role="dialog" aria-label="${e('Subagent of ' + meta.agentName + ': ' + child.title)}"><div class="hd"><a class="lnk sa-back" data-act="close-child" role="button" tabindex="0" title="Back to the conversation (esc)">‹ ${e(meta.agentName)}</a><span class="tag">Subagent</span><b>${e(child.title)}</b>${st}<span class="sp"></span><span class="yx-badge">Read-only</span><span class="x" data-act="close-child" role="button" tabindex="0" title="Close (esc)" aria-label="Close">✕</span></div><div class="bd">${rows ? `<div class="sa-rows">${rows}</div>` : (child.store.items.length ? '' : child.loaded ? R.subagentEmpty(task && task.state) : child.error ? childFailed() : childLoading())}<div class="yx-note">Read-only. Results return to the main conversation.</div></div></div>`;
    // As a row of the list (VList.update): only what changed is drawn again.
    if (html !== child.html) { child.html = html; if (el.firstChild) morph(el, html); else el.innerHTML = html; }
    const bd = el.querySelector('.bd');
    if (bd) bd.scrollTop = atEnd && old ? bd.scrollHeight : top;
    if (el.querySelector(".mmd:not([data-state])")) drawDiagrams();
  }
  /** The sub-agent's state on the panel's head, in the task's words (P.taskWord); the spinner while it runs. */
  function childState(s) {
    const w = P.taskWord({ state: s });
    if (!w) return '';
    const spin = P.taskRuns({ state: s }) ? '<span class="yx-spin" style="width:10px;height:10px"></span>' : '';
    return `<span class="sa-state" data-state="${R.esc(s)}">${spin}${R.esc(w)}</span>`;
  }

  // ----------------------------------------------------------------
  // Statistics for the checks (no content: counts, times, positions).

  // work: counts of what the page did (the perf guard: a change must touch O(1) of them) — turn
  // groups projected afresh, rows drawn again, rows laid out (offsets computed).
  const stats = { t0: null, firstContentMs: null, renders: 0, lastRenderMs: 0, lastProjectMs: 0, scrollEvents: 0, pages: 0,
    work: { projected: 0, drawn: 0, laid: 0 }, longFrames: 0, maxFrameMs: 0, frames: 0, stalls100: 0, long: [] };
  // One frame chain per monitoring run: a run started while the previous
  // run's frame callback was still pending counted every frame twice.
  let lastFrame = 0, monitoring = 0, monitorRuns = 0;
  // While monitoring, a message loop ticks as often as the page's thread
  // lets it: the longest gap between ticks in a frame is how long the
  // page's thread was blocked (script, style, layout, garbage collection);
  // a long frame without such a gap was held up outside the page.
  let tickAt = 0, tickGap = 0;
  const ticker = new MessageChannel();
  ticker.port1.onmessage = () => {
    if (!monitoring) return;
    const now = performance.now();
    if (tickAt) tickGap = Math.max(tickGap, now - tickAt);
    tickAt = now;
    setTimeout(() => ticker.port2.postMessage(0), 4);
  };
  function monitor(run, ts) {
    if (run !== monitoring) return;
    if (lastFrame) {
      const dt = ts - lastFrame;
      stats.frames++;
      if (dt > 50) {
        stats.longFrames++;
        // When (page clock, ms since timeOrigin), what the page itself did in
        // it and the page thread's longest block.
        if (stats.long.length < 8) stats.long.push({ frame: stats.frames, at: Math.round(lastFrame), dt: Math.round(dt), renderMs: Math.round(stats.lastRenderMs), projectMs: Math.round(stats.lastProjectMs), blockedMs: Math.round(tickGap) });
      }
      if (dt > 100) stats.stalls100++;
      if (dt > stats.maxFrameMs) stats.maxFrameMs = dt;
    }
    lastFrame = ts;
    tickGap = 0;
    requestAnimationFrame(t => monitor(run, t));
  }

  // ----------------------------------------------------------------
  // The native interface.

  window.yahuiChat = {
    /** The composer takes the keyboard (the keyboard handoff from the pane's terminal). */
    focusComposer() { focusComposer(); return document.activeElement === $('#composer-input'); },
    /** Show or Hide Composer: hidden, the messages take its space (queued rows and the live-work bar stay);
     *  shown again, it takes the keyboard. Answers whether the composer is shown and focused. */
    setComposerHidden(h, takeFocus = true) {
      document.body.classList.toggle('composer-hidden', !!h);
      if (h && document.activeElement?.closest('#composer')) document.activeElement.blur();
      if (!h && takeFocus) focusComposer();
      return !h && document.activeElement === $('#composer-input');
    },
    /** The native box (meta.nativeComposer): what the user does there, through the same
     *  rules as the web composer's controls. The page answers with `composerState` when anything changed. */
    composer: {
      /** The box's text changed (typing, paste, dictation): the web composer's `input`. While its own send
       *  is on its way the text is read-only: the box is told the page's text again. */
      input(text) {
        if (!nativeBox()) return;
        text = text == null ? '' : String(text);
        if (locked()) { native.seen = null; syncNative(); return; }
        native.seen = text;
        if (text === draft) { syncNative(); return; }
        draft = text;
        saveDraft(); cmd.sel = 0; cmd.chipMenu = null; renderMenu(); renderSend();
      },
      /** Send, or Stop while it is Stop. */
      send() { if (nativeBox()) { if (sendIsStop()) stop(); else send(); } },
      /** A link of the status line: check, resolve, retry, dismiss (its own send), dismiss-receipt, open-terminal,
       *  anyway (Send anyway); of the hint: open-terminal, resolve-gate (Unblock for another device's send, the
       *  command the hint names), verify-session (Check session), anyway; the confirmation's anyway-go and anyway-cancel. */
      act(kind) {
        if (!nativeBox()) return;
        if (kind === 'resolve-gate') { const h = sendHint(); if (h && h.unblock) { act(kind, h.unblock, document.body); renderComposer(); } return; }
        if (kind === 'verify-session') { act(kind, '', document.body); return; }
        const mine = ['check', 'resolve', 'retry', 'dismiss'].includes(kind);
        if (mine ? !(own && own.id) : !['dismiss-receipt', 'open-terminal', 'anyway', 'anyway-go', 'anyway-cancel'].includes(kind)) return;
        act(kind, mine ? own.id : '', document.body);
        renderComposer();
      },
      /** A model or effort chosen in the box's sheet: `setting.set`, as the chip's menu sends it. */
      setting(cat, value) {
        const a = chipAct(cat, canSet() && composer.mode === 'send');
        if (nativeBox() && !cmd.busy && a.kind === 'menu' && (a.options || []).some(o => o.value === value)) chooseSetting(cat, value);
      },
      /** A setting chosen in the agent's own picker: its command typed, the terminal shown (the chip's click). */
      picker(cat) {
        const a = chipAct(cat, canSet() && composer.mode === 'send');
        if (nativeBox() && !cmd.busy && a.kind === 'terminal') post({ type: 'pickerInTerminal', text: a.command });
      },
      /** The ring's popover, drawn by the box, opened or closed (`open` omitted: toggled). Open: the state's
       *  `context.detail` carries the agent's breakdown (read now, once per version; opened again after a failed
       *  read: read again). Opens whenever there is a reading, with or without a breakdown. */
      context(open) {
        if (!nativeBox()) return;
        const want = open == null ? !ctxNative.open : !!open;
        if (!want || composer.mode === 'readonly' || !ctxRing()) { closeNativeCtx(); return; }
        const bd = ctxNow().breakdown;
        if (bd && bd.content) readBreakdown(bd, true);
        if (!ctxNative.open) { ctxNative.open = true; ctxNative.timer = setInterval(syncNative, 30000); }
        syncNative();
      },
      /** "+": the host's pickers (Photo Library, Choose Files), as the web composer's menu. */
      attach(source) { if (nativeBox() && atts.policy && composer.mode === 'send') post({ type: 'attachPick', source: source === 'photos' ? 'photos' : 'files' }); },
      /** A chip's × or Retry (not while its message is on its way: the chips go with it). */
      file(kind, id) { if (nativeBox() && !locked() && id) post({ type: kind === 'retry' ? 'attachRetry' : 'attachRemove', id: String(id) }); },
      /** Esc's part: a send waiting for its uploads is cancelled. */
      cancelQueued() { if (nativeBox() && atts.queued) { atts.queued = false; renderAtts(); renderSend(); announce('Send cancelled'); } },
      /** The box took the keyboard: the page's popovers over it close. */
      focused() { if (nativeBox()) { closeLinkMenu(); closeCtxPop(); } },
      /** Text dropped on the box: at the draft's end, a quote out of a transcript as a Markdown quote. */
      drop(text, quote) { if (text) dropIntoDraft(String(text), !!quote); },
      /** A sub-agent row of the box's task sheet: its conversation, shown by the app inside that sheet
       *  (`openChild` with `sheet`, as the phone's own Open; the page keeps its state chip current). */
      task(id) {
        if (!nativeBox()) return;
        const t = native.work && native.work.tasks.find(x => x.id === id);
        if (!t || !t.child_conversation) return;
        sheetChild = { id: t.child_conversation, state: taskStateOf(t.child_conversation) };
        post({ type: 'openChild', conversationId: t.child_conversation, title: taskName(t), sheet: true, state: sheetChild.state });
      },
      /** For the checks: the state the box draws now. */
      state() { return JSON.stringify(nativeState()); },
    },
    /** {chips: [{id, name, size, sent, state, error?, mime?, thumb?, retry?, local?}], policy?: {maxBytes, maxCount}} */
    setAttachments(o) { if (typeof o === 'string') o = JSON.parse(o); setAttachments(o); },
    attachments() { return JSON.stringify({ chips: atts.chips.map(x => ({ id: x.id, state: x.state, name: x.name })), policy: atts.policy, queued: !!atts.queued, add: !!($('#composer-add') && !$('#composer-add').hidden) }); },
    imageViewer() { return JSON.stringify({ open: iv.open, i: iv.i, n: iv.list.length, scale: iv.scale, fit: iv.fit, natural: iv.natural }); },
    linkMenuAdd(m) { if (typeof m === 'string') m = JSON.parse(m); linkMenuAdd(m); },
    reset(o) {
      promptHistory = null; promptHistoryComposing = false;
      Object.assign(cmd, { list: null, asked: false, sel: 0, closedFor: null, chipMenu: null, busy: null, note: null });
      const key = o && typeof o.draftKey === 'string' ? o.draftKey : draftKey;
      const saved = o && typeof o.draft === 'string' ? o.draft : '';
      if (key !== draftKey) {
        // Another conversation: the draft and the held messages stay with the one they were typed for
        // (a save still waiting goes now, under its key); the composer takes the new one's saved draft.
        if (draftTimer != null) keepDraftNow();
        // Its sends stay with it too: a receipt that comes after the switch changes nothing here, and a send
        // waiting for its uploads ends (a draft carried over waits for a press in the new conversation).
        own = null; receipt = null; outbox = []; letGo.clear(); takingBack.clear(); unblocked = false; gateLetGo = null; anyway = null; anywayEntry = null;
        atts.queued = false; renderAtts(); renderSend();
        const old = draftKey;
        draftKey = key;
        // A launch's hand-over is the same conversation going on: its card stays.
        if (!(launch || launchLeft) || old == null) switchDock(old, key);
        if ((launch || launchLeft) && old != null) {
          // A launch's hand-over (03.03 §2.2): this is the session the agent started. The composer's text and
          // the messages waiting for the agent go with it (one sent is in its record; one on its way says what
          // became of it when its result comes); the pane's own key keeps nothing.
          heldMsgs = heldMsgs.filter(h => h.why === 'launch' && h.state !== 'sent');
          if (saved.trim() && saved !== draft) draft = draft ? saved + '\n' + draft : saved;
          post({ type: 'draft', text: '', key: old });
          keepDraftNow();
          launch = null; launchStall = null; launchCarried = true;
          syncComposer();
        } else if (o.carry && old != null) {
          // The terminal's chat binding moved to another conversation (`carry`, the host's: the same terminal,
          // another conversation). What was typed for this terminal's chat goes with it, its held messages as
          // text; after that conversation's own saved draft, so both are kept and neither overwrites the other.
          // The old key keeps nothing.
          const mine = draftToKeep();
          heldMsgs = []; launchCarried = false; heldLaunch = null;
          draft = !mine || mine === saved ? saved : saved.trim() ? saved + '\n' + mine : mine;
          if (mine) { post({ type: 'draft', text: '', key: old }); keepDraftNow(); }
        } else {
          heldMsgs = []; launchCarried = false; heldLaunch = null;
          draft = saved;
        }
        renderOutbox();
        const ta = $('#composer-input'); if (ta) { ta.value = draft; autosize(ta); }
        renderLock();
      } else if (heldMsgs.length) {
        // The same conversation again: its held messages become the draft (as the saved draft has them).
        // Those waiting for an agent to start keep waiting, except one on its way as prompt.submit (the
        // outbox says what became of it: never sent twice).
        if (own && own.held) {
          const h = heldMsgs.find(x => x.id === own.held);
          if (h && h.why === 'launch') dropHeld(h.id);
          own = null;
        }
        const waiting = heldMsgs.filter(h => h.why === 'launch');
        if (waiting.length < heldMsgs.length) { heldMsgs = heldMsgs.filter(h => h.why !== 'launch'); draft = draftToKeep(); }
        heldMsgs = waiting; renderOutbox();
      }
      launchLeft = false;
      // A check that moved the chat to the session the agent named ends here: the new conversation's state says the rest.
      verify = null;
      // Sends in the transcript are placed again against the new record; a prompt on its way whose text
      // is the draft is the composer's own again (the page made again while it was on its way).
      handoff.clear(); sentAfter.clear(); sentDrawn = new Map(); adoptOwn = !own;
      store.clear(); projMemo.prev = null; noticeKeys.clear(); ui.open.clear(); ui.moreBy.clear(); gapRetries.clear(); workLoads = new WorkLoads(false); loadReqs.clear(); contents.clear(); contentRows.clear(); pending.clear(); dismissedHere.clear();
      doneSeen.clear(); clearTimeout(autoDismissTimer); autoDismissTimer = null;
      list.h.clear(); list.markDirty(0); for (const d of list.dom.values()) d.el.remove(); list.dom.clear();
      list.following = true; list.newCount = 0; loadingEarlier = false; lastDock = null;
      list.pendingAnchor = null; list.lastAnchor = null; list.acted = null; hiddenPos = null; posSent = null; clearTimeout(posTimer);
      list.lead = 0; list.snap = true; list.stopMotion(); list.shown = new Map();
      // The host's opening of a conversation (it carries the key) gives its reading position, or none. A bare reset
      // (the record read anew, as on the opening's first read) keeps a position no items have used yet.
      if (o && (typeof o.draftKey === 'string' || o.position)) restorePos = o.position && typeof o.position === 'object' ? o.position : null;
      loaded = false; loadError = null; clearTimeout(buildingTimer); buildingTimer = null;
      stats.t0 = performance.now() - ((o && o.sinceMs) || 0); stats.firstContentMs = null;
      // A new load: its first frame showing it is watched for; what was watched in the one before goes with it.
      Object.assign(paintWait, { open: true, stop: false, older: null, cards: null }); paintWait.sends.clear(); paintQueue = [];
      closeViewer(); closeChild(); closeCtxPop(); bdCache.clear(); bdReads.clear(); ctxPop.open.clear();
      schedule(true);
    },
    /** The watch ended (host `.closed`): before anything loaded, the list says so instead of loading forever. */
    closed(reason) {
      if (!loaded) { loadError = reason ? reasonText(reason, reason) : 'The connection to the machine ended'; schedule(true); }
    },
    apply(p) {
      if (typeof p === 'string') p = JSON.parse(p);
      const askedBefore = askingTools(), rereadBefore = canReread();
      // What was read and is taken away (a new snapshot left it out, or holds it as its head again) is read again
      // when what needs it is open (03.03 §8.3 "Read counts while held").
      store.apply(p, workLoads);
      // Retry on gaps follows the capability: their rows are drawn again when it comes or goes.
      if (canReread() !== rereadBefore) for (const it of store.items) if (it.kind === 'gap') list.invalidate(it.id);
      // Loaded once there is something to show, or the source has read the record (`index_state` not
      // `building`): a snapshot of a record not read yet has no items, and showing it as an empty
      // conversation left a blank list (on the iPhone). A record still not read after a while is
      // shown as it is (empty) rather than loading forever.
      if (p.header && !loaded) {
        const building = store.header.index_state === 'building' && !store.items.length;
        if (!building) { loaded = true; loadError = null; needProject = true; clearTimeout(buildingTimer); buildingTimer = null; }
        else if (!buildingTimer) buildingTimer = setTimeout(() => { buildingTimer = null; if (!loaded) { loaded = true; needProject = true; schedule(true); } }, BUILDING_MAX_MS);
      }
      if (p.header && p.header.has_more === false) loadingEarlier = false;
      if (p.header && 'live' in p.header) {
        markStale();
        onAnswer({ type: 'live', requests: (p.header.live && p.header.live.requests) || [] });
        const asked = askingTools();
        if (asked !== askedBefore) for (const r of list.rows) if (r.items && r.items.some(x => askedBefore.includes(x.id) || asked.includes(x.id))) list.invalidate(r.key);
        // A request gone (answered anywhere): its choices and typed text go with it; kept while this page's answer
        // to it is on its way (the request may be read again before the answer's result).
        const sending = answerOnItsWay();
        for (const m of [picks, ptexts, qpicks]) for (const k of [...m.keys()]) if (!(sending && sending.requestId === k) && !((p.header.live && p.header.live.requests) || []).some(x => x.id === k)) m.delete(k);
      }
      schedule(true);
      if (p.header && ('live' in p.header || 'capabilities' in p.header || 'info' in p.header)) renderComposer();
      // Messages handed over from a launch go once the capabilities allow it (pump).
      if (p.header && 'capabilities' in p.header) pump();
      if (child.open && p.header && 'live' in p.header) renderChild();
      if (p.header && 'live' in p.header) syncSheetChild();
      if (p.header && 'live' in p.header) autoDismiss();
      return store.items.length;
    },
    // A page done: what waited behind it (reading ahead) may go (the next frame).
    setLoading(on, error) { loadingEarlier = !!on; if (error) { stats.pageError = error; paintWait.older = null; } schedule(true); },
    /** Latency debug on or off (see the contract at the top): `painted` notices after the frames that show what
     *  traced actions wait for. Off: none, and nothing is watched. */
    setLatencyTracing(on) {
      tracing = !!on;
      if (!tracing) { paintQueue = []; paintWait.stop = false; paintWait.older = null; paintWait.cards = null; paintWait.sends.clear(); }
    },
    content(req, r) { onContent(req, typeof r === 'string' ? JSON.parse(r) : r); },
    contentSize(req, r) { onContentSize(req, typeof r === 'string' ? JSON.parse(r) : r); },
    /** A `loadItems` answered (after its items were pushed): what it read is no longer loading; failed, it says so. */
    itemsResult(r) {
      if (typeof r === 'string') r = JSON.parse(r);
      const q = r && loadReqs.get(r.req);
      if (!q) return;
      loadReqs.delete(r.req);
      if (q.ahead) {
        // Read ahead: nothing was shown loading in its fold; failed, a click asks again. A changes card's file that
        // waited on it is drawn again (it said Loading… for it).
        for (const id of q.ids) q.wl.aheadSet.delete(id);
        if (r.error) for (const id of q.ids) q.wl.asked.whole.delete(id);
        if (q.wl.child) { if (child.open && child.loads === q.wl) renderChild(); } else if (q.wl === workLoads) { invalidateHolding(q.ids); schedule(true); }
        return;
      }
      for (const id of q.ids) { q.wl.busySet.delete(id); if (r.error) q.wl.failedSet.add(id); }
      // An open fold's members came: their whole items next, ahead of a click.
      if (!r.error && q.runs && !q.since) q.wl.ahead.push(q.ids);
      if (q.wl.child) { if (child.open && child.loads === q.wl) renderChild(); return; }
      if (q.wl !== workLoads) return;
      invalidateHolding(q.ids);
      schedule(true);
    },
    setMeta(m) {
      // A setting that decides which rows there are toggled (Show items Yahui can't display, Show hook
      // events): the same rows drawn again, the reading position kept, nothing counted as new.
      const show = !!m.showUnrenderable, hooks = !!m.showHooks;
      const toggled = show !== !!meta.showUnrenderable || hooks !== !!meta.showHooks;
      const kept = !!meta.keepInnerScroll;
      Object.assign(meta, m, { showUnrenderable: show, showHooks: hooks });
      if (kept !== !!meta.keepInnerScroll) setInnerScroll(!!meta.keepInnerScroll);
      if (toggled) quietRows = true;
      // The panel and the rows (below) are drawn again whatever changed: each only where a setting shows in it.
      if (child.open) renderChild();
      document.documentElement.dataset.provider = m.provider || '';
      // The host supplies both modes. Switching appearance or palette needs no Markdown reparse.
      const root = document.documentElement;
      root.toggleAttribute('data-markdown-colors', !!meta.markdownColors?.strong);
      for (const role of ['h1','h2','h3','h4','h5','h6','strong','em','code','link','marker','quote']) {
        const pair = meta.markdownColors?.[role];
        const key = '--md-' + role;
        if (Array.isArray(pair) && pair.length === 2 && pair.every(n => Number.isInteger(n) && n >= 0 && n <= 0xffffff)) {
          const colors = pair.map(n => '#' + n.toString(16).padStart(6, '0'));
          root.style.setProperty(key, 'light-dark(' + colors.join(',') + ')');
        } else root.style.removeProperty(key);
      }
      // The sub-agent sheet (touch): this page shows a sub-agent, read-only: no composer, one footer note.
      document.body.classList.toggle('sa-sheet', !!meta.subagentSheet);
      // Settings › Chat: what came before a compaction greyed (the default) or as the rest.
      document.documentElement.dataset.compacted = meta.dimCompacted === false ? 'plain' : 'dim';
      // Settings › Chat › Message width: the column's maximum width (chat.css); the panel beside it follows.
      document.documentElement.dataset.msgWidth = ['narrow', 'wide', 'full'].includes(meta.messageWidth) ? meta.messageWidth : 'standard';
      layoutChildBeside();
      autoDismiss();
      syncComposer();
      list.invalidateAll(); schedule(true); renderComposer();
    },
    setTheme(t) { const was = document.documentElement.dataset.theme; document.documentElement.dataset.theme = t; if (was !== t) redrawDiagrams(); },
    setComposer(c) {
      // Kept for the conversation; while there is a launch the page decides the composer (syncComposer).
      hostComposer = Object.assign({}, hostComposer, c);
      if (hostComposer.sendReason !== 'outcome_unknown') unblocked = false;
      syncComposer();
      if (c.draft != null && !draft) draft = c.draft;
      renderComposer();
      pump();
    },
    /** The terminal's launch (`Terminal.launch`, 03.03 §2.2) or null: see the contract at the top. */
    setLaunch(l) {
      if (typeof l === 'string') l = JSON.parse(l);
      l = l && typeof l === 'object' ? l : null;
      const was = launch;
      if (!was && !l) return;
      launch = l;
      heldLaunch = l && l.state === 'ready' ? l : null;
      if (l) {
        launchLeft = false; launchCarried = false;
        // The host's placeholder (no id until the catalog shows the launch) is this launch.
        if (was && !was.id) for (const h of heldMsgs) if (h.why === 'launch' && !h.lid) h.lid = l.id;
        // Messages typed for another launch (it ended without a conversation, said or not) are never sent by
        // this one: the sent ones are not shown with it, the waiting ones are a draft again, one on its way
        // says what became of it (refused, it is a draft too).
        heldMsgs = heldMsgs.filter(h => !(h.why === 'launch' && h.lid !== l.id && h.state === 'sent'));
        returnWaiting(null, h => h.lid !== l.id);
        // The terminal is needed: the waiting messages go back into the composer, as a draft.
        if (!Q.launchView(l, meta.agentName).holds) returnWaiting();
      } else {
        // Gone. On a binding the host shows the conversation first (the hand-over, in reset), so a launch still
        // shown here ended without one (declined, the agent or the terminal gone, the start refused): its
        // waiting messages are a draft again, never sent by a later launch.
        launchLeft = true;
        returnWaiting();
      }
      if (launchStall && launchStall !== launchSig()) launchStall = null;
      syncComposer();
      // The ask answered (anywhere) or gone: its answer in flight goes with it.
      onAnswer({ type: 'live', requests: liveRequests() });
      renderComposer();
      pump();
    },
    /** `launchSend`'s result: {id (the launchSend's), receipt: delivered | refused | unknown, reason?, message?, commandId?,
     *  overridable?, diagnosis?}.
     *  Refused not_ready or launch_ended: it waits again, not sent again until its launch changes (or is handed
     *  over); its launch gone without a conversation, or replaced: back into the composer. */
    launchSendResult(r) {
      if (typeof r === 'string') r = JSON.parse(r);
      const h = r && heldMsgs.find(x => x.why === 'launch' && x.sendId && x.sendId === r.id);
      if (!h) return;
      if (r.commandId) h.commandId = r.commandId;
      // Delivered after the launch went (handed over): the conversation's record shows it, the row goes.
      if (r.receipt === 'delivered') { if (launch) h.state = 'sent'; else dropHeld(h.id); }
      else if (r.receipt === 'unknown') { h.state = 'unknown'; returnWaiting(); }
      else if (r.receipt === 'refused' || r.error) {
        h.sendId = null;
        const ours = launch ? h.lid === launch.id : launchCarried;
        // (One sent anyway is never sent again by itself: it is the composer's again, with its refusal.)
        if ((r.reason === 'not_ready' || r.reason === 'launch_ended') && ours && !h.force) { h.state = null; launchStall = launchSig(); }
        else {
          heldMsgs = heldMsgs.filter(x => x !== h);
          returnWaiting(h);
          receipt = refused(r.reason, r.message || r.error, r, { tray: false });
        }
      }
      keepDraftNow();
      renderComposer();
      pump();
    },
    setDraft(t) { promptHistory = null; draft = t || ''; renderComposer(); },
    /** `editQueued`'s answer: {texts: [...]} (what the agent gave back, in its order) or {receipt: 'refused', reason, message}. */
    takenBack(r) {
      if (typeof r === 'string') r = JSON.parse(r);
      // What came back has left the outbox; what did not is drawn where it is again.
      if (takingBack.size) { takingBack.clear(); schedule(true); }
      if (r && r.receipt === 'refused') { receipt = { reason: r.reason, message: r.message }; renderOutbox(); return; }
      takeBackIntoComposer(r && r.texts);
      renderOutbox();
    },
    /** The sheet showing `id` was closed (touch). */
    sheetClosed(id) { if (sheetChild && sheetChild.id === id) sheetChild = null; },
    /** `agent.commands` for this conversation (null: unavailable). */
    commands(list) {
      if (typeof list === 'string') list = JSON.parse(list);
      cmd.list = list || { commands: [], settings: [], notes: [] };
      renderComposer();
    },
    /** "Check session" answered ({commandId, receipt, reason?, message?, result: VerifySessionResult | null,
     *  conversationId: this page's}). Verified: the warning goes with the capabilities that follow; when the agent
     *  named another conversation (`result.conversation_id`) the pane moves to it, and until then it is still checking.
     *  Not verified, or refused before anything was typed: the reason under the warning, the button back. */
    verifyResult(r) {
      if (typeof r === 'string') r = JSON.parse(r);
      r = r || {};
      const res = r.receipt === 'delivered' && r.result && typeof r.result === 'object' ? r.result : null;
      if (r.receipt === 'refused' && r.commandId) post({ type: 'dismiss', commandId: r.commandId });
      // No check runs here any more: the page was reset for another conversation before this answer came (a check
      // that moved the chat is often answered after the move). That reset ended the check; nothing of it is left.
      if (!(verify && verify.busy)) return;
      if (res && res.outcome === 'verified') {
        const moves = !!res.conversation_id && !!r.conversationId && res.conversation_id !== r.conversationId;
        verify = moves ? { busy: true, commandId: r.commandId || null, moving: true } : null;
        announce('Session checked');
      } else if (res) {
        verify = { note: verifyWords(res.outcome === 'not_verified' ? res.reason : null) };
        announce(verify.note);
      } else if (r.receipt === 'refused') {
        verify = { note: verifyWords(r.reason, r.message) };
        announce(verify.note);
      } else if (r.receipt === 'pending' && r.commandId) {
        verify = { busy: true, commandId: r.commandId };
      } else verify = null;
      renderComposer();
    },
    /** A setting change's receipt and result. */
    settingResult(r) {
      if (typeof r === 'string') r = JSON.parse(r);
      const asked = cmd.busy;
      cmd.busy = null;
      const cat = (asked && asked.category) || r.category, value = (asked && asked.value) || r.value;
      const n = C.settingNote(r, meta.agentName);
      const res = r.receipt === 'delivered' && r.result;
      if (cat && value && (r.receipt === 'unknown' || (res && res.confirmed === false && !res.reason))) {
        // Not confirmed: quiet, "~" on the chip and the rest in its tooltip (design, Config changes).
        cmd.unconfirmed = { category: cat, value, at: new Date().toISOString() };
        cmd.note = null;
      } else {
        cmd.note = n ? { text: n.text || reasonText(n.reason, r.message), terminal: n.terminal || Q.helpsInTerminal(n.reason) } : null;
        if (cat && (r.receipt === 'refused' || r.error || (n && n.failed))) {
          // Rollback: the chip is back on the observed value, outlined for settle-linger.
          const f = cmd.failed = { category: cat };
          setTimeout(() => { if (cmd.failed === f) { cmd.failed = null; renderComposer(); } }, Q.SETTLE_LINGER);
        }
        // Confirmed: the chip shows the value the agent was seen on until its reading catches up.
        if (cat && res && res.confirmed === true) {
          const ch = chipFor(cat);
          cmd.confirmed = { category: cat, value: res.observed || value, was: ch ? ch.value : null };
        }
      }
      // A model that does not take the current effort: the effort follows, as the agent's own picker does
      // (the first of the model's efforts the effort choices offer).
      if (cat === 'model' && res && !res.reason && canSet()) {
        const ef = chipFor('effort'), next = C.effortAfter(cmd.list, modelNow(), ef ? ef.value : null);
        if (next) { chooseSetting('effort', next); return; }
      }
      renderComposer();
    },
    setOutbox(entries) {
      outbox = entries || [];
      const ids = new Set(outbox.map(cid)), was = locked();
      // The page made again while its send was on its way: the composer follows it again.
      if (adoptOwn) {
        adoptOwn = false;
        const o = !own && draft.trim() ? outbox.find(o => o.kind === 'prompt.submit' && o.text === draft && (o.unconfirmed || o.receipt === 'pending' || o.receipt === 'unknown')) : null;
        if (o) own = { id: cid(o), snap: new Set(), state: 'pending', seen: true, text: draft, held: null, after: null };
      }
      followOwn();
      // A delivered send in the transcript that left the outbox (its record is on its way): kept until the record is drawn.
      for (const [id, s] of sentDrawn) if (!ids.has(id) && !letGo.has(id) && s.state === 'delivered') handOff(id, s.text, sentAfter.get(id));
      for (const id of [...letGo]) if (!ids.has(id)) letGo.delete(id);
      for (const id of [...takingBack]) if (!ids.has(id)) takingBack.delete(id);
      for (const id of [...sentAfter.keys()]) if (!ids.has(id) && !handoff.has(id)) sentAfter.delete(id);
      // The dock leaves held messages the outbox shows to their rows; the transcript draws the sends.
      schedule(true);
      // A session check whose submission returned pending: its final record leaves the outbox (the state says what
      // it bound), a refusal is said on the warning, an unknown result by its line in the tray.
      if (verify && verify.busy && verify.commandId && !verify.moving) {
        const o = outbox.find(x => cid(x) === verify.commandId);
        if (!o || o.receipt === 'unknown' || o.unconfirmed) verify = null;
        else if (o.receipt === 'refused') { verify = { note: verifyWords(o.reason, o.message) }; post({ type: 'dismiss', commandId: cid(o) }); }
      }
      // An answer's final receipt (when its submission returned pending).
      for (const o of outbox) {
        const id = o.commandId || o.command_id;
        if (o.kind === 'request.answer' && answerState.inflight && answerState.inflight.commandId === id && o.receipt !== 'pending') onAnswer({ type: 'result', commandId: id, receipt: o.receipt, reason: o.reason, message: o.message });
      }
      if (was !== locked()) renderComposer(); else { renderOutbox(); renderLock(); }
      pump();
    },
    /** Retry on a gap answered (retryGap): recovered stays "Retrying…" until the reset replaces the
     *  gap; otherwise the Retry comes back with a short reason. */
    gapRetryResult(id, r) {
      if (typeof r === 'string') r = JSON.parse(r);
      if (!id) return;
      if (r && r.outcome === 'recovered') { announce('Read again'); return; }
      const why = rereadWords(r ? r.reason : null);
      gapRetries.set(id, { reason: why });
      announce(why);
      list.invalidate(id); schedule();
    },
    answerResult(r) {
      if (typeof r === 'string') r = JSON.parse(r);
      if (r.commandId && answerState.inflight) answerLabels.set(r.commandId, answerState.inflight.label);
      onAnswer({ type: 'result', requestId: r.requestId, commandId: r.commandId, receipt: r.receipt, reason: r.reason, message: r.message });
      renderOutbox();
    },
    focusCard,
    dismissPopups,
    /** For the checks: the live state and capabilities as the page holds them (to construct a request on top). */
    __headerJSON() { return JSON.stringify({ live: store.header.live || null, capabilities: store.header.capabilities || {} }); },
    /** A send's receipt when its submission returned ({receipt, reason?, message?, commandId?}; `stop`,
     *  `steer`: theirs, only when refused; `retry`: a Retry's new command). */
    /** This device's recent sends with attachments ({sends: [{commandId, blocks}], images: [{path, dataUrl, full}]};
     *  01.07 "Shown at once"): a send's row draws its blocks, and an image block of that path draws the image
     *  from here, before and after the record arrives. Given before the send's result. */
    sentAttachments(o) {
      if (typeof o === 'string') o = JSON.parse(o);
      for (const x of o.sends || []) { sentAtts.delete(x.commandId); sentAtts.set(x.commandId, x.blocks || []); }
      while (sentAtts.size > 32) sentAtts.delete(sentAtts.keys().next().value);
      for (const x of o.images || []) {
        const k = 'att:' + x.path + '@a', old = seeds.get(k);
        if (old && old.full && !x.full) continue;
        seeds.delete(k); seeds.set(k, { dataUrl: x.dataUrl, full: !!x.full });
        // Asked for already: this copy now (an answer whole still replaces a smaller copy).
        const st = contents.get(k);
        if (st && !(st.dataUrl && !st.preview)) Object.assign(st, { loading: !!st.loading && !x.full, dataUrl: x.dataUrl, preview: !x.full, error: null, gone: false, tooLarge: false });
      }
      while (seeds.size > 12) seeds.delete(seeds.keys().next().value);
      if ((o.sends || []).length || (o.images || []).length) { list.invalidateAll(); schedule(true); }
    },
    sendResult(r) {
      if (typeof r === 'string') r = JSON.parse(r);
      const failed = r.receipt === 'refused' || !!r.error;
      if (r.anyway) { anywayEntry = null; schedule(true); }
      if (!own || r.stop || r.steer || r.anyway || !!r.retry !== !!own.retry) {
        // A stop's, a steer's, a Retry's or a Send anyway's of a message in the transcript: only a refusal is
        // said. After a switch to another conversation: nothing.
        if (failed && (r.stop || r.steer || r.retry || r.anyway)) { receipt = refused(r.reason, r.message || r.error, null, { tray: true }); renderOutbox(); }
        if (failed && r.stop) paintWait.stop = false;
        return;
      }
      const id = r.commandId || (failed ? null : presumedOwn());
      if (id) own.id = id;
      if (failed) ownRefused(r.reason, r.message || r.error, r);
      // A held message sent by its own Send: it leaves the held rows (unknown: the transcript says it); the composer's draft stays.
      else if (!id || r.receipt === 'delivered' || (own.held && r.receipt === 'unknown')) ownDone(false, r.receipt === 'unknown');
      else { own.state = r.receipt === 'unknown' ? 'unknown' : 'pending'; followOwn(); }
      schedule(true);
      renderComposer();
      pump();
    },
    // Every push names the panel's watch it is for (`open`, sent with `openChild`): one for another watch, an
    // earlier opening or a closed panel's, changes nothing.
    child: {
      apply(p, open) {
        if (!child.open || open !== child.opening) return;
        if (typeof p === 'string') p = JSON.parse(p);
        child.store.apply(p, child.loads);
        if (p.header && !child.loaded && (child.store.items.length || child.store.header.index_state !== 'building')) { child.loaded = true; child.error = null; }
        if (!child.loaded && !child.buildingTimer) child.buildingTimer = setTimeout(() => { child.buildingTimer = null; if (child.open && !child.loaded) { child.loaded = true; renderChild(); } }, BUILDING_MAX_MS);
        renderChild();
      },
      /** The sub-agent's watch could not start or ended before anything came. */
      failed(reason, open) { if (!child.open || open !== child.opening || child.loaded) return; child.error = reasonText(reason, reason) || 'The connection to the machine ended'; renderChild(); },
      /** The sub-agent's record was read anew (its generation changed): the next push holds all of it, so none of
       *  the earlier one's items stay. Drawn with that push. */
      reset(open) {
        if (!child.open || open !== child.opening) return;
        child.store = new Store(); child.loads = new WorkLoads(true); child.noticeKeys = new Map();
      },
      close: closeChild,
    },
    // For the checks: state as numbers and keys, never content.
    debug() {
      list.layout();
      const types = {};
      for (const r of list.rows) types[r.type] = (types[r.type] || 0) + 1;
      const firstVisible = list.rows.length ? list.rows[list.rowAt(Math.max(0, scroller.scrollTop - list.headerOffset()))].key : null;
      const live = store.header.live;
      return JSON.stringify({
        items: store.items.length, rows: list.rows.length, types, rendered: list.dom.size, loaded, loadError,
        renderedKeys: [...list.dom.keys()].slice(0, 400),
        following: list.following, newCount: list.newCount, pill: !pill.hidden,
        scrollTop: Math.round(scroller.scrollTop), scrollHeight: scroller.scrollHeight, clientHeight: scroller.clientHeight,
        firstVisible, hasMore: !!store.header.has_more, loadingEarlier, open: [...ui.open],
        kinds: store.items.reduce((m, it) => (m[it.kind] = (m[it.kind] || 0) + 1, m), {}),
        unrenderable: { shown: !!meta.showUnrenderable, hidden: hiddenItems },
        hooks: { shown: !!meta.showHooks },
        contents: [...contents.entries()].map(([k, v]) => ({ k, loading: !!v.loading, whole: !!v.whole, error: v.error || null, size: v.size, lines: v.lines || null, head: v.head ? v.head.length : 0, tail: v.tail ? v.tail.length : 0 })),
        dock: { strips: [...dockEl.querySelectorAll('#dock-activity .tb')].map(x => x.textContent.slice(0, 80)), cards: dockEl.querySelectorAll('.yx-card').length, requests: (live && live.requests || []).length },
        // Request cards: ids, kinds, which options are enabled, the status line's kind (no content but option labels, which are the source's).
        cards: [...dockEl.querySelectorAll('.yx-card.req')].map(c => ({ id: c.dataset.req, flat: c.classList.contains('ro'),
          options: [...c.querySelectorAll('[data-act="answer"], .yx-choice')].map(b => ({ id: b.dataset.opt, label: (b.querySelector('.lb, span') || b).textContent.trim().slice(0, 60), enabled: !b.disabled && !b.classList.contains('off'), on: b.classList.contains('on') })),
          submit: c.querySelector('[data-act="submit"]') ? !c.querySelector('[data-act="submit"]').disabled : null,
          status: (c.querySelector('.ronote[role="status"]') || {}).textContent || null, terminal: !!c.querySelector('[data-act="open-terminal"]'),
          diff: c.querySelectorAll('.yx-diff tr.add, .yx-diff tr.del').length, plan: !!c.querySelector('.plan .bd'), choices: c.querySelectorAll('.yx-choice small').length })),
        answer: { inflight: answerState.inflight ? answerState.inflight.optionId : null, note: answerState.note ? answerState.note.reason : null, held: !!(answerState.holdUntil && Date.now() < answerState.holdUntil) },
        hint: ($('#tray .hint') || {}).textContent || null,
        menu: (() => { const m = menuState(); return { open: !!m, rows: m ? m.rows.map(r => r.c.text) : [], total: m ? m.total : 0, loading: !!(m && m.loading), sel: cmd.sel,
          chipMenu: cmd.chipMenu, chipFilter: $('#chipmenu-filter') ? cmd.chipQuery : null, chipRows: [...chipEl.querySelectorAll('[data-setting]')].map(r => r.dataset.setting), chipSel: cmd.chipSel,
          warning: ($('#cmdmenu .cmdwarn') || {}).dataset ? ($('#cmdmenu .cmdwarn') || { dataset: {} }).dataset.kind || null : null,
          commands: cmd.list ? (cmd.list.commands || []).length : null, busy: cmd.busy ? cmd.busy.value : null, unconfirmed: cmd.unconfirmed ? cmd.unconfirmed.value : null, note: cmd.note ? cmd.note.text : null }; })(),
        chips: [...document.querySelectorAll('#composer [data-chip]')].map(b => ({ cat: b.dataset.chip, label: b.textContent, enabled: !b.disabled, busy: b.classList.contains('pend') })), focus: document.activeElement ? (document.activeElement.dataset.fk || document.activeElement.id || document.activeElement.tagName) : null,
        composer: { mode: composer.mode, reason: composer.reason, canSend: !!composer.canSend, sendReason: composer.sendReason || null, draftLength: draft.length,
          inputDisabled: !!($('#composer-input') || {}).disabled, placeholder: ($('#composer-input') || {}).placeholder || null, sendDisabled: !!($('#composer-send') || {}).disabled, stopMode: sendIsStop(), outbox: outbox.map(o => o.receipt), receipt: receipt && receipt.reason },
        viewer: viewer ? { lines: viewer.lines.length, done: viewer.done } : null,
        child: child.open ? { items: child.store.items.length } : null,
        activity: live && live.activity ? live.activity.state : null,
        // A launch: its state and the view drawn for it; the held messages' kinds and states (no text).
        launch: launch ? { id: launch.id, state: launch.state, view: Q.launchView(launch, meta.agentName).view, shown: !$('#launch').hidden } : null,
        held: heldMsgs.map(h => ({ why: h.why, state: h.state || 'waiting' })),
        theme: document.documentElement.dataset.theme || null, reduceMotion: reduceMotion(),
        stats,
      });
    },
    /** Positions of named elements (for clicks by the checks), in page coordinates. */
    frames(selector) {
      return JSON.stringify([...document.querySelectorAll(selector)].slice(0, 50).map(el => { const r = el.getBoundingClientRect(); return { x: r.x, y: r.y, w: r.width, h: r.height, key: (el.closest('.row') || {}).dataset ? el.closest('.row') && el.closest('.row').dataset.key : null, text: (el.getAttribute('aria-label') || el.className || '').slice(0, 60) }; }));
    },
    /** The message at a page point and what its Copy copies (for the checks): {id, text} or null. */
    copyTextAt(x, y) {
      const m = messageAt(document.elementFromPoint(x, y));
      return JSON.stringify(m ? { id: m.it.id, text: messageCopyText(m) } : null);
    },
    /** The page's selected text (for the checks). */
    selectedText() { return String(getSelection() || ''); },
    selectionText,
    act(kind, target) { act(kind, target, document.querySelector(`[data-act="${kind}"][data-target="${CSS.escape(target || '')}"]`) || document.body); },
    /** Scrolls so the row `key` (or the row holding item `key`) is at the top. */
    reveal(key) { return revealRow(key); },
    rowKeys(type) { return JSON.stringify(list.rows.filter(r => !type || r.type === type).map(r => r.key)); },
    scrollBy(dy) { list.following = false; scroller.scrollTop += dy; schedule(); return scroller.scrollTop; },
    scrollToTop() { list.following = false; scroller.scrollTop = 0; schedule(); },
    jumpToLatest,
    monitor(on) {
      lastFrame = 0;
      if (!on) { monitoring = 0; return JSON.stringify(Object.assign({}, stats, { timeOrigin: performance.timeOrigin })); }
      const run = ++monitorRuns;
      monitoring = run;
      Object.assign(stats, { longFrames: 0, maxFrameMs: 0, frames: 0, stalls100: 0, long: [] });
      requestAnimationFrame(t => monitor(run, t));
      tickAt = 0; tickGap = 0;
      ticker.port2.postMessage(0);
      return JSON.stringify(stats);
    },
  };

  // A frame later: set in the observer, the dock's height resized what it and the list observe in the
  // same pass (a ResizeObserver loop, WebKit on the phone layout).
  // --dock-h: the dock's height (the list's bottom padding and Jump to latest clear it);
  // --list-bottom: from the top of the first thing the dock draws (the strips and cards, the tray, the
  // `/` menu, else the composer) to the pane's bottom: the list, and so its scroll bar, ends there.
  // Strips and cards that leave the list no height (taller than the pane) lie over it instead, the list
  // ending at the composer: a list of no height reads as hidden, and frame() then draws nothing, the dock
  // included. A chip's menu is not the dock's: it lies over the list, and follows the composer's top here.
  new ResizeObserver(() => requestAnimationFrame(() => {
    if (cmd.chipMenu) placeChipMenu();
    const root = document.documentElement.style, pane = $('#pane');
    root.setProperty('--dock-h', css(dockEl.getBoundingClientRect().height) + 'px');
    const topOf = s => { const x = $(s), b = x && x.getBoundingClientRect(); return b && b.height ? b.top : null; };
    const pr = pane && pane.getBoundingClientRect(), c = topOf('#composer');
    // The native box is outside the page, under it: without a composer in the page, the page's bottom. So
    // too for a composer the user hid (Show or Hide Composer).
    const base = c != null ? c : pr && (nativeBox() || document.body.classList.contains('composer-hidden')) ? pr.bottom : null;
    const above = ['#dock-activity', '#tray', '#cmdmenu'].map(topOf).filter(t => t != null);
    let end = above.length ? Math.min(...above) : base;
    if (pr && end != null && end - pr.top < 1) end = base != null ? base : pr.bottom;
    if (pr && end != null) root.setProperty('--list-bottom', css(Math.max(0, pr.bottom - end)) + 'px');
    schedule();
  })).observe(dockEl);
  new ResizeObserver(() => schedule()).observe(scroller);
  renderComposer();
  post({ type: 'ready' });
})();
