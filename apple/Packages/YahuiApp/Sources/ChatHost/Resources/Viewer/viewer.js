/* The read-only file viewer: the Mac's right-side file panel (a row of file
 * tabs, maximisable over the panes) and the iPhone's bottom sheet (one file,
 * no tab row). CodeMirror 6 (vendor/codemirror.min.js, `window.CM`) does the
 * text: highlighting, search, selection and copy, folding, large documents.
 *
 * The page never reads a file itself. The host pushes content and the page
 * asks for it:
 *   host → page: yahuiViewer.init · setTheme · setFontSize · openFile · fileMeta · fileChunk · fileState ·
 *                imageSource · fileChanged · closeTab · activateTab · setTabs · setMaximized · command ·
 *                openDiff · diffMeta · diffChunk · diffPatch
 *   page → host (webkit.messageHandlers.yahui): ready · requestRead · cancelRead · tabsChanged ·
 *                closeRequested · toggleMaximize · intent · openLink · copy · contextTarget ·
 *                nextFile · openFileAt · copyPatch · prefs · mediaFrame
 * An audio or video file (`fileMeta` kind `media`, with `mime` and `size`; no chunks) is played by
 * the host's own player over the page: the page reserves `#media` and posts `mediaFrame` {tabId, x, y,
 * width, height} (that area in the web view's points), or {tabId: null} when no media area is shown.
 * The host says when the player can't play it: `fileState` `mediaFailed` (`detail`).
 * A diff tab (the Changes tab's files) reads both sides of one changed file with
 * one `requestRead` (`diff: true`): `diffMeta` (the sides' kinds, the counts), then each text
 * side's chunks (`diffChunk`, side `old`/`new`), drawn with @codemirror/merge.
 */
(function () {
  'use strict';
  const CM = window.CM, R = window.YahuiChatRender;
  const post = m => { try { window.webkit.messageHandlers.yahui.postMessage(m); } catch (e) { (window.__yahuiOutbox = window.__yahuiOutbox || []).push(m); } };
  const $ = s => document.querySelector(s);
  const esc = s => String(s == null ? '' : s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const KB = 1024, MB = 1024 * 1024;
  const fmtBytes = n => n == null ? '' : n < KB ? n + ' B' : n < MB ? (n / KB).toFixed(n < 10 * KB ? 1 : 0) + ' KB' : (n / MB).toFixed(1) + ' MB';
  const isMac = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

  // ----------------------------------------------------------------
  // Options (init) and tabs.

  const opts = {
    platform: 'mac', fontSize: 12, wrap: false,
    maxBytes: 16 * MB,          // larger: the too-large screen (the page cancels the read)
    highlightMaxBytes: 4 * MB,  // larger: no syntax highlighting (plain text, still searchable)
    previewMaxBytes: 2 * MB,    // larger Markdown: Source only
    intents: [],                // what the host can do: 'openInTerminal', 'openExternal', 'revealInFinder'
    diffLayout: 'unified',      // the diff tabs' layout the user chose: 'unified' | 'split' (split only when wide)
  };
  /** @type {Tab[]} in their order on the tab row */
  const tabs = [];
  let activeId = null, maximized = false, readSeq = 0;
  const stats = { chunks: 0, dropped: 0, chunkMsMax: 0, chunkMsTotal: 0, renders: 0, diffs: 0 };

  function Tab(o) {
    this.id = String(o.tabId);
    this.path = String(o.path || '');
    this.displayName = o.displayName || this.path.split('/').pop() || this.path;
    this.rootLabel = o.rootLabel || '';
    this.absolutePath = o.absolutePath || null;
    this.preview = !!o.preview;
    // What the host said about the file and where the read stands.
    this.kind = null; this.size = null; this.mtime = null; this.language = null; this.mime = null;
    this.state = 'idle'; this.detail = null; this.banner = null;
    this.readId = null; this.bytes = 0; this.done = false; this.carry = '';
    this.cm = null; this.image = null; this.reload = null;
    // Per-file view state (kept while the tab lives, reported in tabsChanged).
    const v = o.view || {};
    this.view = { scroll: v.scroll || null, selection: v.selection || null, wrap: v.wrap != null ? !!v.wrap : null, mode: v.mode === 'preview' ? 'preview' : 'source' };
    this.pendingView = (v.scroll || v.selection) ? { scroll: v.scroll, selection: v.selection } : null;
    this.goto = null;
    this.range = null;   // the lines a goto marked (setRange)
    // A diff tab: {section, status, oldPath, oldLabel, newLabel}; its reads (dread: shown, dnext: a reload).
    this.diff = o.diff ? Object.assign({}, o.diff) : null;
    this.dread = null; this.dnext = null; this.touched = false; this.dscroll = null; this.patch = false;
  }
  const tabById = id => tabs.find(t => t.id === String(id)) || null;
  const active = () => tabById(activeId);
  const dirOf = p => { const i = p.lastIndexOf('/'); return i > 0 ? p.slice(0, i) : ''; };

  // ----------------------------------------------------------------
  // Languages: the host's `language` when it names one the bundle has, else the file name.

  const ALIAS = { js: 'javascript', ts: 'typescript', py: 'python', rs: 'rust', sh: 'shell', bash: 'shell', zsh: 'shell', yml: 'yaml', md: 'markdown',
    'c++': 'cpp', objc: 'objectivec', 'objective-c': 'objectivec', patch: 'diff', golang: 'go', ini: 'properties', proto: 'protobuf', kt: 'kotlin', cs: 'csharp', rb: 'ruby' };
  const EXT = {
    rs: 'rust', py: 'python', pyi: 'python', js: 'javascript', mjs: 'javascript', cjs: 'javascript', jsx: 'jsx', ts: 'typescript', mts: 'typescript',
    cts: 'typescript', tsx: 'tsx', json: 'json', jsonc: 'json', json5: 'json', jsonl: 'json', ndjson: 'json', yaml: 'yaml', yml: 'yaml', toml: 'toml',
    md: 'markdown', markdown: 'markdown', mdx: 'markdown', html: 'html', htm: 'html', xhtml: 'html', vue: 'html', svelte: 'html', xml: 'html', svg: 'html', plist: 'html',
    css: 'css', scss: 'css', less: 'css', go: 'go', c: 'c', h: 'c', cc: 'cpp', cpp: 'cpp', cxx: 'cpp', hpp: 'cpp', hh: 'cpp', hxx: 'cpp', ino: 'cpp',
    m: 'objectivec', mm: 'objectivec', java: 'java', sql: 'sql', sh: 'shell', bash: 'shell', zsh: 'shell', fish: 'shell', ksh: 'shell', swift: 'swift',
    diff: 'diff', patch: 'diff', rej: 'diff', ini: 'properties', cfg: 'properties', conf: 'properties', properties: 'properties', env: 'properties',
    proto: 'protobuf', rb: 'ruby', rake: 'ruby', gemspec: 'ruby', lua: 'lua', kt: 'kotlin', kts: 'kotlin', cs: 'csharp', scala: 'scala', sc: 'scala', cmake: 'cmake',
  };
  const NAMES = { dockerfile: 'dockerfile', containerfile: 'dockerfile', makefile: 'shell', gnumakefile: 'shell', 'cmakelists.txt': 'cmake', gemfile: 'ruby',
    rakefile: 'ruby', '.bashrc': 'shell', '.zshrc': 'shell', '.profile': 'shell', '.bash_profile': 'shell', '.env': 'properties', '.gitconfig': 'properties',
    '.editorconfig': 'properties', 'cargo.lock': 'toml', 'go.mod': 'go', 'pipfile': 'toml' };
  const LABEL = { rust: 'Rust', python: 'Python', javascript: 'JavaScript', jsx: 'JSX', typescript: 'TypeScript', tsx: 'TSX', json: 'JSON', yaml: 'YAML',
    toml: 'TOML', markdown: 'Markdown', html: 'HTML', css: 'CSS', go: 'Go', c: 'C', cpp: 'C++', java: 'Java', sql: 'SQL', shell: 'Shell', swift: 'Swift',
    diff: 'Diff', dockerfile: 'Dockerfile', properties: 'Properties', protobuf: 'Protocol Buffers', ruby: 'Ruby', lua: 'Lua', kotlin: 'Kotlin', csharp: 'C#',
    scala: 'Scala', objectivec: 'Objective-C', cmake: 'CMake', plain: 'Plain Text' };
  function languageOf(tab) {
    const want = tab.language && String(tab.language).toLowerCase();
    if (want && CM.languages[ALIAS[want] || want]) return ALIAS[want] || want;
    const name = tab.path.split('/').pop().toLowerCase();
    if (NAMES[name]) return NAMES[name];
    if (/^dockerfile\./.test(name) || /\.dockerfile$/.test(name)) return 'dockerfile';
    if (/^\.env\./.test(name)) return 'properties';
    const ext = name.includes('.') ? name.split('.').pop() : '';
    return EXT[ext] || 'plain';
  }
  const supportCache = new Map();
  function languageExt(id) {
    if (!CM.languages[id]) return [];
    if (!supportCache.has(id)) supportCache.set(id, CM.languages[id]());
    return supportCache.get(id);
  }
  const isMarkdown = tab => languageOf(tab) === 'markdown';

  // ----------------------------------------------------------------
  // The editor: one view; each tab keeps its own EditorState.

  const langC = new CM.Compartment(), wrapC = new CM.Compartment(), editC = new CM.Compartment(), hlC = new CM.Compartment();
  const setFlash = CM.StateEffect.define();
  const flashField = CM.StateField.define({
    create: () => CM.Decoration.none,
    update(deco, tr) {
      deco = deco.map(tr.changes);
      for (const e of tr.effects) if (e.is(setFlash)) {
        if (!e.value) { deco = CM.Decoration.none; continue; }
        const b = new CM.RangeSetBuilder(), doc = tr.state.doc;
        for (let n = e.value.from; n <= e.value.to && n <= doc.lines; n++) { const l = doc.line(n); b.add(l.from, l.from, CM.Decoration.line({ class: 'cm-flash' })); }
        deco = b.finish();
      }
      return deco;
    },
    provide: f => CM.EditorView.decorations.from(f),
  });
  const theme = CM.EditorView.theme({
    '&': { height: '100%', color: 'var(--text)', backgroundColor: 'transparent', fontSize: 'var(--vw-font-size)' },
    '.cm-scroller': { fontFamily: 'var(--font-mono)', lineHeight: '1.55', overscrollBehavior: 'contain' },
    '.cm-content': { caretColor: 'var(--text)', padding: '6px 0 24px' },
    '.cm-gutters': { backgroundColor: 'transparent', color: 'var(--secondary)', border: 'none', opacity: 'var(--opacity-diff-line-number, .75)' },
    '.cm-lineNumbers .cm-gutterElement': { padding: '0 10px 0 14px', minWidth: '3ch' },
    '.cm-activeLineGutter': { backgroundColor: 'transparent', color: 'var(--text)' },
    '&.cm-focused': { outline: 'none' },
    '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection': { backgroundColor: 'var(--selection) !important' },
    '.cm-cursor': { borderLeftColor: 'var(--text)' },
    '.cm-selectionMatch': { backgroundColor: 'var(--flash-fill)' },
    '.cm-searchMatch': { backgroundColor: 'color-mix(in srgb, var(--attention) 30%, transparent)', borderRadius: '2px' },
    '.cm-searchMatch.cm-searchMatch-selected': { backgroundColor: 'color-mix(in srgb, var(--attention) 60%, transparent)' },
    '.cm-matchingBracket': { backgroundColor: 'var(--neutral-hover)', outline: '1px solid var(--neutral-border)' },
    '.cm-foldPlaceholder': { backgroundColor: 'var(--code)', border: '1px solid var(--neutral-border)', color: 'var(--secondary)', padding: '0 4px', borderRadius: '4px' },
    '.cm-foldGutter .cm-gutterElement': { padding: '0 4px', color: 'var(--secondary)' },
    '.cm-panels': { backgroundColor: 'var(--terminal-chrome)', color: 'var(--text)', fontFamily: 'var(--font-sans)', fontSize: '12px' },
    '.cm-panels.cm-panels-top': { borderBottom: '1px solid var(--line)' },
    '.cm-panels.cm-panels-bottom': { borderTop: '1px solid var(--line)' },
    '.cm-specialChar': { color: 'var(--danger)' },
  });
  // ⌃G go to line (the Mac's habit), ⌘L too; ⌥Z wraps; the search panel's keys from CodeMirror.
  const keys = [
    { key: 'Mod-l', run: v => (CM.gotoLine(v), true), preventDefault: true },
    { mac: 'Ctrl-g', run: v => (CM.gotoLine(v), true), preventDefault: true },
    { key: 'Alt-z', run: () => (toggleWrap(), true), preventDefault: true },
  ];
  function extensions(tab) {
    const lang = languageOf(tab);
    const big = (tab.size || 0) > opts.highlightMaxBytes;
    return [
      CM.lineNumbers(), CM.foldGutter({ openText: '⌄', closedText: '›' }), CM.highlightSpecialChars(), CM.highlightActiveLineGutter(),
      CM.EditorState.readOnly.of(true), CM.EditorState.tabSize.of(4),
      editC.of(editable()), hlC.of(big ? [] : CM.syntaxHighlighting(CM.classHighlighter)),
      CM.bracketMatching(), CM.highlightSelectionMatches(), CM.search({ top: true }),
      CM.keymap.of([...keys, ...CM.searchKeymap, ...CM.foldKeymap, ...CM.defaultKeymap]),
      langC.of(big || lang === 'plain' ? [] : languageExt(lang)),
      wrapC.of(wrapOf(tab) ? CM.EditorView.lineWrapping : []),
      flashField, theme, CM.EditorView.updateListener.of(onUpdate),
    ];
  }
  // The phone: not editable (no keyboard on a tap; the system's selection); elsewhere a caret and
  // the editor's own selection drawing, read-only.
  const editable = () => opts.platform === 'phone' ? [CM.EditorView.editable.of(false)] : [CM.drawSelection()];
  const wrapOf = tab => tab && tab.view.wrap != null ? tab.view.wrap : opts.wrap;

  const view = new CM.EditorView({ parent: $('#editor'), state: CM.EditorState.create({ doc: '', extensions: extensions(new Tab({ tabId: '', path: '' })) }) });
  view.dom.setAttribute('aria-label', 'File');

  function onUpdate(u) {
    const t = active();
    if (!t || !t.cm || t.kind !== 'text') return;
    // The view's state is the active tab's (chunks, selection, folds go through the view).
    t.cm = u.state;
    if (u.selectionSet || u.docChanged) { renderPos(); }
    if (u.selectionSet && u.transactions.some(tr => tr.isUserEvent('select'))) { t.view.selection = selOf(u.state); queueTabs(); }
  }
  const selOf = st => { const r = st.selection.main; return { anchor: r.anchor, head: r.head }; };
  view.scrollDOM.addEventListener('scroll', () => {
    const t = active();
    if (!t || !t.cm || t.pendingView) return;
    t.view.scroll = topOf();
    queueTabs();
  }, { passive: true });
  /** The first visible line (1-based) and how far it is scrolled past. */
  function topOf() {
    const top = view.scrollDOM.scrollTop;
    const b = view.lineBlockAtHeight(top - view.documentPadding.top);
    return { line: view.state.doc.lineAt(b.from).number, offset: Math.max(0, Math.round(top - view.documentPadding.top - b.top)) };
  }

  // ----------------------------------------------------------------
  // Reading: the page asks, the host streams.

  function requestRead(tab) {
    if (tab.readId && !tab.done) post({ type: 'cancelRead', tabId: tab.id, readId: tab.readId });
    tab.readId = 'r' + (++readSeq);
    tab.state = 'loading'; tab.detail = null; tab.bytes = 0; tab.done = false; tab.carry = '';
    if (tab.diff) { tab.dread = newDiffRead(tab.readId); tab.dnext = null; tab.kind = 'diff'; }
    post(Object.assign({ type: 'requestRead', tabId: tab.id, readId: tab.readId, path: tab.path, maxBytes: opts.maxBytes }, tab.diff ? { diff: true } : {}));
  }
  /** Reload after a change on disk: the shown content stays until the new one is whole. */
  function reloadTab(tab) {
    if (tab.diff) { reloadDiff(tab); return; }
    if (!tab.cm) { tab.banner = null; requestRead(tab); render(); return; }
    if (tab.reload) post({ type: 'cancelRead', tabId: tab.id, readId: tab.reload.readId });
    tab.reload = { readId: 'r' + (++readSeq), parts: [], bytes: 0, carry: '' };
    tab.banner = 'reloading';
    post({ type: 'requestRead', tabId: tab.id, readId: tab.reload.readId, path: tab.path, maxBytes: opts.maxBytes });
    render();
  }
  function cancel(tab) {
    if (tab.readId && !tab.done && tab.state === 'loading') post({ type: 'cancelRead', tabId: tab.id, readId: tab.readId });
    if (tab.dnext) post({ type: 'cancelRead', tabId: tab.id, readId: tab.dnext.readId });
    tab.dnext = null;
    if (tab.reload) post({ type: 'cancelRead', tabId: tab.id, readId: tab.reload.readId });
    tab.reload = null;
  }
  /** UTF-8 byte length (the host's offsets are bytes of the file). */
  function utf8Len(s) {
    if (!/[^\x00-\x7f]/.test(s)) return s.length;   // ASCII (most code): one native scan
    let n = 0;
    for (let i = 0; i < s.length; i++) {
      const c = s.charCodeAt(i);
      if (c < 0x80) n += 1; else if (c < 0x800) n += 2;
      else if (c >= 0xd800 && c < 0xdc00 && i + 1 < s.length) { n += 4; i++; } else n += 3;
    }
    return n;
  }

  function onMeta(m) {
    const t = tabById(m.tabId);
    if (!t) return;
    const reload = t.reload && m.readId === t.reload.readId;
    if (!reload && m.readId != null && m.readId !== t.readId) return;
    Object.assign(t, { size: m.size != null ? m.size : t.size, mtime: m.mtime != null ? m.mtime : t.mtime, mime: m.mime || t.mime });
    if (m.language) t.language = m.language;
    const kind = m.kind || 'text';
    if (kind === 'text' && t.size != null && t.size > opts.maxBytes) {
      post({ type: 'cancelRead', tabId: t.id, readId: m.readId });
      if (reload) t.reload = null;
      setKind(t, 'tooLarge');
    } else if (kind !== 'text') {
      if (reload) t.reload = null;
      setKind(t, kind);
    } else if (!reload) {
      t.kind = 'text';
    }
    render();
  }
  function setKind(t, kind) {
    t.kind = kind; t.cm = kind === 'text' ? t.cm : null; t.done = kind !== 'image'; t.banner = null;
    t.state = kind === 'image' ? 'loading' : 'ready';
  }

  function onChunk(c) {
    const t0 = performance.now();
    const t = tabById(c.tabId);
    if (!t) return;
    const text = String(c.text || '');
    if (t.reload && c.readId === t.reload.readId) {
      const r = t.reload;
      if (c.offset !== r.bytes) { stats.dropped++; return; }
      r.bytes += utf8Len(text); r.parts.push(text);
      if (c.done) finishReload(t);
      return;
    }
    if (c.readId != null && c.readId !== t.readId) { stats.dropped++; return; }
    if (c.offset !== t.bytes) { stats.dropped++; return; }
    if (t.kind && t.kind !== 'text') return;
    t.bytes += utf8Len(text);
    stats.chunks++;
    // A NUL in what came first: a binary file the host sent as text.
    if (!t.cm && text.slice(0, 8192).indexOf('\u0000') >= 0) {
      post({ type: 'cancelRead', tabId: t.id, readId: t.readId });
      setKind(t, 'binary'); render(); return;
    }
    // A CR at a chunk's end waits for the next (CR LF must not become two line breaks).
    let ins = t.carry + text;
    t.carry = '';
    if (!c.done && ins.endsWith('\r')) { t.carry = '\r'; ins = ins.slice(0, -1); }
    t.kind = 'text';
    const first = !t.cm;
    if (first) {
      t.cm = CM.EditorState.create({ doc: ins, extensions: extensions(t) });
    } else if (ins) {
      const tr = { changes: { from: t.cm.doc.length, insert: ins } };
      if (t.id === activeId) view.dispatch(tr); else t.cm = t.cm.update(tr).state;
    }
    if (c.done) { t.done = true; t.state = 'ready'; }
    if (t.id === activeId) {
      if (first) { stats.renders++; render(); } else { if (c.done) renderChrome(); renderStatus(); }
      applyPending(t);
      if (c.done && t.view.mode === 'preview') renderPreview(t);
    }
    const ms = performance.now() - t0;
    stats.chunkMsMax = Math.max(stats.chunkMsMax, ms); stats.chunkMsTotal += ms;
  }
  function finishReload(t) {
    const text = t.reload.parts.join('');
    t.reload = null; t.banner = null; t.kind = 'text'; t.done = true; t.state = 'ready';
    if (t.id === activeId && t.cm) {
      const top = topOf(), sel = view.state.selection.main, doc = view.state.doc;
      const at = p => { const l = doc.lineAt(p); return { line: l.number, col: p - l.from }; };
      const a = at(sel.anchor), h = at(sel.head);
      view.dispatch({ changes: { from: 0, to: doc.length, insert: text } });
      const nd = view.state.doc, pos = x => { const l = nd.line(Math.min(x.line, nd.lines)); return Math.min(l.from + x.col, l.to); };
      view.dispatch({ selection: { anchor: pos(a), head: pos(h) } });
      scrollToLine(top.line, top.offset);
      t.cm = view.state;
    } else {
      t.cm = CM.EditorState.create({ doc: text, extensions: extensions(t) });
    }
    if (t.range) setRange(t, t.range);   // the new text replaced the marked lines: mark them again
    render();
    if (t.view.mode === 'preview') renderPreview(t);
  }

  function onState(s) {
    const t = tabById(s.tabId);
    if (!t) return;
    if (t.dnext && s.readId === t.dnext.readId) {
      // A diff's reload failed: what is shown stays, with why.
      t.dnext = null; t.detail = s.detail || null;
      t.banner = s.state === 'offline' ? 'offline' : 'changed'; render(); return;
    }
    if (s.readId != null && s.readId !== t.readId && !(t.reload && s.readId === t.reload.readId)) return;
    if (t.reload && (s.readId == null || s.readId === t.reload.readId) && s.state !== 'changed') t.reload = null;
    const st = s.state;
    // The host's player failed: only for the media it is playing (a late one after Try Again is not).
    if (st === 'mediaFailed' && t.kind !== 'media') return;
    t.detail = s.detail || null;
    if (st === 'changed') { t.banner = 'changed'; }
    else if (st === 'deleted') { if (t.cm) { t.banner = 'deleted'; t.done = true; } else { t.state = 'notFound'; } }
    else if (st === 'offline') { if (t.cm) { t.banner = 'offline'; } else t.state = 'offline'; }
    else if (st === 'tooLarge' || st === 'binary') { setKind(t, st); }
    else if (st === 'ready') { t.banner = null; }
    else if (st === 'clean' && t.diff) { if (t.dread && t.dread.meta && t.state === 'ready') t.banner = 'clean'; else { t.state = 'clean'; t.dread = null; } }
    else { t.state = st; t.cm = st === 'rootGone' || st === 'notFound' || st === 'permissionDenied' || st === 'forbidden' ? null : t.cm; t.banner = null; }
    if (t.state !== 'loading') t.done = true;
    render();
  }

  // ----------------------------------------------------------------
  // Positions: open at a line, keep the view of each tab.

  function scrollToLine(line, offset) {
    const doc = view.state.doc, l = doc.line(Math.max(1, Math.min(line, doc.lines)));
    view.dispatch({ effects: CM.EditorView.scrollIntoView(l.from, { y: 'start', yMargin: 0 }) });
    if (offset) view.requestMeasure({ read() {}, write() { view.scrollDOM.scrollTop += offset; } });
  }
  /** The lines a goto opened at stay marked (not only for 1.6 s), through selection,
   * scrolling and reloads, until another file or range is opened: `range` {from, to} lines, or null. */
  function setRange(t, range) {
    t.range = range;
    if (!t.cm || t.kind !== 'text') return;
    const fx = { effects: setFlash.of(range) };
    if (t.id === activeId && view.state === t.cm) view.dispatch(fx); else t.cm = t.cm.update(fx).state;
  }
  /** A goto (openFile line/column/range) or a restored view, once the content has that line. */
  function applyPending(t) {
    if (t.id !== activeId || !t.cm) return;
    const doc = view.state.doc;
    const has = n => t.done || n < doc.lines;
    if (t.goto && has(t.goto.endLine || t.goto.line)) {
      const g = t.goto; t.goto = null; t.pendingView = null;
      const line = Math.max(1, Math.min(g.line, doc.lines)), l = doc.line(line);
      const from = Math.min(l.from + Math.max(0, (g.column || 1) - 1), l.to);
      let to = from, endLine = line;
      if (g.endLine) { endLine = Math.max(line, Math.min(g.endLine, doc.lines)); const e = doc.line(endLine); to = g.endColumn ? Math.min(e.from + g.endColumn - 1, e.to) : e.to; if (!g.column) { to = e.to; } }
      t.range = { from: line, to: endLine };
      view.dispatch({ selection: g.endLine ? { anchor: g.column ? from : l.from, head: to } : { anchor: from }, effects: [CM.EditorView.scrollIntoView(from, { y: 'center' }), setFlash.of(t.range)] });
      t.view.selection = selOf(view.state);
      queueTabs();
      return;
    }
    const p = t.pendingView;
    if (p && !t.goto) {
      const need = Math.max(p.scroll ? p.scroll.line : 0, 1);
      const selEnd = p.selection ? Math.max(p.selection.anchor, p.selection.head) : 0;
      if (!has(need) || (!t.done && selEnd > doc.length)) return;
      t.pendingView = null;
      if (p.selection && selEnd <= doc.length) view.dispatch({ selection: { anchor: p.selection.anchor, head: p.selection.head } });
      if (p.scroll) scrollToLine(p.scroll.line, p.scroll.offset || 0);
    }
  }

  // ----------------------------------------------------------------
  // Tabs.

  function openFile(o) {
    const path = String(o.path || '');
    // Another file or range opened: the lines marked before are not marked any more.
    for (const x of tabs) if (x.range) setRange(x, null);
    // A diff tab and the plain file tab of the same path are two tabs (a diff: one per section).
    let t = tabById(o.tabId) || tabs.find(x => !!x.diff === !!o.diff && x.path === path && (!o.diff || x.diff.section === o.diff.section)
      && (o.rootLabel == null || x.rootLabel === o.rootLabel));
    if (t) {
      if (!o.preview) pin(t.id);   // pinned by an explicit open: the host hears it (tabsChanged)
    } else {
      t = new Tab(o);
      const old = o.preview ? tabs.findIndex(x => x.preview) : -1;
      if (old >= 0) { cancel(tabs[old]); tabs.splice(old, 1, t); }
      else {
        const i = tabs.findIndex(x => x.id === activeId);
        tabs.splice(i >= 0 ? i + 1 : tabs.length, 0, t);
      }
    }
    if (o.line != null) t.goto = { line: +o.line, column: o.column != null ? +o.column : null, endLine: o.endLine != null ? +o.endLine : null, endColumn: o.endColumn != null ? +o.endColumn : null };
    activate(t.id);
    if (t.goto && t.cm) applyPending(t);
  }
  function activate(id) {
    const t = tabById(id);
    if (!t) return;
    const was = active();
    if (was === t && t.state !== 'idle') { renderTabs(); measureLater('reveal'); return; }
    if (was && was.cm && was.kind === 'text') { was.cm = view.state; if (!was.pendingView) was.view.scroll = topOf(); }
    if (was && was.diff) dropDiffView(was);
    activeId = t.id;
    if (t.state === 'idle') requestRead(t);
    render(true);
    applyPending(t);
    queueTabs(true);
  }
  function closeTab(id) {
    const i = tabs.findIndex(x => x.id === String(id));
    if (i < 0) return;
    const t = tabs[i];
    cancel(t);
    if (t.diff) dropDiffView(t);
    tabs.splice(i, 1);
    if (activeId === t.id) {
      activeId = null;
      const next = tabs[i] || tabs[i - 1];
      if (next) { activate(next.id); return; }
    }
    render(true); queueTabs(true);
    // The last tab closed: the viewer closes with it (the panes get their width back).
    if (!tabs.length) post({ type: 'closeRequested', how: 'empty' });
  }
  function pin(id) { const t = tabById(id); if (t && t.preview) { t.preview = false; renderTabs(); queueTabs(true); } }

  let tabsTimer = 0;
  function snapshot() {
    return {
      tabs: tabs.map(t => Object.assign({ tabId: t.id, path: t.path, displayName: t.displayName, rootLabel: t.rootLabel, absolutePath: t.absolutePath, preview: t.preview,
        view: { scroll: t.view.scroll, selection: t.view.selection, wrap: t.view.wrap, mode: t.view.mode } }, t.diff ? { diff: t.diff } : {})),
      active: activeId,
    };
  }
  /** tabsChanged: at once for a change of tabs, a quarter second after scrolling or selecting stops. */
  function queueTabs(now) {
    clearTimeout(tabsTimer);
    const send = () => post(Object.assign({ type: 'tabsChanged' }, snapshot()));
    if (now) send(); else tabsTimer = setTimeout(send, 250);
  }

  // ----------------------------------------------------------------
  // Drawing.

  /** Names that occur twice get the shortest end of their folder that tells them apart. */
  function disambiguate() {
    const by = new Map();
    for (const t of tabs) { const k = t.displayName; by.set(k, (by.get(k) || []).concat(t)); }
    const out = new Map();
    for (const group of by.values()) {
      if (group.length < 2) continue;
      const parts = group.map(t => (t.rootLabel ? [t.rootLabel] : []).concat(dirOf(t.path).split('/').filter(Boolean)));
      const max = Math.max(...parts.map(p => p.length));
      for (let k = 1; k <= max; k++) {
        const ends = parts.map(p => p.slice(-k).join('/'));
        if (new Set(ends).size === ends.length || k === max) { group.forEach((t, i) => out.set(t.id, (parts[i].length > k ? '…/' : '') + ends[i])); break; }
      }
    }
    return out;
  }
  /** The tab row, keyed: a tab's element is kept and updated in place (a double-click's two clicks
   *  land on the same element; the row keeps its scroll). */
  function renderTabs() {
    const dis = disambiguate(), row = $('#tabs');
    const keep = new Map([...row.children].map(e => [e.dataset.tab, e]));
    let prev = null;
    for (const t of tabs) {
      let el = keep.get(t.id);
      keep.delete(t.id);
      if (!el) {
        el = document.createElement('div');
        el.setAttribute('role', 'tab'); el.dataset.tab = t.id;
        el.innerHTML = '<span class="gl" aria-hidden="true" hidden>±</span><span class="nm"></span><span class="dir"></span><button class="x" type="button" tabindex="-1" title="Close (⌘W)"></button>';
        el.querySelector('.x').dataset.close = t.id;
      }
      const on = t.id === activeId, d = dis.get(t.id) || '';
      el.className = ['vw-tab', on ? 'on' : '', t.preview ? 'pv' : '', t.diff ? 'df' : '', t.banner === 'deleted' || t.state === 'notFound' ? 'gone' : ''].filter(Boolean).join(' ');
      el.setAttribute('aria-selected', String(on));
      el.tabIndex = on ? 0 : -1;
      el.querySelector('.gl').hidden = !t.diff;
      el.title = (t.diff ? 'Changes: ' : '') + (t.rootLabel ? t.rootLabel + '/' : '') + t.path + (t.diff && t.diff.sectionLabel ? ' · ' + t.diff.sectionLabel : '') + (t.preview ? ' (preview)' : '');
      const nm = el.querySelector('.nm'), dir = el.querySelector('.dir');
      if (nm.textContent !== t.displayName) { nm.textContent = t.displayName; el.querySelector('.x').setAttribute('aria-label', 'Close ' + t.displayName); }
      if (dir.textContent !== d) dir.textContent = d;
      dir.hidden = !d;
      const at = prev ? prev.nextSibling : row.firstChild;
      if (at !== el) row.insertBefore(el, at);
      prev = el;
    }
    for (const el of keep.values()) el.remove();
    measureLater();
  }
  /** What reads the layout (the active tab in view, the row's fades, the path's fit), once a frame
   *  after the DOM writes of a change: one layout instead of one per read. */
  let measureFrame = 0;
  const wanted = { reveal: false, fit: false };
  function measureLater(what) {
    if (what) wanted[what] = true;
    if (measureFrame) return;
    measureFrame = requestAnimationFrame(() => {
      measureFrame = 0;
      const t = wanted.reveal && active();
      if (t) revealTab(t.id); else tabFades();
      if (wanted.fit) fitPath();
      wanted.reveal = wanted.fit = false;
    });
  }
  /** The active tab within the row's visible part (the row only: nothing else scrolls). */
  // Fully: clear of the fades at the row's edges, unless it is the first or last tab.
  const TAB_FADE = 24;
  function revealTab(id) {
    const row = $('#tabs'), el = row.querySelector(`[data-tab="${CSS.escape(id)}"]`);
    if (!el) return;
    const l = el.offsetLeft - row.offsetLeft, r = l + el.offsetWidth;
    const ml = el.previousElementSibling ? TAB_FADE : 0, mr = el.nextElementSibling ? TAB_FADE : 0;
    if (l - ml < row.scrollLeft) row.scrollLeft = Math.max(0, l - ml);
    else if (r + mr > row.scrollLeft + row.clientWidth) row.scrollLeft = r + mr - row.clientWidth;
    tabFades();
  }
  function tabFades() {
    const row = $('#tabs');
    if (!row) return;
    row.classList.toggle('fl', row.scrollLeft > 1);
    row.classList.toggle('fr', row.scrollLeft + row.clientWidth < row.scrollWidth - 1);
  }
  // The status line's path, cut from the left with an ellipsis so its end (the file) shows.
  function fitPath() {
    const el = $('#s-path');
    if (!el) return;
    const full = el.dataset.full || '';
    el.textContent = full;
    if (!full || el.scrollWidth <= el.clientWidth + 0.5) return;
    let lo = 1, hi = full.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      el.textContent = '…' + full.slice(mid);
      if (el.scrollWidth <= el.clientWidth + 0.5) hi = mid; else lo = mid + 1;
    }
    el.textContent = '…' + full.slice(lo);
  }
  function renderChrome() {
    const t = active(), app = $('#app');
    const text = t && t.kind === 'text' && t.cm && !['notFound', 'permissionDenied', 'rootGone', 'offline', 'error', 'forbidden'].includes(t.state);
    const md = !!(t && text && isMarkdown(t));
    const canPreview = md && (t.size == null || t.size <= opts.previewMaxBytes);
    const mode = canPreview && t.view.mode === 'preview' ? 'preview' : 'source';
    const dk = t && t.diff ? diffShown(t) : null;
    app.dataset.kind = !t ? 'none' : dk ? 'diff' : text ? (mode === 'preview' ? 'markdown' : 'text') : t.kind === 'image' && t.image && t.state !== 'error' ? 'image' : mediaShown(t) ? 'media' : 'screen';
    renderDiffTools(t, dk);
    app.classList.toggle('dim', !!(t && t.banner === 'deleted'));
    $('#mdseg').hidden = !md;
    $('#mdseg [data-mode="preview"]').disabled = !canPreview;
    $('#mdseg [data-mode="preview"]').title = canPreview ? 'Preview (⇧⌘V)' : 'Too large to preview';
    for (const b of $('#mdseg').children) b.setAttribute('aria-pressed', String(b.dataset.mode === mode));
    $('#wrap').hidden = !text || mode === 'preview';
    $('#wrap').setAttribute('aria-pressed', String(!!wrapOf(t)));
    $('#copyfile').hidden = !text;
    $('#copyfile').disabled = !(t && t.done);
    $('#copyfile').title = t && t.done ? 'Copy File' : 'Copy File (when it has loaded)';
    $('#copypath').hidden = !t;
    // No tab: nothing to maximise (a maximised viewer keeps its Restore).
    $('#max').hidden = !t && !maximized;
    $('#max').setAttribute('aria-pressed', String(maximized));
    $('#max').title = maximized ? 'Restore' : 'Maximize';
    $('#max').setAttribute('aria-label', maximized ? 'Restore' : 'Maximize');
    $('#title-name').textContent = t ? t.displayName : '';
    $('#title-dir').textContent = t ? (t.rootLabel ? t.rootLabel + (dirOf(t.path) ? '/' : '') : '') + dirOf(t.path) : '';
    // The banner over the content.
    const bn = $('#banner'), b = t && t.banner;
    bn.hidden = !b;
    bn.className = 'vw-banner' + (b ? ' ' + b : '');
    bn.innerHTML = !b ? '' : b === 'changed' && t.diff ? `<span>These changes moved on.</span><button class="yx-btn" type="button" data-act="reload">Reload</button>`
      : b === 'clean' ? `<span>This file has no ${t.diff && t.diff.section === 'branch' ? 'changes on this branch' : 'uncommitted changes'} now.</span><button class="yx-btn quiet" type="button" data-act="close">Close</button>`
      : b === 'changed' ? `<span>This file changed on disk.</span><button class="yx-btn" type="button" data-act="reload">Reload</button>`
      : b === 'reloading' ? `<span class="yx-spin" aria-hidden="true"></span><span>Reloading…</span>`
      : b === 'deleted' ? `<span>This file was deleted. Showing what was loaded before.</span><button class="yx-btn quiet" type="button" data-act="close">Close</button>`
      : `<span>${esc(t.detail || 'Offline')}. Showing what was loaded before.</span><button class="yx-btn" type="button" data-act="retry">Retry</button>`;
    // Loading progress.
    const loading = !!(t && t.kind !== 'image' && t.state === 'loading' && t.cm && !t.done);
    $('#progress').hidden = !loading;
    if (loading && t.size) $('#progress > i').style.width = Math.min(100, Math.round(100 * t.bytes / t.size)) + '%';
    return { text, mode };
  }
  function renderStatus() {
    const t = active();
    $('#s-path').dataset.full = t ? (t.rootLabel ? t.rootLabel + '/' : '') + t.path : '';
    measureLater('fit');   // after the status line's other items below are written
    $('#s-path').title = t ? (t.absolutePath || t.path) : '';
    if (t && t.diff) { renderDiffStatus(t); return; }
    $('#s-diff').textContent = '';
    $('#s-lang').textContent = t && t.kind === 'text' && t.cm ? LABEL[languageOf(t)] || languageOf(t) : t && t.kind === 'image' ? (t.mime || 'Image') : '';
    $('#s-size').textContent = t && t.size != null ? fmtBytes(t.size) : '';
    $('#s-ro').hidden = !(t && (t.cm || t.image));
    const loading = t && t.state === 'loading' && t.cm && !t.done;
    $('#s-load').textContent = loading ? (t.size ? `Loading ${Math.min(99, Math.floor(100 * t.bytes / t.size))}%` : 'Loading…') : '';
    $('#s-load').hidden = !loading;
    if (loading && t.size) $('#progress > i').style.width = Math.min(100, Math.round(100 * t.bytes / t.size)) + '%';
    renderPos();
  }
  function renderPos() {
    const t = active(), el = $('#s-pos');
    if (!t || !t.cm || t.kind !== 'text') {
      el.textContent = t && t.image && t.image.w ? `${t.image.w} × ${t.image.h}` : '';
      return;
    }
    const st = view.state, r = st.selection.main, l = st.doc.lineAt(r.head);
    const n = st.selection.ranges.reduce((a, x) => a + x.to - x.from, 0);
    el.textContent = `Ln ${l.number}, Col ${r.head - l.from + 1}` + (n ? ` (${n.toLocaleString('en-US')} selected)` : '');
  }

  const SCREENS = {
    none: () => ({ title: 'No file open', text: 'Files you open from the file list or a link in the chat show here.', acts: ['closeViewer'] }),
    tooLarge: t => ({ title: `${t.displayName} is too large to show`, text: `${fmtBytes(t.size)} · the viewer shows files up to ${fmtBytes(opts.maxBytes)}`, acts: ['openInTerminal', 'openExternal', 'copyPath'] }),
    binary: t => ({ title: `${t.displayName} is a binary file`, text: [fmtBytes(t.size), t.mime].filter(Boolean).join(' · ') || 'It has no text to show.', acts: ['openExternal', 'revealInFinder', 'copyPath'] }),
    image: t => ({ title: `Couldn't show ${t.displayName}`, text: t.detail || 'The image did not load.', acts: ['retry', 'openExternal', 'copyPath'] }),
    notFound: t => ({ title: `${t.displayName} wasn't found`, text: t.detail || 'It may have been moved, renamed or deleted.', acts: ['close', 'copyPath'] }),
    permissionDenied: t => ({ title: `Can't read ${t.displayName}`, text: t.detail || 'Permission denied.', acts: ['openInTerminal', 'copyPath'] }),
    offline: t => ({ title: 'Offline', text: t.detail || `The machine with ${t.displayName} can't be reached.`, acts: ['retry'] }),
    forbidden: t => ({ title: `This device can't open ${t.displayName}`, text: t.detail || 'Read-only devices open only files inside the workspace folders.', acts: ['copyPath'] }),
    rootGone: t => ({ title: 'The folder is no longer available', text: t.detail || `${t.rootLabel || 'The folder'} was removed or is no longer shared.`, acts: ['close'] }),
    error: t => ({ title: `Couldn't read ${t.displayName}`, text: t.detail || 'Something went wrong while reading it.', acts: ['retry', 'copyPath'] }),
    mediaFailed: t => ({ title: `Couldn't play ${t.displayName}`, text: t.detail || "This device can't play this file.", acts: ['retry', 'openExternal', 'copyPath'] }),
    // Diff tabs: what has no text to compare.
    clean: t => ({ title: `No changes in ${t.displayName}`, text: t.diff && t.diff.section === 'branch' ? 'The branch no longer changes this file.' : 'This file has no uncommitted changes now.', acts: ['close', 'copyPath'] }),
    dBinary: t => { const m = t.dread.meta; return { title: 'Binary file changed', text: [m.old.state === 'absent' ? 'Added' : fmtBytes(m.old.size), m.new.state === 'absent' ? 'Deleted' : fmtBytes(m.new.size)].filter(Boolean).join(' → '), acts: m.new.state !== 'absent' ? ['openFile', 'copyPath'] : ['copyPath'] }; },
    dTooLarge: t => { const m = t.dread.meta, big = [m.old, m.new].filter(x => x.state === 'tooLarge').map(x => fmtBytes(x.size)); return { title: `${t.displayName} is too large to compare`, text: `${big.join(' · ')} · the viewer compares files up to ${fmtBytes(opts.maxBytes)}`, acts: ['copyPatch', 'openFile', 'copyPath'] }; },
    dSubmodule: t => { const m = t.dread.meta, sm = m.submoduleCommits || {}; return { title: 'Submodule changed', text: sm.old || sm.new ? `${sm.old ? sm.old.slice(0, 7) : 'none'} → ${sm.new ? sm.new.slice(0, 7) : 'none'}` : t.path, acts: ['copyPath'] }; },
    dError: t => { const m = t.dread.meta, bad = [m.old, m.new].find(x => !['absent', 'text', 'image'].includes(x.state)) || {}; return { title: `Couldn't compare ${t.displayName}`, text: bad.detail || 'One side of the change could not be read.', acts: ['retry', 'copyPath'] }; },
  };
  const ACT_LABEL = { openInTerminal: 'Open in Terminal', openExternal: 'Open in Default App', revealInFinder: 'Show in Finder', copyPath: 'Copy Path', retry: 'Try Again', close: 'Close', closeViewer: 'Close Viewer',
    copyPatch: 'Copy Patch', openFile: 'Open File' };
  function screenHtml(t) {
    if (t && t.state === 'loading' && !t.cm) {
      return `<div class="loading-c vw-loading" role="status" aria-label="Loading ${esc(t.displayName)}"><div class="loading-h"><span class="yx-spin" style="width:11px;height:11px"></span>Loading…</div>` +
        `<div class="skel" style="width:42%"></div><div class="skel" style="width:68%"></div><div class="skel" style="width:55%"></div><div class="skel" style="width:74%"></div><div class="skel" style="width:30%"></div></div>`;
    }
    const dk = t && t.diff && t.state === 'ready' && t.dread && t.dread.meta ? diffKind(t.dread) : null;
    const key = !t ? 'none' : dk && SCREENS[dk] ? dk : ['tooLarge', 'binary'].includes(t.kind) ? t.kind : t.kind === 'image' ? 'image' : SCREENS[t.state] ? t.state : 'error';
    const s = SCREENS[key](t);
    const acts = (s.acts || []).filter(a => ['copyPath', 'retry', 'close', 'closeViewer', 'copyPatch', 'openFile'].includes(a) ? ((a !== 'close' && a !== 'closeViewer') || opts.platform !== 'phone') && (a !== 'copyPatch' || t.patch) : opts.intents.includes(a));
    return `<div class="empty vw-empty" role="${key === 'none' ? 'note' : 'alert'}" data-screen="${key}"><span class="mk2 vw-mk vw-mk-${key}" aria-hidden="true"><i></i></span><b>${esc(s.title)}</b><div>${esc(s.text)}</div>` +
      (acts.length ? `<div class="acts">${acts.map((a, i) => `<button class="yx-btn${i ? ' quiet' : ''}" type="button" data-act="${a}">${ACT_LABEL[a]}</button>`).join('')}</div>` : '') + '</div>';
  }

  /** Everything for the active tab. `swap`: the tab changed (the editor takes the tab's state). */
  function render(swap) {
    renderTabs();
    const t = active();
    const { text, mode } = renderChrome();
    // The tools beside the row change with the file (its width with them): the active tab stays in view.
    measureLater('reveal');
    $('#editor').hidden = !text || mode === 'preview';
    $('#md').hidden = !(text && mode === 'preview');
    const showImg = !!(t && t.kind === 'image' && t.image && t.state !== 'error');
    $('#img').hidden = !showImg;
    const dk = t && t.diff ? diffShown(t) : null;
    $('#diff').hidden = !dk;
    const showMedia = mediaShown(t);
    $('#media').hidden = !showMedia;
    $('#screen').hidden = text || showImg || !!dk || showMedia;
    if (!text && !showImg && !dk && !showMedia) $('#screen').innerHTML = screenHtml(t);
    if (dk) renderDiff(t);
    if (showImg) {
      const img = $('#img img');
      if (img.getAttribute('src') !== t.image.url) { img.removeAttribute('src'); img.alt = t.displayName; img.src = t.image.url; $('#img').classList.remove('actual'); }
    } else { $('#img img').removeAttribute('src'); }
    if (text && (swap || view.state !== t.cm)) {
      if (view.state !== t.cm) {
        view.setState(t.cm);
        if (t.view.scroll && !t.pendingView && !t.goto) scrollToLine(t.view.scroll.line, t.view.scroll.offset);
      }
    }
    if (text && mode === 'preview') renderPreview(t);
    renderStatus();
    syncMedia();
  }

  // ----------------------------------------------------------------
  // Audio and video: the host plays them with its own player over `#media` (the page draws no
  // player). The host hears where that area is (`mediaFrame`) whenever it changes: the tab shown,
  // a resize, maximize and restore, a screen or another tab in its place (`tabId: null`).

  const mediaShown = t => !!(t && t.kind === 'media' && t.state === 'ready');
  /** The page's CSS zoom (the phone's text size): one CSS px draws as this many of the web view's points. */
  function pageZoom() {
    const z = document.documentElement.style.zoom || '';
    const v = parseFloat(z) / (z.trim().endsWith('%') ? 100 : 1);
    return v > 0 ? v : 1;
  }
  /** What getBoundingClientRect's px are in CSS px of the zoomed page: WebKit on the Mac and Chromium
   *  scale boxes by the zoom, the iPhone's WebKit does not. Measured once per zoom. */
  let zKey = null, zBox = 1;
  function boxScale() {
    const z = document.documentElement.style.zoom || '';
    if (z === zKey) return zBox;
    const p = document.createElement('div');
    p.style.cssText = 'position:absolute;visibility:hidden;left:0;top:0;width:100px;height:100px;';
    document.body.appendChild(p);
    const h = p.getBoundingClientRect().height;
    p.remove();
    zKey = z; zBox = h > 0 ? h / 100 : 1;
    return zBox;
  }
  let mediaKey = JSON.stringify({ type: 'mediaFrame', tabId: null });
  /** Posts `mediaFrame` when it differs from the last one (`force`: a shown area again anyway). */
  function syncMedia(force) {
    const t = active(), el = $('#media');
    let m = { type: 'mediaFrame', tabId: null };
    if (mediaShown(t) && !el.hidden) {
      const r = el.getBoundingClientRect(), k = pageZoom() / boxScale(), pt = v => Math.round(v * k * 100) / 100;
      m = { type: 'mediaFrame', tabId: t.id, x: pt(r.left), y: pt(r.top), width: pt(r.width), height: pt(r.height) };
    }
    const key = JSON.stringify(m);
    if (key === mediaKey && !(force && m.tabId != null)) return;
    mediaKey = key;
    post(m);
  }
  new ResizeObserver(() => syncMedia()).observe($('#media'));
  window.addEventListener('resize', () => syncMedia());

  // ----------------------------------------------------------------
  // Markdown: Source | Preview. The preview is the chat's renderer (../Chat/render.js mdBlocks:
  // marked, raw HTML kept literal, links through the app, code blocks with Copy, Mermaid).

  function renderPreview(t) {
    if (!t || t.id !== activeId || !t.cm) return;
    const box = $('#md .vw-md-col');
    if (!t.done) { box.innerHTML = '<div class="loading-h"><span class="yx-spin" style="width:11px;height:11px"></span>Loading…</div>'; box.dataset.for = ''; return; }
    const doc = (t.id === activeId ? view.state : t.cm).doc;
    const key = t.id + ':' + t.readId + ':' + doc.length;
    if (box.dataset.for === key) return;
    box.dataset.for = key;
    box.innerHTML = R.mdBlocks(doc.toString()).map(b => `<div data-assistant-block>${b.html}</div>`).join('');
    if (box.querySelector('.mmd:not([data-state])')) window.YahuiDiagrams.draw();
  }
  function setMode(mode) {
    const t = active();
    if (!t || !isMarkdown(t)) return;
    if (t.view.mode !== 'preview' && t.cm) t.view.scroll = topOf();
    t.view.mode = mode === 'preview' ? 'preview' : 'source';
    render(true);
    queueTabs(true);
  }
  function toggleWrap() {
    const t = active();
    if (!t || !t.cm) return;
    t.view.wrap = !wrapOf(t);
    const top = topOf();
    view.dispatch({ effects: wrapC.reconfigure(t.view.wrap ? CM.EditorView.lineWrapping : []) });
    scrollToLine(top.line, 0);
    renderChrome(); queueTabs(true);
  }

  // ----------------------------------------------------------------
  // Diff tabs (the Changes tab): both sides of one changed file, drawn with
  // @codemirror/merge: unified (default) or side by side (offered when the viewer is wide; the
  // choice is remembered); unchanged regions collapsed; F7 / ⇧F7 step through the changes, J / K
  // (⌥↓ / ⌥↑) through the files of the list. One-sided changes (added, deleted), images, binary,
  // too large, conflicted and submodule files have their own views.

  const DIFF_COLLAPSE = { margin: 3, minSize: 4 };
  const DIFF_CONFIG = { scanLimit: 5000, timeout: 1500 };
  /** CodeMirror's character diff is exact only while the changed middle (between the common start
   *  and end) is under scanLimit × 8 characters; past it, a crude match, and past × 32 one change for
   *  all of it (a 5,000-line file edited at its start and end showed every line removed and added,
   *  drawn in full). Past it: git's way, a line diff (patience anchors, Myers between them), each
   *  changed line narrowed to its changed characters, computed once per read (a tab switch or a
   *  layout change draws it again). */
  const LINE_DIFF_FROM = DIFF_CONFIG.scanLimit * 8, LINE_DIFF_MAX_EDITS = 2000;
  function diffConfigFor(r) {
    if (r.lineDiff == null) {
      const a = sideText(r, 'old'), b = sideText(r, 'new'), n = Math.min(a.length, b.length);
      let p = 0, s = 0;
      while (p < n && a.charCodeAt(p) === b.charCodeAt(p)) p++;
      while (s < n - p && a.charCodeAt(a.length - 1 - s) === b.charCodeAt(b.length - 1 - s)) s++;
      r.lineDiff = n - p - s > LINE_DIFF_FROM;
    }
    if (!r.lineDiff) return DIFF_CONFIG;
    const whole = (a, b) => a === sideText(r, 'old') && b === sideText(r, 'new');
    return Object.assign({ override: (a, b) => whole(a, b) ? (r.changes = r.changes || (stats.diffs++, lineDiff(a, b))) : lineDiff(a, b) }, DIFF_CONFIG);
  }
  /** @codemirror/merge's Change (fromA, toA, fromB, toB; offset). */
  class Change {
    constructor(fromA, toA, fromB, toB) { this.fromA = fromA; this.toA = toA; this.fromB = fromB; this.toB = toB; }
    offset(a, b = a) { return new Change(this.fromA + a, this.toA + a, this.fromB + b, this.toB + b); }
  }
  function lineStarts(s) {
    const at = [0];
    for (let i = s.indexOf('\n'); i >= 0; i = s.indexOf('\n', i + 1)) at.push(i + 1);
    if (at[at.length - 1] !== s.length) at.push(s.length);
    return at;
  }
  /** Myers' diff of two arrays of numbers: the blocks [a0, a1, b0, b1] that differ, or null past `max` edits. */
  function myers(A, B, max) {
    const n = A.length, m = B.length, off = n + m + 1, V = new Int32Array(2 * off + 1), trace = [];
    let D = -1;
    for (let d = 0; d <= n + m && D < 0; d++) {
      if (d > max) return null;
      for (let k = -d; k <= d; k += 2) {
        let x = k === -d || (k !== d && V[off + k - 1] < V[off + k + 1]) ? V[off + k + 1] : V[off + k - 1] + 1, y = x - k;
        while (x < n && y < m && A[x] === B[y]) { x++; y++; }
        V[off + k] = x;
        if (x >= n && y >= m) { D = d; break; }
      }
      trace.push(V.slice(off - d - 1, off + d + 2));
    }
    const ops = [];   // [x, y, insert] from the end: B[y] inserted, or A[x] deleted, at (x, y)
    for (let d = D, x = n, y = m; d > 0; d--) {
      const P = trace[d - 1], at = k => P[k + d];   // after step d - 1: k in [-d, d]
      const k = x - y, down = k === -d || (k !== d && at(k - 1) < at(k + 1)), pk = down ? k + 1 : k - 1;
      x = at(pk); y = x - pk;
      ops.push([x, y, down]);
    }
    const blocks = [];
    for (let i = ops.length - 1; i >= 0; i--) {
      const [x, y, ins] = ops[i], b = blocks[blocks.length - 1];
      const x1 = ins ? x : x + 1, y1 = ins ? y + 1 : y;
      if (b && b[1] === x && b[3] === y) { b[1] = x1; b[3] = y1; } else blocks.push([x, x1, y, y1]);
    }
    return blocks;
  }
  /** Pairs [i, j] with A[i] === B[j] occurring once in A and once in B, the longest run increasing in both. */
  function anchors(A, B, n) {
    const ca = new Int32Array(n), cb = new Int32Array(n), at = new Int32Array(n);
    for (const v of A) ca[v]++;
    for (let j = 0; j < B.length; j++) { cb[B[j]]++; at[B[j]] = j; }
    const pairs = [];
    for (let i = 0; i < A.length; i++) if (ca[A[i]] === 1 && cb[A[i]] === 1) pairs.push([i, at[A[i]]]);
    // Longest increasing subsequence of the B positions (patience sorting).
    const tops = [], prev = new Int32Array(pairs.length);
    for (let k = 0; k < pairs.length; k++) {
      let lo = 0, hi = tops.length;
      while (lo < hi) { const mid = (lo + hi) >> 1; if (pairs[tops[mid]][1] < pairs[k][1]) lo = mid + 1; else hi = mid; }
      prev[k] = lo ? tops[lo - 1] : -1;
      tops[lo] = k;
    }
    const out = [];
    for (let k = tops.length ? tops[tops.length - 1] : -1; k >= 0; k = prev[k]) out.push(pairs[k]);
    return out.reverse();
  }
  function lineDiff(a, b) {
    const sa = lineStarts(a), sb = lineStarts(b), ids = new Map();
    const idsOf = (s, at) => { const o = new Int32Array(at.length - 1); for (let i = 0; i + 1 < at.length; i++) { const l = s.slice(at[i], at[i + 1]); let v = ids.get(l); if (v == null) ids.set(l, v = ids.size); o[i] = v; } return o; };
    const A = idsOf(a, sa), B = idsOf(b, sb), blocks = [];
    /** The lines [a0, a1) of A against [b0, b1) of B: their common ends aside, Myers (one block past its limit). */
    const gap = (a0, a1, b0, b1) => {
      while (a0 < a1 && b0 < b1 && A[a0] === B[b0]) { a0++; b0++; }
      while (a1 > a0 && b1 > b0 && A[a1 - 1] === B[b1 - 1]) { a1--; b1--; }
      if (a0 === a1 && b0 === b1) return;
      const m = a0 < a1 && b0 < b1 && myers(A.subarray(a0, a1), B.subarray(b0, b1), LINE_DIFF_MAX_EDITS);
      if (!m) { blocks.push([a0, a1, b0, b1]); return; }
      for (const [x0, x1, y0, y1] of m) blocks.push([x0 + a0, x1 + a0, y0 + b0, y1 + b0]);
    };
    // Patience's anchors: the lines found once on each side, in the same order; Myers between them
    // (each gap small, however many edits the file has).
    let a0 = 0, b0 = 0;
    for (const [x, y] of anchors(A, B, ids.size)) { gap(a0, x, b0, y); a0 = x + 1; b0 = y + 1; }
    gap(a0, A.length, b0, B.length);
    const out = [];
    const codes = (s, from, to) => { const o = new Uint16Array(to - from); for (let i = 0; i < o.length; i++) o[i] = s.charCodeAt(from + i); return o; };
    /** a[fa, ta) → b[fb, tb) as the characters that differ (as CodeMirror's own diff marks them):
     *  the common start and end aside, Myers on the characters of a short rest, else one change. */
    const narrow = (fa, ta, fb, tb) => {
      while (fa < ta && fb < tb && a.charCodeAt(fa) === b.charCodeAt(fb)) { fa++; fb++; }
      while (ta > fa && tb > fb && a.charCodeAt(ta - 1) === b.charCodeAt(tb - 1)) { ta--; tb--; }
      if (fa === ta && fb === tb) return;
      const m = fa < ta && fb < tb && ta - fa + tb - fb < 2000 && myers(codes(a, fa, ta), codes(b, fb, tb), 200);
      if (!m) { out.push(new Change(fa, ta, fb, tb)); return; }
      for (const [x0, x1, y0, y1] of m) out.push(new Change(fa + x0, fa + x1, fb + y0, fb + y1));
    };
    for (const [a0, a1, b0, b1] of blocks) {
      if (a1 - a0 === b1 - b0) for (let i = 0; i < a1 - a0; i++) narrow(sa[a0 + i], sa[a0 + i + 1], sb[b0 + i], sb[b0 + i + 1]);
      else narrow(sa[a0], sa[a1], sb[b0], sb[b1]);
    }
    return out;
  }
  const SECTION_LABEL = { conflicted: 'Conflicted', staged: 'Staged', unstaged: 'Unstaged', untracked: 'Untracked', branch: 'Branch' };
  const STATUS_LABEL = { added: 'Added', modified: 'Modified', deleted: 'Deleted', renamed: 'Renamed', copied: 'Copied', type_changed: 'Type changed',
    unmerged: 'Conflicted', untracked: 'Untracked' };
  /** The diff view shown (one at a time: the active diff tab's). */
  let dv = null;

  function newDiffRead(readId) {
    const side = () => ({ parts: [], chars: 0, done: false });
    return { readId, meta: null, old: side(), new: side(), text: { old: null, new: null } };
  }
  /** A diff read is whole: its meta came and every text side is done. */
  function diffComplete(r) {
    if (!r || !r.meta) return false;
    for (const k of ['old', 'new']) if (r.meta[k].state === 'text' && !r[k].done) return false;
    return true;
  }
  function sideText(r, k) {
    if (r.text[k] == null) r.text[k] = r.meta && r.meta[k].state === 'text' ? r[k].parts.join('') : '';
    return r.text[k];
  }
  /** What the read shows: text (the merge view), conflict, image, or one of the screens. */
  function diffKind(r) {
    const m = r.meta, o = m.old, n = m.new, st = [o.state, n.state];
    if (m.submodule) return 'dSubmodule';
    if (st.includes('tooLarge')) return 'dTooLarge';
    if (st.includes('image') && st.every(x => x === 'image' || x === 'absent')) return 'image';
    if (m.binary || st.includes('binary') || st.includes('image')) return 'dBinary';
    if (st.some(x => x !== 'text' && x !== 'absent')) return 'dError';
    if (m.section === 'conflicted') return 'conflict';
    return 'text';
  }
  /** The view kind when the active diff tab draws one (text, conflict, image), else null (a screen). */
  function diffShown(t) {
    if (!t.diff || t.state !== 'ready' || !diffComplete(t.dread)) return null;
    const k = diffKind(t.dread);
    return k === 'text' || k === 'conflict' || k === 'image' ? k : null;
  }

  function reloadDiff(t) {
    if (!t.dread || !t.dread.meta) { t.banner = null; requestRead(t); render(); return; }
    if (t.dnext) post({ type: 'cancelRead', tabId: t.id, readId: t.dnext.readId });
    t.dnext = newDiffRead('r' + (++readSeq));
    t.banner = t.touched ? 'reloading' : t.banner;
    post({ type: 'requestRead', tabId: t.id, readId: t.dnext.readId, path: t.path, maxBytes: opts.maxBytes, diff: true });
    renderChrome();
  }
  function readOf(t, readId) {
    if (t.dread && t.dread.readId === readId) return t.dread;
    if (t.dnext && t.dnext.readId === readId) return t.dnext;
    return null;
  }
  function onDiffMeta(m) {
    const t = tabById(m.tabId);
    if (!t || !t.diff) return;
    const r = readOf(t, m.readId);
    if (!r) { stats.dropped++; return; }
    const side = x => Object.assign({ state: 'absent' }, x || {});
    r.meta = Object.assign({}, m, { old: side(m.old), new: side(m.new) });
    if (m.status) t.diff.status = m.status;
    if (m.oldPath !== undefined) t.diff.oldPath = m.oldPath;
    diffProgress(t, r);
  }
  function onDiffChunk(c) {
    const t = tabById(c.tabId);
    if (!t || !t.diff) return;
    const r = readOf(t, c.readId), k = c.side === 'old' ? 'old' : 'new';
    if (!r || r[k].done || c.offset !== r[k].chars) { stats.dropped++; return; }
    const text = String(c.text || '');
    r[k].parts.push(text); r[k].chars += text.length; stats.chunks++;
    if (c.done) r[k].done = true;
    diffProgress(t, r);
  }
  function diffProgress(t, r) {
    if (!diffComplete(r)) { if (t.id === activeId) renderStatus(); return; }
    if (r === t.dnext) {
      // A reload is whole: it takes the place of what was shown (the scroll stays).
      if (t.id === activeId) dropDiffView(t);
      t.dread = r; t.dnext = null; t.banner = null;
    }
    t.state = 'ready'; t.done = true;
    if (t.id === activeId) { stats.renders++; render(); } else renderTabs();
  }
  /** The host: the patch can be copied (too large to compare). */
  function onDiffPatch(m) {
    const t = tabById(m.tabId);
    if (!t) return;
    t.patch = !!m.available;
    if (m.submodule && t.dread && t.dread.meta) t.dread.meta.submoduleCommits = m.submodule;
    if (t.id === activeId) render();
  }

  /** The layout drawn: side by side only when chosen and there is room (never switched under the user). */
  const wide = () => opts.platform !== 'phone' && (maximized || innerWidth >= 900);
  const layoutOf = () => opts.diffLayout === 'split' && wide() ? 'split' : 'unified';

  function diffExtensions(t, doc) {
    const lang = languageOf(t);
    const big = doc.length > opts.highlightMaxBytes;
    return [
      CM.lineNumbers(), CM.highlightSpecialChars(), CM.EditorState.readOnly.of(true), CM.EditorState.tabSize.of(4),
      editable(), big ? [] : CM.syntaxHighlighting(CM.classHighlighter), big || lang === 'plain' ? [] : languageExt(lang),
      CM.highlightSelectionMatches(), CM.search({ top: true }), CM.keymap.of([...keys, ...CM.searchKeymap, ...CM.defaultKeymap]),
      CM.EditorState.phrases.of({ '$ unchanged lines': 'Show $ unchanged lines' }),
      theme,
    ];
  }
  /** Conflict markers (<<<<<<< ======= >>>>>>> and |||||||) and the two sides between them. */
  function conflictDecorations(doc) {
    const b = new CM.RangeSetBuilder();
    let side = null;
    for (let n = 1; n <= doc.lines; n++) {
      const l = doc.line(n), s = l.text;
      let cls;
      if (/^<{7}( |$)/.test(s)) { cls = 'cm-conflictMarker'; side = 'ours'; }
      else if (/^\|{7}( |$)/.test(s)) { cls = 'cm-conflictMarker'; side = 'base'; }
      else if (/^={7}$/.test(s) && side) { cls = 'cm-conflictMarker'; side = 'theirs'; }
      else if (/^>{7}( |$)/.test(s) && side) { cls = 'cm-conflictMarker'; side = null; }
      else if (side) cls = 'cm-conflict-' + side;
      if (cls) b.add(l.from, l.from, CM.Decoration.line({ class: cls }));
    }
    return b.finish();
  }
  function dropDiffView(t) {
    if (!dv) return;
    if (!t || dv.tabId === t.id) {
      const tab = tabById(dv.tabId);
      if (tab && dv.scroller) tab.dscroll = dv.scroller.scrollTop;
      try { dv.destroy(); } catch (e) { /* gone */ }
      $('#dview').textContent = '';
      dv = null;
    }
  }
  /** The diff's main editor (unified, conflict; side by side: the new side). */
  const diffEditor = () => dv && (dv.mv ? dv.mv.b : dv.view);

  function renderDiff(t) {
    const kind = diffShown(t), r = t.dread, layout = kind === 'text' ? layoutOf() : kind;
    renderDiffHead(t, kind);
    if (dv && dv.tabId === t.id && dv.read === r && dv.layout === layout) return;
    dropDiffView(dv ? tabById(dv.tabId) : null);
    const box = $('#dview');
    const oldT = sideText(r, 'old'), newT = sideText(r, 'new');
    if (kind === 'image') {
      const fig = (k, label) => r.meta[k].state === 'image' ? `<figure><figcaption>${label}</figcaption><div class="vw-dimg-c"><img alt="${esc(label + ' ' + t.displayName)}" src="${esc(r.meta[k].url || '')}"></div></figure>` : '';
      box.innerHTML = `<div class="vw-dimg">${fig('old', r.meta.new.state === 'absent' ? 'Deleted' : 'Before')}${fig('new', r.meta.old.state === 'absent' ? 'Added' : 'After')}</div>`;
      dv = { tabId: t.id, read: r, layout, scroller: box.firstChild, destroy() {} };
    } else if (kind === 'conflict') {
      const st = CM.EditorState.create({ doc: newT, extensions: [diffExtensions(t, newT), CM.EditorView.decorations.of(conflictDecorations(CM.EditorState.create({ doc: newT }).doc))] });
      const view = new CM.EditorView({ state: st, parent: box });
      dv = { tabId: t.id, read: r, layout, view, scroller: view.scrollDOM, destroy: () => view.destroy() };
    } else if (layout === 'split') {
      const mv = new CM.MergeView({ a: { doc: oldT, extensions: diffExtensions(t, oldT) }, b: { doc: newT, extensions: diffExtensions(t, newT) },
        parent: box, highlightChanges: true, gutter: true, collapseUnchanged: DIFF_COLLAPSE, diffConfig: diffConfigFor(r) });
      dv = { tabId: t.id, read: r, layout, mv, scroller: mv.dom, destroy: () => mv.destroy() };
    } else {
      const st = CM.EditorState.create({ doc: newT, extensions: [diffExtensions(t, newT),
        CM.unifiedMergeView({ original: oldT, mergeControls: false, highlightChanges: true, gutter: true, syntaxHighlightDeletions: true,
          collapseUnchanged: DIFF_COLLAPSE, diffConfig: diffConfigFor(r) })] });
      const view = new CM.EditorView({ state: st, parent: box });
      dv = { tabId: t.id, read: r, layout, view, scroller: view.scrollDOM, destroy: () => view.destroy() };
    }
    box.dataset.layout = layout;
    if (!r.counted) countChanges(r);
    // Back where it was (a tab switch, a reload, a layout change).
    if (t.dscroll != null) { const y = t.dscroll; requestAnimationFrame(() => { if (dv && dv.tabId === t.id) dv.scroller.scrollTop = y; }); }
    else if (kind === 'text' && r.meta.old.state !== 'absent' && r.meta.new.state !== 'absent') {
      // The first change in view (a file opened here starts at its first change).
      const e = diffEditor();
      if (e && !t.touched) CM.goToNextChunk({ state: e.state, dispatch: tr => e.dispatch(tr) });
    }
    renderDiffStatus(t);
  }
  /** +a −d of the read: the host's (git's numstat) when it has them, else counted from the chunks. */
  function countChanges(r) {
    r.counted = true;
    if (r.meta.additions != null && r.meta.deletions != null) { r.adds = r.meta.additions; r.dels = r.meta.deletions; return; }
    const e = diffEditor();
    if (!e || !CM.getChunks(e.state)) { r.adds = r.meta.additions; r.dels = r.meta.deletions; return; }
    const oldT = sideText(r, 'old'), newT = sideText(r, 'new');
    const lines = (s, a, b) => { if (b <= a) return 0; const x = s.slice(a, Math.min(b, s.length)); const n = x.split('\n').length; return x.endsWith('\n') ? n - 1 : n; };
    let adds = 0, dels = 0;
    for (const c of CM.getChunks(e.state).chunks) { adds += lines(newT, c.fromB, c.toB); dels += lines(oldT, c.fromA, c.toA); }
    r.adds = adds; r.dels = dels;
  }
  function renderDiffHead(t, kind) {
    const h = $('#dhead'), m = t.dread && t.dread.meta;
    if (!m) { h.innerHTML = ''; return; }
    const st = STATUS_LABEL[m.status || t.diff.status] || '';
    const parts = [];
    if (m.oldPath && m.oldPath !== t.path) parts.push(`<span>${esc(st || 'Renamed')} from <b>${esc(m.oldPath)}</b></span>`);
    else if (st) parts.push(`<span class="${m.new.state === 'absent' ? 'dl' : m.old.state === 'absent' ? 'ad' : ''}">${esc(st)}</span>`);
    const sec = SECTION_LABEL[m.section || t.diff.section];
    const sides = [m.oldLabel, m.newLabel].filter(Boolean).join(' → ');
    if (sec || sides) parts.push(`<span class="q">${esc([sec, sides].filter(Boolean).join(' · '))}</span>`);
    if (kind === 'conflict') parts.push('<span class="q">The work tree with its conflict markers</span>');
    h.innerHTML = parts.join('');
    $('#diff').classList.toggle('deleted', m.new.state === 'absent');
  }
  function renderDiffStatus(t) {
    const r = t.dread, m = r && r.meta;
    const loading = t.state === 'loading' && !(m && diffComplete(r));
    $('#s-lang').textContent = m && diffShown(t) === 'text' ? LABEL[languageOf(t)] || languageOf(t) : '';
    $('#s-size').textContent = m && m.new.size != null && m.new.state !== 'absent' ? fmtBytes(m.new.size) : '';
    $('#s-pos').textContent = '';
    $('#s-diff').innerHTML = m && r.adds != null ? `<b class="ad">+${r.adds.toLocaleString('en-US')}</b> <b class="dl">−${(r.dels || 0).toLocaleString('en-US')}</b>` : m && m.binary ? 'bin' : '';
    $('#s-ro').hidden = !m;
    $('#s-load').textContent = loading ? 'Loading…' : '';
    $('#s-load').hidden = !loading;
    $('#progress').hidden = true;
  }
  function renderDiffTools(t, kind) {
    const on = !!(t && t.diff), text = kind === 'text';
    $('#dseg').hidden = !(text && wide());
    for (const b of $('#dseg').children) b.setAttribute('aria-pressed', String(b.dataset.layout === layoutOf()));
    $('#dprev').hidden = $('#dnext').hidden = !(text || kind === 'conflict');
    const m = t && t.dread && t.dread.meta;
    // Open File: the plain file tab beside it (the phone's sheet has no tabs to open it in).
    $('#dopen').hidden = !on || !m || m.new.state === 'absent' || opts.platform === 'phone';
  }

  /** F7 / ⇧F7 (and the arrows by the toolbar): the next or previous change. */
  function stepChange(d) {
    const e = diffEditor(), t = active();
    if (!e || !t || !t.diff) return false;
    if (dv.layout === 'conflict') {
      // The next conflict marker block.
      const doc = e.state.doc, at = doc.lineAt(e.state.selection.main.head).number;
      for (let n = at + d; n >= 1 && n <= doc.lines; n += d) if (/^<{7}( |$)/.test(doc.line(n).text)) {
        e.dispatch({ selection: { anchor: doc.line(n).from }, effects: CM.EditorView.scrollIntoView(doc.line(n).from, { y: 'center' }) }); break;
      }
    } else {
      (d > 0 ? CM.goToNextChunk : CM.goToPreviousChunk)({ state: e.state, dispatch: tr => e.dispatch(tr) });
    }
    t.touched = true;
    return true;
  }
  function setLayout(l) {
    opts.diffLayout = l === 'split' ? 'split' : 'unified';
    post({ type: 'prefs', diffLayout: opts.diffLayout });
    const t = active();
    if (t && t.diff) render(true);
  }
  /** The line shown in the new side (the caret's when the user moved it, else the first in view). */
  function diffLine() {
    const e = diffEditor();
    if (!e) return null;
    const sel = e.state.selection.main;
    if (sel.head > 0) return e.state.doc.lineAt(sel.head).number;
    const b = e.lineBlockAtHeight(e.scrollDOM.scrollTop - e.documentPadding.top);
    return e.state.doc.lineAt(b.from).number;
  }
  function openFileAt(t) {
    post({ type: 'openFileAt', tabId: t.id, path: t.path, line: diffShown(t) === 'text' || diffShown(t) === 'conflict' ? diffLine() : null });
  }
  function nextFile(d) {
    const t = active();
    if (!t || !t.diff) return false;
    post({ type: 'nextFile', tabId: t.id, path: t.path, section: t.diff.section, delta: d });
    return true;
  }
  /** Scrolls, clicks and keys in the diff: the user is reading it (a change then shows a banner
   *  instead of reloading under them). */
  for (const n of ['wheel', 'mousedown', 'touchstart', 'keydown']) $('#dview').addEventListener(n, () => { const t = active(); if (t && t.diff) t.touched = true; }, { passive: true, capture: true });
  $('#dseg').addEventListener('click', ev => { const b = ev.target.closest('[data-layout]'); if (b) setLayout(b.dataset.layout); });
  $('#dprev').addEventListener('click', () => stepChange(-1));
  $('#dnext').addEventListener('click', () => stepChange(1));
  $('#dopen').addEventListener('click', () => { const t = active(); if (t && t.diff) openFileAt(t); });
  let wideWas = null;
  window.addEventListener('resize', () => { const w = wide(); if (w !== wideWas) { wideWas = w; const t = active(); if (t && t.diff) render(); } });

  function openDiff(o) {
    o.diff = { section: o.section, status: o.status, oldPath: o.oldPath || null, sectionLabel: SECTION_LABEL[o.section] || '' };
    openFile(o);
  }
  function diffDebug(t) {
    if (!t || !t.diff) return null;
    const r = t.dread, m = r && r.meta, e = diffEditor();
    let chunks = null;
    try { chunks = e && CM.getChunks(e.state) ? CM.getChunks(e.state).chunks.length : null; } catch (x) { chunks = null; }
    return { section: t.diff.section, status: m ? m.status : t.diff.status, shown: diffShown(t), kind: m ? diffKind(r) : null, layout: dv && dv.tabId === t.id ? dv.layout : null,
      old: m ? m.old.state : null, new: m ? m.new.state : null, chars: r ? [r.old.chars, r.new.chars] : null, adds: r ? r.adds : null, dels: r ? r.dels : null,
      chunks, collapsed: document.querySelectorAll('#dview .cm-collapsedLines').length, conflictMarkers: document.querySelectorAll('#dview .cm-conflictMarker').length,
      deletedLines: document.querySelectorAll('#dview .cm-deletedLine, #dview .cm-deletedChunk').length,
      line: e ? e.state.doc.lineAt(e.state.selection.main.head).number : null, touched: t.touched, reloading: !!t.dnext, patch: t.patch,
      wide: wide(), images: document.querySelectorAll('#dview .vw-dimg img').length };
  }

  // ----------------------------------------------------------------
  // Copy, intents, links, the native context menu.

  function copy(text, what, btn) {
    post({ type: 'copy', text, what });
    if (btn) { btn.classList.add('done'); clearTimeout(btn._t); btn._t = setTimeout(() => btn.classList.remove('done'), 2000); }
  }
  function lineRef(t) {
    const st = view.state, r = st.selection.main, a = st.doc.lineAt(r.from).number, b = st.doc.lineAt(r.to).number;
    return t.path + ':' + a + (b !== a ? '-' + b : '');
  }
  function doCommand(name, id) {
    const t = id != null ? tabById(id) : active();
    switch (name) {
      case 'find': if (t && t.diff && diffEditor()) { const e = diffEditor(); e.focus(); CM.openSearchPanel(e); break; } if (t && t.cm) { if (t.view.mode === 'preview') setMode('source'); view.focus(); CM.openSearchPanel(view); } break;
      case 'findNext': if (t && t.cm) CM.findNext(view); break;
      case 'findPrevious': if (t && t.cm) CM.findPrevious(view); break;
      case 'gotoLine': if (t && t.cm) { if (t.view.mode === 'preview') setMode('source'); view.focus(); CM.gotoLine(view); } break;
      case 'toggleWrap': toggleWrap(); break;
      case 'togglePreview': if (t) setMode(t.view.mode === 'preview' ? 'source' : 'preview'); break;
      case 'copyPath': if (t) copy(t.path, 'path', $('#copypath')); break;
      case 'copyAbsolutePath': if (t) copy(t.absolutePath || t.path, 'absolutePath'); break;
      case 'copyFile': if (t && t.cm && t.done) copy((t.id === activeId ? view.state : t.cm).doc.toString(), 'file', $('#copyfile')); break;
      case 'copySelection': if (t && t.cm) { const s = view.state; copy(s.selection.ranges.map(r => s.sliceDoc(r.from, r.to)).join('\n'), 'selection'); } break;
      case 'copyLineReference': if (t && t.cm) copy(lineRef(t), 'lineReference'); break;
      case 'selectAll': if (t && t.cm) { view.focus(); CM.selectAll(view); } break;
      case 'closeTab': if (t) closeTab(t.id); else post({ type: 'closeRequested', how: 'command' }); break;
      case 'nextChange': return stepChange(1);
      case 'previousChange': return stepChange(-1);
      case 'nextFile': return nextFile(1);
      case 'previousFile': return nextFile(-1);
      case 'openFile': if (t && t.diff) openFileAt(t); break;
      case 'closeOtherTabs': if (t) for (const x of tabs.slice()) if (x !== t) closeTab(x.id); break;
      case 'pinTab': if (t) pin(t.id); break;
      case 'reload': if (t) reloadTab(t); break;
      case 'nextTab': case 'previousTab': {
        if (!tabs.length) break;
        const i = tabs.findIndex(x => x.id === activeId), d = name === 'nextTab' ? 1 : -1;
        activate(tabs[(i + d + tabs.length) % tabs.length].id); break;
      }
      default: return false;
    }
    return true;
  }
  function act(name, el) {
    const t = active();
    switch (name) {
      case 'reload': if (t) reloadTab(t); break;
      // Content already shown stays until the new read is whole (reloadTab); else a fresh read.
      case 'copyPatch': if (t && t.diff) post({ type: 'copyPatch', tabId: t.id }); if (el) { el.classList.add('done'); } break;
      case 'openFile': if (t && t.diff) openFileAt(t); break;
      case 'retry': if (t && t.diff) { t.banner = null; requestRead(t); render(); break; } if (t) { if (t.cm && t.kind === 'text') reloadTab(t); else { t.banner = null; t.cm = null; t.kind = null; t.image = null; requestRead(t); render(); } } break;
      case 'close': if (t) closeTab(t.id); break;
      case 'closeViewer': post({ type: 'closeRequested', how: 'command' }); break;
      case 'copyPath': if (t) copy(t.path, 'path', el); break;
      case 'openInTerminal': case 'openExternal': case 'revealInFinder':
        if (t) post({ type: 'intent', action: name, tabId: t.id, path: t.path, absolutePath: t.absolutePath }); break;
    }
  }
  /** A link in the Markdown preview: the web through the app; a relative path against the file's folder. */
  function openLink(a) {
    const t = active();
    if (a.dataset.kind !== 'local') { post({ type: 'openLink', kind: 'web', url: a.dataset.link, tabId: t && t.id }); return; }
    let p = a.dataset.path || '', line = null;
    const hash = p.indexOf('#');
    if (hash >= 0) { const m = p.slice(hash).match(/^#L(\d+)/); line = m ? +m[1] : null; p = p.slice(0, hash); }
    const lm = p.match(/:(\d+)(?::\d+)?$/);
    if (lm && !line) { line = +lm[1]; p = p.slice(0, lm.index); }
    let resolved = p;
    if (!p.startsWith('/') && !p.startsWith('~')) {
      const parts = (t ? dirOf(t.path) : '').split('/').filter(Boolean);
      for (const s of p.split('/')) { if (s === '..') parts.pop(); else if (s && s !== '.') parts.push(s); }
      resolved = parts.join('/');
    }
    post({ type: 'openLink', kind: 'local', url: a.dataset.link, path: resolved, relative: !p.startsWith('/') && !p.startsWith('~'), line, tabId: t && t.id });
  }
  function contextTarget(target, how) {
    const t = active();
    const tabEl = target.closest && target.closest('[data-tab]');
    if (tabEl) { const x = tabById(tabEl.dataset.tab); post({ type: 'contextTarget', how, area: 'tab', tabId: x.id, path: x.path, absolutePath: x.absolutePath, preview: x.preview }); return; }
    const area = target.closest('#editor') ? 'editor' : target.closest('#md') ? 'preview' : target.closest('#img') ? 'image' : target.closest('#status') ? 'status' : 'none';
    const m = { type: 'contextTarget', how, area, tabId: t ? t.id : null, path: t ? t.path : null, absolutePath: t ? t.absolutePath : null, selection: false };
    const a = target.closest('a[data-link]');
    if (a) m.link = { kind: a.dataset.kind, url: a.dataset.link };
    if (area === 'editor' && t && t.cm) {
      const st = view.state, r = st.selection.main;
      m.selection = !r.empty;
      if (!r.empty) m.selectionText = st.sliceDoc(r.from, r.to).slice(0, 1 << 20);
      let pos = r.head;
      try { if (target.closest('.cm-content')) pos = view.posAtDOM(target); } catch (e) { /* outside the text */ }
      m.line = st.doc.lineAt(r.empty ? pos : r.from).number;
      if (!r.empty) m.endLine = st.doc.lineAt(r.to).number;
      m.lineReference = t.path + ':' + m.line + (m.endLine && m.endLine !== m.line ? '-' + m.endLine : '');
    } else {
      const sel = getSelection();
      m.selection = !!(sel && !sel.isCollapsed);
      if (m.selection) m.selectionText = String(sel).slice(0, 1 << 20);
    }
    post(m);
  }

  // ----------------------------------------------------------------
  // Events.

  const tabsEl = $('#tabs');
  tabsEl.addEventListener('click', ev => {
    const x = ev.target.closest('[data-close]');
    if (x) { ev.stopPropagation(); closeTab(x.dataset.close); return; }
    const el = ev.target.closest('[data-tab]');
    if (el && !drag.moved) activate(el.dataset.tab);
  });
  tabsEl.addEventListener('dblclick', ev => {
    const el = ev.target.closest('[data-tab]');
    if (el) pin(el.dataset.tab); else post({ type: 'toggleMaximize' });
  });
  tabsEl.addEventListener('auxclick', ev => { const el = ev.target.closest('[data-tab]'); if (el && ev.button === 1) { ev.preventDefault(); closeTab(el.dataset.tab); } });
  tabsEl.addEventListener('mousedown', ev => { if (ev.button === 1) ev.preventDefault(); });
  // A vertical wheel over the tab row scrolls it sideways.
  tabsEl.addEventListener('scroll', tabFades, { passive: true });
  new ResizeObserver(() => { tabFades(); fitPath(); }).observe(document.body);
  tabsEl.addEventListener('wheel', ev => { if (Math.abs(ev.deltaY) > Math.abs(ev.deltaX)) { tabsEl.scrollLeft += ev.deltaY; ev.preventDefault(); } }, { passive: false });
  tabsEl.addEventListener('keydown', ev => {
    const el = ev.target.closest('[data-tab]');
    if (!el) return;
    const i = tabs.findIndex(x => x.id === el.dataset.tab);
    if (ev.key === 'ArrowRight' || ev.key === 'ArrowLeft') { const n = tabs[i + (ev.key === 'ArrowRight' ? 1 : -1)]; if (n) { activate(n.id); $(`#tabs [data-tab="${CSS.escape(n.id)}"]`).focus(); } ev.preventDefault(); }
    if (ev.key === 'Enter' || ev.key === ' ') { activate(el.dataset.tab); ev.preventDefault(); }
  });
  // Drag a tab along the row to reorder.
  const drag = { el: null, id: null, x: 0, moved: false };
  tabsEl.addEventListener('pointerdown', ev => {
    const el = ev.target.closest('[data-tab]');
    if (!el || ev.button !== 0 || ev.target.closest('[data-close]') || ev.pointerType === 'touch') return;
    Object.assign(drag, { el, id: el.dataset.tab, x: ev.clientX, moved: false });
  });
  window.addEventListener('pointermove', ev => {
    if (!drag.id) return;
    if (!drag.moved && Math.abs(ev.clientX - drag.x) < 5) return;
    drag.moved = true;
    const els = [...tabsEl.querySelectorAll('[data-tab]')];
    const over = els.find(e => { const r = e.getBoundingClientRect(); return ev.clientX >= r.left && ev.clientX < r.right; });
    if (!over || over.dataset.tab === drag.id) return;
    const from = tabs.findIndex(x => x.id === drag.id), to = tabs.findIndex(x => x.id === over.dataset.tab);
    tabs.splice(to, 0, tabs.splice(from, 1)[0]);
    renderTabs();
  });
  window.addEventListener('pointerup', () => {
    if (drag.id && drag.moved) queueTabs(true);
    drag.id = null;
    setTimeout(() => { drag.moved = false; }, 0);
  });

  $('#mdseg').addEventListener('click', ev => { const b = ev.target.closest('[data-mode]'); if (b && !b.disabled) setMode(b.dataset.mode); });
  $('#wrap').addEventListener('click', () => toggleWrap());
  $('#copyfile').addEventListener('click', () => doCommand('copyFile'));
  $('#copypath').addEventListener('click', () => doCommand('copyPath'));
  $('#max').addEventListener('click', () => post({ type: 'toggleMaximize' }));
  $('#img').addEventListener('click', () => $('#img').classList.toggle('actual'));
  $('#img img').addEventListener('load', ev => {
    const t = active();
    if (t && t.image) { t.image.w = ev.target.naturalWidth; t.image.h = ev.target.naturalHeight; t.state = 'ready'; renderPos(); }
  });
  $('#img img').addEventListener('error', ev => {
    const t = active();
    if (t && t.image && ev.target.getAttribute('src')) { t.state = 'error'; t.detail = 'The image did not load.'; render(); }
  });
  document.addEventListener('click', ev => {
    const a = ev.target.closest('[data-act], [data-link], [data-copy-code]');
    if (!a) return;
    if (a.hasAttribute('data-copy-code')) { const c = a.closest('.cb').querySelector('code'); copy(c ? c.textContent : '', 'code', a); return; }
    if (a.hasAttribute('data-link') && !a.dataset.act) { ev.preventDefault(); openLink(a); return; }
    if (a.dataset.act === 'mmd-source') { window.YahuiDiagrams.toggleSource(a); return; }
    act(a.dataset.act, a);
  });
  document.addEventListener('contextmenu', ev => contextTarget(ev.target, 'contextmenu'), true);
  // A long press (the phone): held still about 450 ms.
  let press = null;
  document.addEventListener('touchstart', ev => {
    const p = ev.touches && ev.touches[0];
    clearTimeout(press && press.timer);
    press = { x: p ? p.clientX : 0, y: p ? p.clientY : 0, target: ev.target, timer: setTimeout(() => { if (press) contextTarget(press.target, 'longpress'); press = null; }, 450) };
  }, { capture: true, passive: true });
  document.addEventListener('touchmove', ev => {
    const p = ev.touches && ev.touches[0];
    if (press && (!p || Math.abs(p.clientX - press.x) > 8 || Math.abs(p.clientY - press.y) > 8)) { clearTimeout(press.timer); press = null; }
  }, { capture: true, passive: true });
  for (const n of ['touchend', 'touchcancel']) document.addEventListener(n, () => { if (press) { clearTimeout(press.timer); press = null; } }, { capture: true, passive: true });

  document.addEventListener('keydown', ev => {
    const mod = isMac ? ev.metaKey : ev.ctrlKey;
    const at = active();
    if (at && at.diff && !ev.target.closest('.cm-panels, input, textarea')) {
      if (ev.key === 'F7' && !mod && !ev.altKey) { ev.preventDefault(); stepChange(ev.shiftKey ? -1 : 1); return; }
      if (!mod && !ev.ctrlKey && !ev.shiftKey && ((!ev.altKey && (ev.key === 'j' || ev.key === 'k')) || (ev.altKey && (ev.key === 'ArrowDown' || ev.key === 'ArrowUp')))) {
        ev.preventDefault(); nextFile(ev.key === 'j' || ev.key === 'ArrowDown' ? 1 : -1); return;
      }
    }
    if (mod && !ev.shiftKey && !ev.altKey && (ev.key === 'w' || ev.key === 'W')) { ev.preventDefault(); doCommand('closeTab'); return; }
    if (ev.ctrlKey && ev.key === 'Tab') { ev.preventDefault(); doCommand(ev.shiftKey ? 'previousTab' : 'nextTab'); return; }
    if (mod && ev.shiftKey && (ev.key === 'v' || ev.key === 'V')) { const t = active(); if (t && isMarkdown(t)) { ev.preventDefault(); doCommand('togglePreview'); } return; }
    if (mod && !ev.shiftKey && (ev.key === 'f' || ev.key === 'F') && !ev.target.closest('.cm-editor')) { ev.preventDefault(); doCommand('find'); return; }
    if (mod && !ev.shiftKey && (ev.key === 'l' || ev.key === 'L') && !ev.target.closest('.cm-editor')) { ev.preventDefault(); doCommand('gotoLine'); return; }
    if (ev.key === 'Escape' && !ev.defaultPrevented && !ev.target.closest('.cm-panels')) post({ type: 'closeRequested', how: tabs.length ? 'escape' : 'command' });
  });

  // ----------------------------------------------------------------
  // The native interface.

  function applyPlatform() {
    document.documentElement.dataset.platform = opts.platform;
    document.body.classList.toggle('phone', opts.platform === 'phone');
    document.body.classList.toggle('ios', opts.platform === 'phone' || opts.platform === 'pad');
    view.dispatch({ effects: editC.reconfigure(editable()) });
  }
  function setFontSize(px) {
    opts.fontSize = +px || 12;
    document.documentElement.style.setProperty('--vw-font-size', opts.fontSize + 'px');
    view.requestMeasure();
  }
  function setTheme(t) {
    const was = document.documentElement.dataset.theme;
    document.documentElement.dataset.theme = t;
    if (was !== t) window.YahuiDiagrams.redraw();
  }

  window.yahuiViewer = {
    /** {theme, platform: 'mac'|'pad'|'phone', fontSize, wrap, maxBytes, highlightMaxBytes, previewMaxBytes, intents} */
    init(o) {
      if (typeof o === 'string') o = JSON.parse(o);
      o = o || {};
      for (const k of ['platform', 'wrap', 'maxBytes', 'highlightMaxBytes', 'previewMaxBytes', 'diffLayout']) if (o[k] != null) opts[k] = o[k];
      if (Array.isArray(o.intents)) opts.intents = o.intents.slice();
      if (o.theme) setTheme(o.theme);
      setFontSize(o.fontSize || opts.fontSize);
      applyPlatform();
      render(true);
    },
    setTheme, setFontSize,
    openFile(o) { if (typeof o === 'string') o = JSON.parse(o); openFile(o); },
    /** A diff tab: {tabId, path, displayName, rootLabel, preview, section, status, oldPath}. */
    openDiff(o) { if (typeof o === 'string') o = JSON.parse(o); openDiff(o); },
    /** {tabId, readId, section, status, oldPath, additions, deletions, binary, submodule, oldLabel, newLabel,
     *   old: {state: absent|text|image|binary|tooLarge|notFound|error, size, mime, url, detail}, new: {…}} */
    diffMeta(m) { if (typeof m === 'string') m = JSON.parse(m); onDiffMeta(m); },
    /** {tabId, readId, side: 'old'|'new', offset (characters), text, done} */
    diffChunk(c) { if (typeof c === 'string') c = JSON.parse(c); onDiffChunk(c); },
    /** {tabId, available, submodule?: {old, new}} */
    diffPatch(m) { if (typeof m === 'string') m = JSON.parse(m); onDiffPatch(m); },
    fileMeta(m) { if (typeof m === 'string') m = JSON.parse(m); onMeta(m); },
    fileChunk(c) { if (typeof c === 'string') c = JSON.parse(c); onChunk(c); },
    fileState(s) { if (typeof s === 'string') s = JSON.parse(s); onState(s); },
    imageSource(m) {
      if (typeof m === 'string') m = JSON.parse(m);
      const t = tabById(m.tabId);
      if (!t || (m.readId != null && m.readId !== t.readId)) return;
      t.kind = 'image'; t.cm = null; t.done = true; t.state = 'loading';
      t.image = { url: String(m.url), w: m.width || null, h: m.height || null };
      render();
    },
    /** The file changed on disk (the host watches it): a banner with Reload. */
    fileChanged(m) {
      const t = tabById(m && m.tabId != null ? m.tabId : m);
      if (!t) return;
      if (t.state === 'idle') return;
      // A diff: read again in place while it has not been read (scrolled, clicked); else a banner.
      if (t.diff) { if (t.touched && t.dread && t.dread.meta) { t.banner = 'changed'; render(); } else reloadDiff(t); return; }
      // Shown content (text, an image, the media being played) stays, with a banner; else read it again.
      if (!t.cm && t.kind !== 'image' && !mediaShown(t)) { requestRead(t); render(); return; }
      t.banner = 'changed'; render();
    },
    closeTab(id) { closeTab(id && id.tabId != null ? id.tabId : id); },
    activateTab(id) { activate(id && id.tabId != null ? id.tabId : id); },
    /** Restore: the tabs (with their view state) and the active one; only the active tab is read now. */
    setTabs(s) {
      if (typeof s === 'string') s = JSON.parse(s);
      for (const t of tabs) cancel(t);
      tabs.length = 0; activeId = null;
      for (const o of (s && s.tabs) || []) if (!tabById(o.tabId)) tabs.push(new Tab(o));
      const a = s && s.active != null && tabById(s.active) ? String(s.active) : tabs[0] && tabs[0].id;
      if (a) activate(a); else { render(true); queueTabs(true); }
    },
    setMaximized(on) { const was = layoutOf(); maximized = !!on; const t = active(); if (t && t.diff && layoutOf() !== was) render(); else renderChrome(); syncMedia(true); },
    /** A native menu item or shortcut: find, findNext, findPrevious, gotoLine, toggleWrap, togglePreview, copyPath,
     *  copyAbsolutePath, copyFile, copySelection, copyLineReference, selectAll, closeTab, closeOtherTabs, pinTab,
     *  reload, nextTab, previousTab. `tabId` for the tab's own menu (else the active tab). */
    command(name, tabId) { return doCommand(name, tabId); },
    snapshot() { return JSON.stringify(snapshot()); },
    // For the checks: state as numbers and keys, never content.
    debug() {
      const t = active();
      return JSON.stringify({
        tabs: tabs.map(x => ({ id: x.id, path: x.path, preview: x.preview, kind: x.kind, state: x.state, banner: x.banner, done: x.done, bytes: x.bytes, readId: x.readId, mode: x.view.mode, wrap: wrapOf(x) })),
        active: activeId, maximized, platform: opts.platform,
        shown: $('#app').dataset.kind, screen: ($('#screen [data-screen]') || { dataset: {} }).dataset.screen || null,
        doc: t && t.cm ? { length: view.state.doc.length, lines: view.state.doc.lines } : null,
        language: t ? languageOf(t) : null,
        selection: t && t.cm ? selOf(view.state) : null,
        top: t && t.cm && t.kind === 'text' && !$('#editor').hidden ? topOf() : null,
        renderedLines: view.contentDOM.querySelectorAll('.cm-line').length,
        flash: view.contentDOM.querySelectorAll('.cm-flash').length,
        search: !!view.dom.querySelector('.cm-search'),
        diff: diffDebug(t), diffLayout: opts.diffLayout, mediaFrame: JSON.parse(mediaKey),
        theme: document.documentElement.dataset.theme || null,
        stats,
      });
    },
    /** The editor view, for the checks. */
    get view() { return view; },
  };
  applyPlatform();
  setFontSize(opts.fontSize);
  render(true);
  post({ type: 'ready' });
})();
