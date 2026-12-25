/* Chat rows as HTML: one function per row type, the design's renderer markup
 * (the design's renditions; classes in design.css). Content is
 * always escaped; Markdown goes through marked with raw HTML kept literal,
 * math drawn by KaTeX, links opened only by the app on an explicit click, remote images shown as
 * link chips ("Image: <host>", never fetched by the page) and local images in
 * the workspace (or attached) as thumbnails read through the host. Bodies by
 * reference load on demand (P0-14 byte tiers).
 */
(function (root) {
  'use strict';
  const P = root.YahuiChatProjection;

  const KB = 1024, MB = 1024 * 1024;
  const TIER_WHOLE = 32 * KB, TIER_HEADTAIL = MB, TIER_VIEWER = 10 * MB;

  function esc(s) {
    return String(s == null ? '' : s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  }
  function fmtBytes(n) {
    if (n == null) return '';
    if (n < KB) return n + ' B';
    if (n < MB) return (n / KB).toFixed(n < 10 * KB ? 1 : 0) + ' KB';
    return (n / MB).toFixed(1) + ' MB';
  }
  // One formatter (what toLocaleString('en-US') makes on every call, which is slow per line number).
  const NUM = new Intl.NumberFormat('en-US');
  function fmtNum(n) { return NUM.format(Number(n)); }
  function fmtTokens(n) { return n >= 999500 ? +(n / 1e6).toFixed(1) + 'M' : n >= 1000 ? Math.round(n / 1000) + 'k' : String(n); }
  // A cost (`Cost`): a currency code in its currency's form ("$4.86"; under its smallest unit "<$0.01",
  // never "$0.00"); any other unit after the number as the source names it ("12.5 credits").
  const MONEY = new Map();
  function fmtCost(c) {
    const a = Number(c.amount), cur = String(c.currency || '');
    if (!isFinite(a)) return '';
    if (/^[A-Za-z]{3}$/.test(cur)) {
      const code = cur.toUpperCase();
      let f = MONEY.get(code);
      if (!f) MONEY.set(code, f = new Intl.NumberFormat('en-US', { style: 'currency', currency: code }));
      const unit = Math.pow(10, -f.resolvedOptions().maximumFractionDigits);
      return a > 0 && a < unit / 2 ? '<' + f.format(unit) : f.format(a);
    }
    return fmtNum(Math.round(a * 100) / 100) + (cur ? ' ' + cur : '');
  }
  /**
   * Token usage (`turn.usage`, `info.usage`: the source's own counters, each only when known), or
   * null: `words` the one line drawn ("10k tokens · $0.21": the source's total, else its input and
   * output added; the cost), `parts` every known count and the cost, for a tooltip.
   */
  function usageFacts(u) {
    if (!u) return null;
    const parts = [['Input', u.input_tokens], ['Output', u.output_tokens], ['Cache read', u.cache_read_tokens], ['Cache write', u.cache_write_tokens],
      ['Thinking', u.reasoning_tokens], ['Total', u.total_tokens]].filter(x => x[1] != null).map(x => x[0] + ' ' + fmtTokens(x[1]));
    const n = u.total_tokens != null ? u.total_tokens : u.input_tokens != null && u.output_tokens != null ? u.input_tokens + u.output_tokens : null;
    const tokens = n != null ? fmtTokens(n) + ' tokens' : '';
    const cost = u.cost ? fmtCost(u.cost) : '';
    if (cost) parts.push('Cost ' + cost);
    const words = [tokens, cost].filter(Boolean).join(' · ');
    return words ? { words, tokens, cost, parts } : null;
  }
  /** A turn's usage (usageFacts) as drawn after its other facts: the line, the parts on hover. */
  const usageSpan = f => `<span class="use" title="${esc(f.parts.join('\n'))}">${esc(f.words)}</span>`;
  function fmtTime(iso) {
    if (!iso) return '';
    const d = new Date(iso);
    if (isNaN(d)) return '';
    return String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0');
  }
  function fmtDate(iso) {
    const d = new Date(iso);
    if (isNaN(d)) return '';
    return d.toLocaleString('en-US', { month: 'short', day: 'numeric' }) + ', ' + fmtTime(iso);
  }
  /** A usage limit's banner words (`live.limit`) at `now` (ms): `until`, the time it counts down to; `lead`, what
   *  happens then, or with no countdown the state itself (the source's message then on hover); `note`, whether the
   *  agent goes on by itself (`auto_continue`); `changes`: the words change when the countdown ends (the banner is
   *  drawn again then). scheduled: "continues automatically", counting down to `continues_at` when the agent names
   *  it, else to the reset; once that time has passed, "about to continue" (`passed`: that time, so the banner is
   *  drawn again if the device's clock goes back before it). awaiting_user: the limit has reset
   *  and the agent waits for the user. unknown (or a word this page does not know): the reset only, nothing said
   *  about continuing. cancelled, or absent (the agent never goes on by itself): "won't continue automatically".
   *  With no time at all, only an explicit scheduled or cancelled is said. */
  function limitWords(l, now = Date.now()) {
    const ac = l.auto_continue;
    if (ac === 'awaiting_user') return { until: null, lead: 'has reset', note: 'waiting for you to continue', changes: false };
    const at = ac === 'scheduled' && l.continues_at ? l.continues_at : null;
    // When a scheduled limit goes on: the time the agent names, else the reset.
    const goes = ac === 'scheduled' ? at || l.resets_at || null : null;
    // `passed`: the time that passed; the device's clock set back before it, the countdown comes back (drawn again).
    if (goes && Date.parse(goes) <= now) return { until: null, lead: 'about to continue', note: '', changes: false, passed: goes };
    const until = at || l.resets_at || null;
    let note = ac === 'scheduled' ? (at ? '' : 'continues automatically')
      : ac == null || ac === 'cancelled' ? 'won’t continue automatically' : '';
    if (!until && ac == null) note = '';
    return { until, lead: !until ? '' : at ? 'continues automatically' : 'resets', note, changes: !!goes };
  }
  /** A running clock or a countdown: m:ss, and h:mm:ss from an hour (a usage limit's hours read as hours). */
  function fmtClock(ms) {
    const s = Math.max(0, Math.floor(ms / 1000));
    const ss = String(s % 60).padStart(2, '0');
    return s < 3600 ? Math.floor(s / 60) + ':' + ss : Math.floor(s / 3600) + ':' + String(Math.floor(s / 60) % 60).padStart(2, '0') + ':' + ss;
  }
  function firstLine(s) { return String(s || '').split('\n')[0]; }
  function lineCount(s) { if (!s) return 0; let n = 1; for (let i = 0; i < s.length; i++) if (s.charCodeAt(i) === 10) n++; return s.endsWith('\n') ? n - 1 : n; }
  function rel(path, cwd) {
    if (!path) return '';
    if (cwd && path.startsWith(cwd + '/')) return path.slice(cwd.length + 1);
    return path;
  }
  const dis = open => `<i class="dis${open ? ' open' : ''}" aria-hidden="true"></i>`;

  // ------------------------------------------------------------------
  // Markdown (marked, block by block: a streaming answer re-parses only its
  // own text, and unchanged blocks keep their HTML and DOM).

  // ------------------------------------------------------------------
  // Links. A web link (http, https, mailto) and a local link (a file on the
  // pane's machine: an absolute path, `~/…`, a `file:` URL, or a path
  // relative to the session's folder, which is how agents link the files
  // they touched) are both drawn as links, each with its kind's icon (a
  // globe, a display), the full address as the hover text. Any other
  // scheme (javascript:, data:, …) stays text. Local links used to be
  // dropped to their text, so file links never showed as links.

  /** {kind: 'web'|'local', url, path?} for an href, or null (not a link). */
  function linkTarget(href) {
    href = String(href || '').trim();
    if (!href || href.startsWith('#')) return null;
    if (/^(https?:|mailto:)/i.test(href)) return { kind: 'web', url: href };
    if (/^file:/i.test(href)) {
      try { return { kind: 'local', url: href, path: decodeURIComponent(new URL(href).pathname) }; } catch (e) { return null; }
    }
    if (/^[a-z][a-z0-9+.-]*:/i.test(href)) return null;
    let path = href;
    try { path = decodeURIComponent(href); } catch (e) { /* as written */ }
    return { kind: 'local', url: href, path };
  }
  function linkHtml(target, inner) {
    return `<a href="${esc(target.url)}" class="lk lk-${target.kind}" data-link="${esc(target.url)}" data-kind="${target.kind}"` +
      (target.path != null ? ` data-path="${esc(target.path)}"` : '') + ` title="${esc(target.path != null ? target.path : target.url)}">${inner}</a>`;
  }
  /** Plain text (a user's message) with its web and file: URLs as links; `opt.herdr`: its Herdr addresses too. */
  function linkifyText(s, opt) {
    const re = /\b(?:https?:\/\/|file:\/\/\/?)[^\s<>"'`]+/gi;
    const text = opt && opt.herdr ? herdrText : esc;
    let out = '', last = 0, m;
    while ((m = re.exec(s))) {
      let url = m[0];
      // Trailing punctuation belongs to the sentence (a closing parenthesis only when unbalanced).
      while (/[.,;:!?'"]$/.test(url) || (url.endsWith(')') && (url.match(/\(/g) || []).length < (url.match(/\)/g) || []).length)) url = url.slice(0, -1);
      const t = linkTarget(url);
      out += text(s.slice(last, m.index)) + (t ? linkHtml(t, esc(url)) : esc(url));
      last = m.index + url.length;
      re.lastIndex = last;
    }
    return out + text(s.slice(last));
  }

  // ------------------------------------------------------------------
  // Herdr addresses in the text of a user's or an agent's message: `machine:workspace:tab:pane`,
  // `workspace:tab:pane` or `tab:pane`, written as Copy Herdr Address writes them (Herdr's own IDs:
  // `machine-a:w1:t2:p3`, `machine-a:w11:tF:p2T`: each number after `w`, `t`, `p` in Herdr's alphabet of digits
  // and capital letters without I, L, O, U, never lower case). Recognised by their shape alone (the page knows no
  // machines and no catalog): not inside a word, a URL or a path, not in a fenced code block; a code span that
  // holds one address and nothing else is one too. Drawn as a link (`.lk-herdr`); a click posts `herdrAddress {address}` and the
  // host finds the pane, missing parts taken from the pane the page shows.

  const HERDR_NAME = '[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?';
  const HERDR_ID = '[0-9A-HJKMNP-TV-Z]+';
  const HERDR_ADDR = `(?:(?:${HERDR_NAME}:)?w${HERDR_ID}:)?t${HERDR_ID}:p${HERDR_ID}`;
  // Not part of a longer word, number, URL, path, address or e-mail on either side (a sentence's full stop may follow).
  const HERDR_BEFORE = '(?<![A-Za-z0-9_.:/@\\\\~-])', HERDR_AFTER = '(?![A-Za-z0-9_:/@\\\\~-]|\\.[A-Za-z0-9_])';
  const HERDR_IN_TEXT = new RegExp(HERDR_BEFORE + HERDR_ADDR + HERDR_AFTER, 'g');
  const HERDR_AT = new RegExp('^' + HERDR_ADDR + HERDR_AFTER);
  const HERDR_WHOLE = new RegExp('^' + HERDR_ADDR + '$');
  const herdrLinkHtml = (address, inner) =>
    `<a class="lk lk-herdr" role="link" tabindex="0" data-act="herdr" data-target="${esc(address)}" title="${esc(address)}">${inner}</a>`;
  /** Plain text, escaped, with its Herdr addresses as links. */
  function herdrText(s) {
    let out = '', last = 0;
    for (const m of String(s).matchAll(HERDR_IN_TEXT)) {
      out += esc(s.slice(last, m.index)) + herdrLinkHtml(m[0], esc(m[0]));
      last = m.index + m[0].length;
    }
    return out + esc(s.slice(last));
  }
  /** The Herdr addresses `s` holds as plain text, in order (tests). */
  const herdrAddresses = s => [...String(s).matchAll(HERDR_IN_TEXT)].map(m => m[0]);
  // While a user's or an agent's message is parsed (mdBlocks with `herdr`): marked's own Markdown is shared with
  // plans, messages between agents and the like, which link no address.
  let herdrOn = false;
  const herdrExtension = {
    name: 'herdr', level: 'inline',
    start(src) {
      if (!herdrOn) return undefined;
      HERDR_IN_TEXT.lastIndex = 0;
      const m = HERDR_IN_TEXT.exec(src);
      HERDR_IN_TEXT.lastIndex = 0;
      return m ? m.index : undefined;
    },
    tokenizer(src, tokens) {
      if (!herdrOn || (this.lexer && this.lexer.state && this.lexer.state.inLink)) return undefined;
      const m = HERDR_AT.exec(src);
      if (!m) return undefined;
      // What came just before (the token before it ends there) is no part of a longer word or path.
      const prev = tokens && tokens.length ? String(tokens[tokens.length - 1].raw || '') : '';
      if (/[A-Za-z0-9_.:/@\\~-]$/.test(prev)) return undefined;
      return { type: 'herdr', raw: m[0], text: m[0] };
    },
    renderer(t) { return herdrOn ? herdrLinkHtml(t.text, esc(t.text)) : esc(t.text); },
  };

  /** A Mermaid diagram's place: the diagram once drawn, Source to see (and copy) what it was drawn from. */
  function mermaidHtml(src) {
    return `<div class="mmd" data-src="${esc(src)}"><div class="mmd-d" role="img" aria-label="Diagram"><span class="mmd-wait">Drawing the diagram…</span></div>` +
      `<div class="mmd-bar"><a class="lnk" data-act="mmd-source" role="button" tabindex="0" aria-expanded="false">Source</a></div>` +
      `<div class="cb mmd-src" hidden><pre><code data-lang="mermaid">${esc(src)}</code></pre><button class="cb-copy cpy" type="button" data-copy-code title="Copy code" aria-label="Copy code"><i aria-hidden="true"></i></button></div></div>`;
  }

  // ------------------------------------------------------------------
  // Math (KaTeX, vendor/katex/). Display: `$$…$$` and `\[…\]`; inline: `\(…\)` and `$…$`. A `$…$` is
  // math only when its content is on one line and starts and ends with a non-space, and the closing
  // `$` is not followed by a letter, digit or `_` (it would start a word), so "costs $5 and $10",
  // `$HOME` and `$HOME/$USER` stay text. Never in code (marked
  // takes code spans and blocks first), and `\$` is a dollar (marked's escape). Math is a marked token,
  // so `_` and `*` inside it are not emphasis; the emphasis tokenizer is also shown the math masked, so
  // an emphasis around math does not end inside it. Bad TeX: its source in the error colour.

  const MATH_RULES = [
    [/^\$\$((?:(?!\n[ \t]*\n)[\s\S])+?)\$\$/, true],
    [/^\\\[((?:(?!\n[ \t]*\n)[\s\S])+?)\\\]/, true],
    [/^\\\(((?:(?!\n[ \t]*\n)[\s\S])+?)\\\)/, false],
    [/^\$(?=[^\s$])((?:\\[^\n]|[^\\$\n])+)\$(?!\w)/, false, true],
  ];
  /** The math at the start of `src`: {raw, tex, display}, or null. */
  function mathAt(src) {
    for (const [re, display, dollar] of MATH_RULES) {
      const m = re.exec(src);
      if (m && m[1].trim() && !(dollar && /\s$/.test(m[1]))) return { raw: m[0], tex: m[1].trim(), display };
    }
    return null;
  }
  const mathCache = new Map();
  /** TeX as HTML: KaTeX's (display math in its own sideways-scrolling box, `.math-d`), else the source. */
  function mathHtml(tex, display) {
    const key = (display ? 'D' : 'I') + tex;
    let html = mathCache.get(key);
    if (html != null) return html;
    const src = display ? `$$${tex}$$` : `$${tex}$`;
    if (root.katex) {
      try {
        html = root.katex.renderToString(tex, { displayMode: display, throwOnError: false, errorColor: 'var(--danger)', output: 'htmlAndMathml' });
      } catch (e) { html = `<span class="katex-error" title="${esc(String(e && e.message || e))}">${esc(src)}</span>`; }
    } else html = `<span class="math-src">${esc(src)}</span>`;
    if (display) html = `<span class="math-d">${html}</span>`;
    mathCache.set(key, html);
    if (mathCache.size > 2000) mathCache.delete(mathCache.keys().next().value);
    return html;
  }
  /** marked's masked inline source (escapes `++`, code spans and links `[aa…]`) with the math in the
   * part still to lex (`src`, its tail) masked too, for the emphasis tokenizer. */
  function maskMath(src, masked) {
    const off = masked.length - src.length, tail = masked.slice(off);
    let out = '', last = 0;
    for (let i = 0; i < src.length; i++) {
      const dollar = tail[i] === '$';
      if (!dollar && !(src[i] === '\\' && (src[i + 1] === '(' || src[i + 1] === '[') && tail[i] === '+')) continue;
      const m = mathAt(dollar ? tail.slice(i) : src.slice(i));
      if (!m) continue;
      out += tail.slice(last, i) + 'a'.repeat(m.raw.length);
      last = i + m.raw.length;
      i = last - 1;
    }
    return last ? masked.slice(0, off) + out + tail.slice(last) : masked;
  }
  const MATH_BLOCK = /^ {0,3}(?:\$\$((?:(?!\n[ \t]*\n)[\s\S])+?)\$\$|\\\[((?:(?!\n[ \t]*\n)[\s\S])+?)\\\]) *(?:\n+|$)/;
  const mathExtensions = [
    { name: 'mathBlock', level: 'block',
      start(src) { const m = /(?:^|\n) {0,3}(?:\$\$|\\\[)/.exec(src); return m ? m.index + (m[0][0] === '\n' ? 1 : 0) : undefined; },
      tokenizer(src) {
        const m = MATH_BLOCK.exec(src);
        const tex = m && (m[1] != null ? m[1] : m[2]).trim();
        if (tex) return { type: 'mathBlock', raw: m[0], text: tex };
      },
      renderer(t) { return mathSource(mathHtml(t.text, true), t.raw) + '\n'; } },
    { name: 'math', level: 'inline',
      start(src) { const i = src.search(/\$|\\[([]/); return i < 0 ? undefined : i; },
      tokenizer(src) { const m = mathAt(src); if (m) return { type: 'math', raw: m.raw, text: m.tex, display: m.display }; },
      renderer(t) { return mathSource(mathHtml(t.text, t.display), t.raw); } },
  ];
  /** A formula's HTML with its source as written (`data-md-atom`, delimiters included: copymd.js copies a
   *  formula touched by a selection as this). On KaTeX's `<math>` (or the error or source span), so the
   *  cached HTML per TeX is shared by every spelling of it and the formula's outer markup stays KaTeX's. */
  function mathSource(html, raw) {
    const a = ` data-md-atom="${esc(String(raw || '').trim())}"`;
    return html.includes('<math') ? html.replace('<math', () => '<math' + a) : html.replace(/<span class="(?:katex-error|math-src)"/, m => m + a);
  }

  /** A table cell with more characters than this has a minimum width (`.w`, shared.css). */
  const TABLE_LONG_CELL = 16;
  /** marked's table → the same table in its box (`.md-tbl` > `.md-tbl-box`, shared.css), which lays
   *  it out inside the message's width, widens into the margins beside the message only when its
   *  narrowest layout does not fit, and scrolls sideways past that: a table never widens the
   *  message or the page. Raw HTML is escaped, so every `<table>` in marked's output is a Markdown table. */
  const boxTables = html => html.replace(/<table>/g, '<div class="md-tbl"><div class="md-tbl-box"><table>').replace(/<\/table>/g, '</table></div></div>');

  let mdReady = false;
  function setupMarked() {
    if (mdReady || !root.marked) return;
    mdReady = true;
    const M = root.marked;
    M.use({
      gfm: true,
      breaks: false,
      extensions: [...mathExtensions, herdrExtension],
      tokenizer: {
        // Emphasis (`*`, `_`) sees the math ahead masked; false: marked's own, unchanged.
        emStrong(src, masked, prevChar) {
          if ((src[0] !== '*' && src[0] !== '_') || !/\$|\\[([]/.test(src)) return false;
          return M.Tokenizer.prototype.emStrong.call(this, src, maskMath(src, masked), prevChar);
        },
      },
      renderer: {
        html(t) { return esc(t.text || t.raw || ''); },
        link(t) {
          // No Herdr address's link inside another link.
          const was = herdrOn;
          herdrOn = false;
          let inner;
          try { inner = this.parser.parseInline(t.tokens); } finally { herdrOn = was; }
          const target = linkTarget(t.href);
          return target ? linkHtml(target, inner) : inner;
        },
        // A code span that is one Herdr address and nothing else: the address's link around the code.
        codespan(t) {
          const code = `<code>${esc(t.text)}</code>`;
          return herdrOn && HERDR_WHOLE.test(t.text) ? herdrLinkHtml(t.text, code) : code;
        },
        // A Markdown image. Remote: never fetched by the page (privacy, and the page's CSP
        // allows no remote image): a link chip "Image: <host>", opened only on a click. Local:
        // a placeholder that answerBlocks turns into a thumbnail (it depends on the conversation
        // and on the read's answer, so it is not cached).
        image(t) {
          const href = String(t.href || '').trim();
          const alt = t.text || '';
          if (/^https?:/i.test(href)) {
            let hostName = '';
            try { hostName = new URL(href).host; } catch (e) { /* as written */ }
            return `<a href="${esc(href)}" class="lk lk-web chipx mdimg-r" data-link="${esc(href)}" data-kind="web" title="${esc((alt ? alt + ' · ' : '') + href)}" data-md-atom="${esc(t.raw || '')}">Image: ${esc(hostName || href)}</a>`;
          }
          const target = linkTarget(href);
          if (target && target.kind === 'local') return `<span class="mdimg" data-p="${encodeURIComponent(target.path)}" data-u="${encodeURIComponent(target.url)}" data-alt="${encodeURIComponent(alt)}" data-r="${encodeURIComponent(t.raw || '')}"></span>`;
          return esc(alt || href);
        },
        // A cell: one with long text (`.w`) does not wrap narrower than a few words (shared.css), so
        // many such columns take the margins, then scroll, instead of shrinking to a letter each.
        // Short cells keep their own width. `data-md`: the cell's source (marked gives it with `\|`
        // unescaped: escaped again), which copymd.js copies for a cell a selection touches.
        tablecell(t) {
          const tag = t.header ? 'th' : 'td';
          const cls = String(t.text || '').length > TABLE_LONG_CELL ? ' class="w"' : '';
          return `<${tag}${cls}${t.align ? ` align="${esc(t.align)}"` : ''} data-md="${esc(String(t.text || '').replace(/\|/g, '\\|'))}">${this.parser.parseInline(t.tokens)}</${tag}>\n`;
        },
        code(t) {
          const lang = (t.lang || '').split(/\s/)[0];
          // A finished `mermaid` fence: a diagram (chat.js draws it, loading
          // Mermaid only then; a block that does not parse shows its source
          // as a code block). Still being written (no closing fence): code.
          if (lang.toLowerCase() === 'mermaid' && /^\s*(`{3,}|~{3,})[^\n]*\n[\s\S]*\n\s*\1\s*$/.test(t.raw || '')) return mermaidHtml(t.text);
          const highlighted = root.YahuiCode?.highlight(t.text, lang.toLowerCase());
          return `<div class="cb"><pre><code${lang ? ` data-lang="${esc(lang)}"` : ''}>${highlighted ?? esc(t.text)}</code></pre>` +
            `<button class="cb-copy cpy" type="button" data-copy-code title="Copy code" aria-label="Copy code"><i aria-hidden="true"></i></button></div>`;
        },
      },
    });
  }

  /** Markdown copied from the page (copymd.js) as clean HTML for the clipboard's `text/html`: no page
   *  classes, buttons or data attributes; raw HTML escaped; links only of the kinds the page links (web,
   *  local); images as links to them, never loaded; math as KaTeX's MathML (its TeX in an annotation). */
  let copyMarked = null;
  function copyHtml(md) {
    const M = root.marked;
    if (!M || !M.Marked) return `<pre>${esc(md)}</pre>`;
    if (!copyMarked) {
      const math = (tex, display, raw) => {
        if (!root.katex) return `<code>${esc(raw)}</code>`;
        try { return root.katex.renderToString(tex, { displayMode: display, throwOnError: false, output: 'mathml' }); } catch (e) { return `<code>${esc(raw)}</code>`; }
      };
      copyMarked = new M.Marked({ gfm: true, breaks: false });
      copyMarked.use({
        extensions: [
          Object.assign({}, mathExtensions[0], { renderer(t) { return math(t.text, true, t.raw) + '\n'; } }),
          Object.assign({}, mathExtensions[1], { renderer(t) { return math(t.text, t.display, t.raw); } }),
        ],
        tokenizer: {
          emStrong(src, masked, prevChar) {
            if ((src[0] !== '*' && src[0] !== '_') || !/\$|\\[([]/.test(src)) return false;
            return M.Tokenizer.prototype.emStrong.call(this, src, maskMath(src, masked), prevChar);
          },
        },
        renderer: {
          html(t) { return esc(t.text || t.raw || ''); },
          link(t) {
            const inner = this.parser.parseInline(t.tokens);
            const target = linkTarget(t.href);
            return target ? `<a href="${esc(target.url)}">${inner}</a>` : inner;
          },
          image(t) {
            const target = linkTarget(t.href);
            return target ? `<a href="${esc(target.url)}">${esc(t.text || t.href)}</a>` : esc(t.text || t.href || '');
          },
        },
      });
    }
    try { return copyMarked.parse(md); } catch (e) { return `<pre>${esc(md)}</pre>`; }
  }

  /** Markdown text → [{raw, md, html}] top-level blocks, with a per-raw cache. `md`: the block's source with
   *  the link definitions its reference links use (they are blocks of their own), so it reads alone.
   *  `opt.herdr`: a user's or an agent's message, its Herdr addresses linked. */
  function mdBlocks(text, cache, opt) {
    const herdr = !!(opt && opt.herdr);
    const was = herdrOn;
    herdrOn = herdr;
    try { return mdBlocksNow(text, cache, herdr); } finally { herdrOn = was; }
  }
  function mdBlocksNow(text, cache, herdr) {
    setupMarked();
    if (!root.marked) return [{ raw: text, html: `<p>${herdr ? herdrText(text) : esc(text)}</p>` }];
    let tokens;
    try { tokens = root.marked.lexer(text); } catch (e) { return [{ raw: text, html: `<p>${esc(text)}</p>` }]; }
    const out = [];
    const defs = tokens.links ? Object.entries(tokens.links) : [];
    for (const tok of tokens) {
      if (tok.type === 'space') continue;
      const raw = tok.raw;
      let md = raw;
      if (defs.length && tok.type !== 'def') {
        const low = raw.toLowerCase();
        const used = defs.filter(([label]) => low.includes('[' + label.toLowerCase() + ']'));
        if (used.length) md = raw.replace(/\s+$/, '') + '\n\n' + used.map(([label, d]) => `[${label}]: ${d.href}${d.title ? ` "${d.title}"` : ''}`).join('\n');
      }
      // A message's block (its addresses linked) is cached apart from the same text elsewhere.
      const key = herdr ? '\u0001h' + raw : raw;
      let html = cache && cache.get(key);
      if (html == null) {
        try {
          const one = [tok];
          one.links = tokens.links;
          html = boxTables(root.marked.parser(one));
        } catch (e) { html = `<p>${esc(raw)}</p>`; }
        if (cache) { cache.set(key, html); if (cache.size > 4000) cache.delete(cache.keys().next().value); }
      }
      out.push({ raw, md, html });
    }
    return out;
  }

  // ------------------------------------------------------------------
  // Bodies (P0-14): inline text, or a reference loaded on demand.

  /** The text of a body when it is inline or already loaded; else null. */
  function bodyText(body, ctx) {
    if (!body) return null;
    if (body.text != null) return body.text;
    const c = body.content && ctx.content(body.content);
    return c && c.whole ? c.text : null;
  }

  function tierOf(size) {
    return size <= TIER_WHOLE ? 'whole' : size <= TIER_HEADTAIL ? 'headtail' : size <= TIER_VIEWER ? 'viewer' : 'too_large';
  }
  function isBinaryMime(m) { return m && !/^text\/|json|xml|javascript|yaml|toml|x-sh/.test(m); }

  /** Numbered or plain lines, with the head/tail elision and Show 500 more. */
  function linesHtml(text, opt) {
    const lines = text.replace(/\n$/, '').split('\n');
    const total = opt.totalLines || lines.length;
    const shown = opt.shown || 0; // extra lines shown in the middle ("Show 500 more")
    const numbered = !!opt.numbered;
    const start = opt.startLine || 1;
    const fmt = (l, i) => numbered ? `<span>${fmtNum(start + i)}</span><span>${esc(l)}</span>` : esc(l);
    const wrap = h => numbered ? `<div class="lp">${h}</div>` : `<pre>${h}</pre>`;
    const sep = numbered ? '' : '\n';
    if (lines.length <= 200 && !opt.partial) return wrap(lines.map(fmt).join(sep));
    const head = Math.min(lines.length, 15 + shown), tailN = opt.partial ? 0 : 5;
    const hidden = total - head - (opt.partial ? 0 : tailN);
    let h = wrap(lines.slice(0, head).map(fmt).join(sep));
    if (hidden > 0) {
      h += `<div class="elide">${fmtNum(hidden)} lines hidden<span class="sp"></span>` +
        (opt.canMore && head < 5000 ? `<a class="lnk" data-act="more" data-target="${esc(opt.key)}">Show 500 more</a>` : '') +
        (opt.viewer ? `<a class="lnk" data-act="viewer" data-target="${esc(opt.key)}">Open in viewer</a>` : '') + `</div>`;
    }
    if (!opt.partial && tailN) {
      const tail = lines.slice(lines.length - tailN);
      h += wrap(tail.map((l, i) => fmt(l, total - tailN + i)).join(sep));
    }
    return h;
  }

  /** A body section: label, actions, then the content in its tier's shape. */
  function bodySection(label, body, ctx, key, opt) {
    opt = opt || {};
    if (!body) return '';
    const trunc = body.truncated ? `<div class="more">truncated by ${esc(body.truncated.by || 'the agent')}${body.truncated.limit ? ' at ' + esc(body.truncated.limit) : ''}</div>` : '';
    if (body.text != null) {
      const t = body.text;
      return `<div class="sec"><div class="lab">${esc(label)}<span class="sp"></span><button class="cpy" type="button" data-act="copy-body" data-target="${esc(key)}" title="Copy" aria-label="Copy"><i aria-hidden="true"></i></button></div>` +
        (opt.json ? `<pre>${jsonHtml(t)}</pre>` : linesHtml(t, { key, canMore: true, shown: ctx.ui.more(key), numbered: opt.numbered, startLine: opt.startLine })) + trunc + `</div>`;
    }
    const ref = body.content;
    const size = ref.size;
    const tier = tierOf(size);
    const mime = ref.mime || null;
    const st = ctx.content(ref);
    const sizeText = (st && st.lines != null ? fmtNum(st.lines) + ' lines · ' : '') + fmtBytes(size);
    if (tier === 'too_large' || isBinaryMime(mime)) {
      return `<div class="big"><div class="ph2"><span class="ki k-other"></span><span><b class="nm">${esc(label)}</b><br>${esc(mime || 'Content')} · ${fmtBytes(size)} · ${tier === 'too_large' ? 'too large to show here' : 'no preview'}</span></div></div>`;
    }
    if (st && st.error) {
      if (st.gone) return `<div class="big"><div class="ph2"><span class="ki g-cloud-off"></span><span>No longer available</span></div></div>`;
      return `<div class="big"><div class="ph2"><span class="ki g-warn"></span><span>Couldn't load the rest · ${esc(st.error)}</span><span class="sp"></span><a class="lnk" data-act="retry-content" data-target="${esc(key)}">Retry</a></div></div>`;
    }
    const head = `<div class="hd"><b>${esc(label)}</b><span>${sizeText}</span><span class="sp"></span>` +
      (tier === 'viewer' ? `<a class="lnk" data-act="viewer" data-target="${esc(key)}">Open in viewer</a>` : (st && st.whole ? `<button class="cpy" type="button" data-act="copy-body" data-target="${esc(key)}" title="Copy" aria-label="Copy"><i aria-hidden="true"></i></button>` : '')) + `</div>`;
    if (!st || st.loading && !st.text) {
      ctx.request(ref, key, tier);
      const pv = body.preview ? `<pre class="pv">${esc(body.preview)}</pre>` : '';
      return `<div class="big">${head}<div class="bd" aria-busy="true">${pv}<div class="skel" style="width:80%"></div><div class="skel" style="width:62%"></div><div class="skel" style="width:70%"></div></div></div>`;
    }
    let inner;
    if (st.whole) inner = linesHtml(st.text, { key, canMore: true, shown: ctx.ui.more(key), numbered: true, viewer: false, startLine: opt.startLine });
    else {
      // Head and tail of a large body (viewer tier): the middle is elided.
      const headL = st.head.replace(/\n[^\n]*$/, '').split('\n').slice(0, 15);
      const tailL = st.tail.replace(/^[^\n]*\n/, '').replace(/\n$/, '').split('\n').slice(-5);
      inner = `<pre>${headL.map(esc).join('\n')}</pre><div class="elide">Middle not loaded · ${fmtBytes(size - st.head.length - st.tail.length)}<span class="sp"></span><a class="lnk" data-act="viewer" data-target="${esc(key)}">Open in viewer</a></div><pre>${tailL.map(esc).join('\n')}</pre>`;
    }
    return `<div class="big">${head}<div class="bd">${inner}</div>${trunc}</div>`;
  }

  function jsonHtml(text) {
    let v;
    try { v = JSON.parse(text); } catch (e) { return esc(text); }
    const lines = JSON.stringify(v, null, 2).split('\n');
    const shown = lines.slice(0, 40).map(l => esc(l)
      .replace(/^(\s*)(&quot;.*?&quot;)(:)/, '$1<span class="k">$2</span>$3')
      .replace(/(: |^\s*)(&quot;.*&quot;)(,?)$/, '$1<span class="s">$2</span>$3')
      .replace(/(: |^\s*)(-?\d+(\.\d+)?|true|false|null)(,?)$/, '$1<span class="num">$2</span>$4')).join('\n');
    return shown + (lines.length > 40 ? `\n… ${fmtNum(lines.length - 40)} more lines · ${fmtBytes(text.length)}` : '');
  }

  // ------------------------------------------------------------------
  // Tool rows (Work fold level 2) and details (level 3).

  const KINDS = new Set(['read', 'edit', 'delete', 'move', 'search', 'execute', 'fetch', 'think', 'agent', 'plan', 'mcp', 'other']);

  function domainHtml(url) {
    const m = /^(https?:\/\/)?([^/?#]+)(.*)$/.exec(url || '');
    if (!m) return esc(url);
    return `<b>${esc(m[2])}</b>${esc(m[3])}`;
  }

  /** A request's ending (`decision.outcome`) in words. */
  const OUTCOME_WORDS = { allowed: 'Allowed', denied: 'Denied', answered: 'Answered', skipped: 'Skipped', declined: 'Declined', cancelled: 'Cancelled', replaced: 'Replaced', timed_out: 'Timed out', auto_selected: 'Chosen automatically', answered_with_message: 'Answered with a message', completed: 'Completed', expired: 'Expired' };
  /**
   * How a question call ended where no answer says it (`decision`: timed out, chosen at the timeout, skipped,
   * cancelled), in a request's ending words; `withLabel`: with what was taken at the timeout. Null otherwise.
   */
  function questionEnding(decision, withLabel = true) {
    const o = decision && decision.outcome;
    if (!['timed_out', 'auto_selected', 'skipped', 'cancelled'].includes(o)) return null;
    return o === 'auto_selected' && withLabel && decision.label ? `${OUTCOME_WORDS[o]} · ${decision.label}` : OUTCOME_WORDS[o];
  }

  /** The row's argument (most useful one) and the result facts. */
  function toolFacts(t, ctx) {
    const d = t.display || {};
    const cwd = ctx.cwd;
    let arg = '', argHtml = null, end = '', name = t.name;
    switch (d.type) {
      case 'shell': arg = firstLine(d.command); break;
      case 'read': {
        arg = rel(d.path, cwd);
        if (d.media === 'directory' && d.entries != null) end = `Listed ${fmtNum(d.entries)} entries`;
        else if (d.start_line && d.end_line && d.total_lines) end = `${fmtNum(d.start_line)}–${fmtNum(d.end_line)} / ${fmtNum(d.total_lines)}`;
        else if (d.total_lines) end = `${fmtNum(d.total_lines)} lines`;
        break;
      }
      case 'diff': {
        const f = (d.files || [])[0];
        if (f) {
          arg = f.op === 'move' && f.move_to ? `${rel(f.path, cwd)} → ${rel(f.move_to, cwd)}` : rel(f.path, cwd);
          if (f.op === 'delete') end = `<span class="yx-del">−${f.removed || 0}</span>`;
          else if (f.added != null || f.removed != null) end = `<span><span class="yx-add">+${f.added || 0}</span> <span class="yx-del">−${f.removed || 0}</span></span>`;
          if ((d.files || []).length > 1) arg += ` +${d.files.length - 1}`;
        }
        break;
      }
      case 'search': {
        argHtml = (d.pattern ? `"${esc(d.pattern)}"` : '') + (d.root ? ` in ${esc(rel(d.root, cwd))}` : '') + (d.mode === 'count' ? ' · count' : '');
        if (d.truncated) end = 'truncated';
        else if (d.mode === 'files' && d.files != null) end = d.files === 0 ? '' : `${fmtNum(d.files)} files`;
        else if (d.matches != null) end = d.matches === 0 ? '' : `${fmtNum(d.matches)} matches` + (d.files ? ` in ${fmtNum(d.files)} files` : '');
        if (t.state === 'succeeded' && (d.matches === 0 || (d.mode === 'files' && d.files === 0))) end = '<span class="w">No matches</span>';
        break;
      }
      case 'web': {
        if (d.op === 'search') { argHtml = `"${esc(d.query || '')}"`; if (d.results && d.results.length) end = `${d.results.length} results`; }
        else { argHtml = domainHtml(d.url); end = [d.status_code, d.bytes != null ? fmtBytes(d.bytes) : null].filter(x => x != null).join(' · '); }
        break;
      }
      case 'todo': {
        const e = d.entries || [];
        const s = P.planSummary({ entries: e });
        arg = '';
        end = s.now ? `${s.nowIdx + 1} of ${s.total}` : `${s.done} of ${s.total} done`;
        break;
      }
      case 'task': arg = d.description || t.summary || ''; if (d.background) end = 'running ↗'; break;
      case 'mcp': name = null; arg = d.resource_uri || t.summary || ''; break;
      // A skill the agent loaded: its name after the tool's.
      case 'skill': arg = d.name || t.summary || ''; break;
      // A plan the user edited before approving it says so (`edited_by_user`).
      case 'plan': arg = d.path ? rel(d.path, cwd) : 'Plan'; if (d.edited_by_user) end = 'Edited by you'; break;
      case 'question': {
        // The question, and once recorded its answer (one question) or how many are answered.
        const qa = questionAnswers(d);
        arg = t.summary || (qa[0] && qa[0].q) || '';
        const answered = qa.filter(x => x.a);
        // How the call ended, where the record tells it: in the place of its answer; one that got no answer (all
        // but chosen at the timeout) quiet, as nothing came from the user.
        const ending = questionEnding(t.decision);
        const none = ending && t.decision.outcome !== 'auto_selected' ? ' none' : '';
        if (ending) end = `<span class="qa-end${none}" title="${esc(ending)}">${esc(ending)}</span>`;
        else if (answered.length) end = qa.length === 1 ? `<span class="qa-end" title="${esc(answerWords(answered[0].a))}">${esc(answerWords(answered[0].a))}</span>` : `${answered.length} of ${qa.length} answered`;
        break;
      }
      default: arg = t.summary || t.title || '';
    }
    if (!arg && !argHtml) arg = t.summary || t.title || '';
    return { arg, argHtml, end, name };
  }

  /**
   * A question tool's questions, each with its recorded answer (`display.question.answers`) or
   * null: an answer goes with the question its `question_id` names, else the one whose text it
   * repeats (`question`), else, keyed by neither, the question at its place. Answers no question
   * takes follow, under the text they carry.
   */
  function questionAnswers(d) {
    const qs = d.questions || [], ans = d.answers || [];
    const used = new Set();
    const take = k => { if (k >= 0) used.add(k); return k >= 0 ? ans[k] : null; };
    const out = qs.map((q, i) => {
      let k = ans.findIndex((a, j) => !used.has(j) && a.question_id != null && a.question_id === q.id);
      if (k < 0) k = ans.findIndex((a, j) => !used.has(j) && a.question_id == null && a.question != null && a.question === q.text);
      if (k < 0 && ans[i] && !used.has(i) && ans[i].question_id == null && ans[i].question == null) k = i;
      return { q: q.text || q.header || '', a: take(k) };
    });
    ans.forEach((a, j) => { if (!used.has(j)) out.push({ q: a.question || '', a }); });
    return out;
  }
  /** A recorded answer in words: the chosen labels and free text; a secret one is never shown. */
  function answerWords(a) { return a.secret ? 'Hidden' : (a.answers || []).join(', '); }

  /** A question tool opened: each question and, under it, what was chosen. */
  function questionDetail(t, ctx) {
    const qa = questionAnswers(t.display);
    // A question without an answer says how the call ended; one answered at the timeout says so under its answer.
    const ending = questionEnding(t.decision), taken = questionEnding(t.decision, false);
    const none = `<li class="qa-none">${esc(ending || 'No answer recorded')}</li>`;
    const secs = qa.map(x => {
      const a = x.a;
      const given = a && !a.secret ? (a.answers || []).map(s => `<li>${esc(s)}</li>`).join('') : '';
      const words = !a ? none
        : a.secret ? `<li class="qa-none">Hidden</li>`
        : given ? given + (taken ? `<li class="qa-none">${esc(taken)}</li>` : '') : none;
      return `<div class="sec qa"><div class="qa-q">${esc(x.q)}</div><ul class="qa-a">${words}</ul></div>`;
    }).join('');
    // Nothing recorded yet: what the call returned, as it is.
    const out = !qa.some(x => x.a) && t.output ? bodySection('Output', t.output, ctx, t.id + ':out') : '';
    return `<div class="gb">${secs}${out}</div>`;
  }

  /** A plan document (`display.plan`): its Markdown, loaded when it is a reference. */
  function planDetail(t, ctx) {
    const d = t.display, body = d.body;
    const text = body ? bodyText(body, ctx) : null;
    if (text == null) return body ? `<div class="gb">${bodySection('Plan', body, ctx, t.id + ':plan')}</div>` : '';
    return `<div class="gb"><div class="sec"><div class="lab">Plan<span class="sp"></span><button class="cpy" type="button" data-act="copy" data-text="${esc(text)}" title="Copy" aria-label="Copy"><i aria-hidden="true"></i></button></div>` +
      `<div class="plan-md">${mdBlocks(text, ctx.md).map(b => b.html).join('')}</div></div></div>`;
  }

  function stateEnd(t, facts) {
    const dur = t.duration_ms != null ? P.fmtDur(t.duration_ms) : null;
    const d = t.display || {};
    const join = (...xs) => xs.filter(Boolean).join(' · ');
    switch (t.state) {
      case 'preparing': return { cls: 'warn', w: 'Preparing…', rest: '' };
      case 'running': return { cls: '', w: d.type === 'search' ? 'Searching…' : d.type === 'web' ? (d.op === 'search' ? 'Searching…' : 'Fetching…') : 'Running', rest: '', since: t.started_at };
      case 'failed': {
        const exit = d.type === 'shell' && d.exit_code != null ? 'exit ' + d.exit_code : null;
        return { cls: 'bad', w: 'Failed', rest: join(exit || (t.error ? firstLine(t.error).slice(0, 80) : null), dur) };
      }
      case 'rejected': return { cls: 'warn', w: 'Rejected by you', rest: '' };
      case 'interrupted': return { cls: 'mute', w: 'Interrupted', rest: '' };
      case 'cancelled': return { cls: 'mute', w: 'Cancelled', rest: dur || '' };
      case 'unknown': return { cls: 'warn', w: 'Result unknown', rest: '' };
      case 'succeeded': {
        if (t.output_cleared) return { cls: 'mute', w: 'Output cleared', rest: '' };
        // A command that succeeded: a check mark, not "exit 0" (an exit code
        // is news only when it is not 0).
        if (d.type === 'shell') return { cls: '', w: '', rest: `<span class="okc" aria-label="Succeeded">✓</span> ${esc(join(d.exit_code ? 'exit ' + d.exit_code : null, dur) || '')}`, html: true };
        return { cls: '', w: '', rest: facts.end ? null : (dur || '') };
      }
      default: return { cls: 'mute', w: t.state, rest: '' }; // an agent word, kept as given
    }
  }

  // ------------------------------------------------------------------
  // Sub-agents. A launch row, a task notice or a message from a sub-agent
  // opens the sub-agent's own transcript (its child conversation, read-only)
  // when the source found one; without one only what the parent recorded is
  // shown (state, result), nothing more is promised.

  function taskById(ctx, id, launchedBy) {
    const tasks = (ctx.live && ctx.live.tasks) || [];
    return tasks.find(x => (id && x.id === id) || (launchedBy && x.launched_by === launchedBy)) || null;
  }
  function openChildLink(task, title) {
    if (!task || !task.child_conversation) return '';
    return `<a class="lnk sa-open" data-act="open-child" data-target="${esc(task.child_conversation)}" data-title="${esc(title || task.title || 'Subagent')}" title="Open the subagent's transcript (read-only)">Open</a>`;
  }
  /** One task notice's line. `fold` ({key, n, open}): the row stands for n notices of the task in a row; the line
   *  ends with their number and the row's disclosure (`ev` on the row's key). `earlier`: one of those notices drawn
   *  under the latest, without the Open link the latest carries. */
  function taskNoticeLine(it, ctx, fold, earlier) {
    const ok = it.state === 'completed', bad = it.state === 'failed';
    const s = it.summary ? bodyText(it.summary, ctx) : null;
    const task = taskById(ctx, it.task_id, it.launched_by);
    // "<title> finished" and the like; any other state (a sub-agent's interim report, waiting on background
    // work it started; a state unknown; an end with no outcome recorded, "Result unknown") is said after the
    // title in the task's words.
    const verb = { completed: 'finished', failed: 'failed', stopped: 'stopped', interrupted: 'interrupted', running: 'started', pending: 'started' }[it.state] || '';
    const said = verb ? '' : P.taskWord(it);
    const title = it.title || (task && task.title) || (task && task.kind === 'subagent' ? 'Subagent' : 'Background task');
    const link = earlier ? '' : openChildLink(task, title);
    const more = fold ? ` <a class="lnk nt-more" data-act="ev" data-target="${esc(fold.key)}" role="button" tabindex="0" aria-expanded="${fold.open}" aria-label="${fold.n} notices"><span class="yx-badge">${fold.n}</span>${dis(fold.open)}</a>` : '';
    // Its circle draws the symbol (chat.css: ✓ ✕ ■ ▸ – as masks, centred): ▸ while not finished, – for ended.
    const mark = `<span class="st-ic ${!P.taskDone(it) ? 'st-int st-run' : ok ? 'st-ok' : bad ? 'st-fail' : it.state === 'ended' ? 'st-int st-end' : 'st-int'}" aria-hidden="true"></span>`;
    return `<div class="nl" role="note"><span class="ic">${mark}</span><span class="tx"><b>${esc(verb ? title + ' ' + verb : title)}</b> <span>${said ? '· ' + esc(said) + ' ' : ''}${s ? '· ' + esc(firstLine(s)) : ''}${it.duration_ms != null ? ' · ' + P.fmtDur(it.duration_ms) : ''}${link ? ' ' + link : ''}${more}</span></span><span class="t">${esc(fmtTime(it.created_at))}</span></div>`;
  }
  /** The row's state from the task once its launch call has returned (a sub-agent that runs on after it): live
   *  (the spinner) only while the task runs (03.03 §7.1), its state in words (projection.js taskWord). A finished
   *  task with no `duration_ms` says no time. `ended` (over, no outcome recorded) is drawn as a call whose result is
   *  unknown: "Result unknown" in the warn tone, then how long it ran. */
  function taskStateEnd(task) {
    const w = P.taskWord(task), dur = task.duration_ms != null ? P.fmtDur(task.duration_ms) : '';
    switch (P.taskGroup(task)) {
      case 'running': return task.state === 'waiting' ? { state: 'running', cls: 'warn', w, rest: '' } : { state: 'running', cls: '', w, rest: '', since: task.started_at };
      // The call has returned and the task does not run: an ended row, its words say what it waits on.
      case 'waiting': return { state: 'succeeded', cls: '', w, rest: '' };
      default:
        if (task.state === 'completed') return { state: 'succeeded', cls: '', w: '', rest: dur };
        if (task.state === 'failed') return { state: 'failed', cls: 'bad', w, rest: dur };
        if (task.state === 'ended') return { state: 'unknown', cls: 'warn', w, rest: dur };
        return { state: 'interrupted', cls: 'mute', w, rest: '' };
    }
  }

  // A message between agents (a sub-agent's progress or result, a message
  // to a sub-agent): one row ("Message /root/a → /root", its type, the
  // payload's first line) that opens to the header fields and the payload,
  // drawn as Markdown or, when it is JSON, as formatted JSON. A payload the
  // agent recorded encrypted is said, never guessed.
  const PEER_TYPES = { MESSAGE: 'message', NEW_TASK: 'new task', FINAL_ANSWER: 'final answer', CHANNEL_POST: 'channel post' };
  function peerType(t) { return t ? (PEER_TYPES[t] || t.toLowerCase().replace(/_/g, ' ')) : ''; }
  function peerRow(it, ctx) {
    const open = ctx.ui.isOpen('peer:' + it.id);
    const text = it.body ? bodyText(it.body, ctx) : null;
    const word = { held: 'held', released: 'released', delivered: '', expired: 'expired' }[it.state] || '';
    const route = [it.from, it.to].filter(Boolean).join(' → ');
    const first = text != null ? firstLine(text.trim()) : it.encrypted ? 'encrypted' : '';
    const task = it.task_id ? taskById(ctx, it.task_id) : null;
    const type = peerType(it.message_type);
    const end = [word, type].filter(Boolean).map(w => `<span class="w">${esc(w)}</span>`).join(' ');
    const link = openChildLink(task, (task && task.title) || it.from);
    const h = `<div class="wk-r ok pm${open ? ' open' : ''}" data-act="peer" data-target="${esc(it.id)}" role="button" tabindex="0" aria-expanded="${open}">` +
      `<span class="lead">${dis(open)}</span><span class="ki k-agent"></span><span class="n">Message</span>` +
      `<code>${esc(route)}${first ? ' · ' + esc(first) : ''}</code><span class="end">${end}${link ? `<span>${link}</span>` : ''}</span></div>`;
    if (!open) return h;
    if (it.head) return h + `<div class="wk-d"><div class="gb">${headWait(it, ctx)}</div></div>`;
    const fields = [['Type', it.message_type], ['From', it.from], ['To', it.to]].filter(f => f[1])
      .map(f => `<span class="pm-f"><span class="pm-k">${f[0]}</span> ${esc(f[1])}</span>`).join('');
    let payload;
    if (it.body && text == null) payload = bodySection('Payload', it.body, ctx, it.id + ':body');
    else if (text != null && text.trim()) {
      let json = null;
      try { const v = JSON.parse(text); if (v && typeof v === 'object') json = v; } catch (e) { /* not JSON */ }
      payload = `<div class="sec"><div class="lab">Payload<span class="sp"></span><button class="cpy" type="button" data-act="copy-body" data-target="${esc(it.id + ':body')}" title="Copy" aria-label="Copy"><i aria-hidden="true"></i></button></div>` +
        (json ? `<pre>${jsonHtml(text)}</pre>` : `<div class="pm-md">${mdBlocks(text, ctx.md).map(b => b.html).join('')}</div>`) + `</div>`;
    } else payload = `<div class="sec"><div class="more">${it.encrypted ? `The payload is encrypted in ${esc(ctx.agentName || 'the agent')}'s record · not shown` : 'No payload'}</div></div>`;
    return h + `<div class="wk-d"><div class="gb">${fields ? `<div class="sec pm-h">${fields}</div>` : ''}${payload}</div></div>`;
  }

  /** A message to a sub-agent sent by a tool (its input names the message): the message drawn like a payload. */
  function agentMessageInput(t, ctx) {
    if (t.tool_kind !== 'agent' || !t.input || t.input.text == null) return null;
    let v;
    try { v = JSON.parse(t.input.text); } catch (e) { return null; }
    if (!v || typeof v !== 'object') return null;
    const msg = ['message', 'prompt', 'input'].map(k => v[k]).find(x => typeof x === 'string' && x.trim());
    if (!msg) return null;
    const to = ['target', 'task_name', 'agent_id', 'id'].map(k => v[k]).find(x => typeof x === 'string');
    const targets = Array.isArray(v.targets) ? v.targets.filter(x => typeof x === 'string').join(', ') : '';
    const fields = [['To', to || targets], ['Type', v.agent_type]].filter(f => f[1]).map(f => `<span class="pm-f"><span class="pm-k">${f[0]}</span> ${esc(f[1])}</span>`).join('');
    return (fields ? `<div class="sec pm-h">${fields}</div>` : '') +
      `<div class="sec"><div class="lab">Message<span class="sp"></span><button class="cpy" type="button" data-act="copy" data-text="${esc(msg)}" title="Copy" aria-label="Copy"><i aria-hidden="true"></i></button></div><div class="pm-md">${mdBlocks(msg, ctx.md).map(b => b.html).join('')}</div></div>`;
  }

  function toolRow(t, ctx, open) {
    const kind = KINDS.has(t.tool_kind) ? t.tool_kind : 'other';
    const f = toolFacts(t, ctx);
    let e = stateEnd(t, f);
    // The task the call launched (a sub-agent, a background command).
    const task = ctx.task ? ctx.task(t.id) : null;
    // A launch that returned at once (the sub-agent or command runs on): the task's state is the row's.
    const te = task && t.state === 'succeeded' ? taskStateEnd(task) : null;
    if (te) e = te;
    const state = te ? te.state : t.state;
    // A pending request about this call (tool-kinds: "Needs approval", amber ?).
    const asking = (t.state === 'running' || t.state === 'preparing') && root.YahuiChatRequests ? root.YahuiChatRequests.asking(ctx.live && ctx.live.requests, t.id) : null;
    if (asking) e = { cls: 'warn', w: asking, rest: '' };
    // Status marks (tool-kinds, "Status vocabulary"): amber ? while a request waits, a dashed ring while
    // the arguments stream in (preparing), the spinner while running; ended rows carry the disclosure.
    const lead = asking ? '<span class="st-ic st-ask" aria-hidden="true">?</span>' : state === 'preparing' ? '<span class="spin prep" aria-hidden="true"></span>' : state === 'running' ? '<span class="spin" aria-hidden="true"></span>' : dis(open);
    const cls = { succeeded: 'ok', failed: 'fail', rejected: 'rej', running: 'run', preparing: 'p', interrupted: 'int', cancelled: 'cl', unknown: 'u' }[state] || 'ok';
    const nameHtml = t.display && t.display.type === 'mcp'
      ? `<span class="srv"><span class="ki k-mcp"></span>${esc(t.display.server)}</span> ${esc(t.display.tool)}`
      : esc(f.name || t.name);
    let endHtml = '';
    if (e.w) endHtml += `<span class="w">${esc(e.w)}</span>`;
    if (e.since) endHtml += `<span data-elapsed="${esc(e.since)}" data-fmt="clock"></span>`;
    if (e.html) endHtml += `<span>${e.rest}</span>`;
    else {
      const facts = [f.end, e.rest].filter(Boolean);
      if (facts.length) endHtml += `<span>${facts.join(' · ')}</span>`;
    }
    if (task && task.child_conversation) endHtml += `<span>${openChildLink(task, (t.display && t.display.description) || task.title)}</span>`;
    const tip = [t.name, t.error ? firstLine(t.error) : null, t.state === 'unknown' ? "the record doesn't say how this call ended" : te && te.state === 'unknown' ? "the record doesn't say how this task ended" : null,
      t.requester && t.requester.name ? 'from ' + t.requester.name : null].filter(Boolean).join(' · ');
    return `<div class="wk-r ${cls}${t.output_cleared ? ' dim' : ''}${open ? ' open' : ''}" data-act="tool" data-target="${esc(t.id)}" role="button" tabindex="0" aria-expanded="${open}" title="${esc(tip)}">` +
      `<span class="lead">${lead}</span><span class="ki k-${kind}"></span><span class="n">${nameHtml}</span>` +
      `<code>${f.argHtml != null ? f.argHtml : esc(f.arg)}</code><span class="end ${e.cls}">${endHtml}</span></div>`;
  }

  function diffHtml(f, ctx, key, base) {
    const cwd = ctx.cwd;
    const path = rel(f.path, cwd);
    const head = `<div class="yx-diff-head"><span class="file">${esc(path)}</span>` +
      (f.added != null ? `<span class="yx-add">+${f.added}</span>` : '') + (f.removed != null ? `<span class="yx-del">−${f.removed}</span>` : '') + `</div>`;
    if (f.op === 'delete') return `<div class="yx-diff">${head}<div class="note">Deleted · ${fmtNum(f.removed || 0)} lines</div></div>`;
    if (f.op === 'move') return '';
    const text = bodyText(f.diff, ctx);
    if (text == null) return `<div class="yx-diff">${head}</div>` + bodySection('diff', f.diff, ctx, key);
    // Line numbers only from a hunk header that gives them: a hunk without them (`@@` alone or with
    // its context, as Codex's apply_patch writes it, or an edit whose place in the file the record does
    // not give) and lines before any header are drawn without numbers, never counted from 0.
    let rows = '', o = null, n = null, count = 0, more = 0;
    const limit = (base || 40) + ctx.ui.more(key);
    const num = v => v == null ? '' : v;
    for (const line of text.split('\n')) {
      if (line.startsWith('---') || line.startsWith('+++') || line.startsWith('diff ') || line.startsWith('index ')) continue;
      if (!line && !rows) continue;
      if (count >= limit) { more++; continue; }
      const h = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@(.*)$/.exec(line);
      if (h) { o = +h[1]; n = +h[2]; rows += `<tr class="hunk"><td colspan="4">${esc(line)}</td></tr>`; count++; continue; }
      if (line.startsWith('@@')) {
        o = n = null;
        const at = line.replace(/^@@\s*/, '');
        if (at || rows) { rows += `<tr class="hunk"><td colspan="4">${esc(at || '⋯')}</td></tr>`; count++; }
        continue;
      }
      const c = line[0], body = esc(line.slice(1));
      if (c === '+') rows += `<tr class="add"><td class="n"></td><td class="n">${num(n)}</td><td class="s">+</td><td>${body}</td></tr>`;
      else if (c === '-') rows += `<tr class="del"><td class="n">${num(o)}</td><td class="n"></td><td class="s">−</td><td>${body}</td></tr>`;
      else if (c === ' ') rows += `<tr><td class="n">${num(o)}</td><td class="n">${num(n)}</td><td class="s"></td><td>${body}</td></tr>`;
      else continue;
      if (c !== '+' && o != null) o++;
      if (c !== '-' && n != null) n++;
      count++;
    }
    if (more) rows += `<tr class="more"><td colspan="4"><a class="lnk" data-act="more" data-target="${esc(key)}">Show ${fmtNum(more)} more lines</a></td></tr>`;
    const nf = f.op === 'add' ? `<tr class="hunk"><td colspan="4">New file</td></tr>` : '';
    return `<div class="yx-diff">${head}<table>${nf}${rows}</table></div>`;
  }

  function toolDetail(t, ctx) {
    const d = t.display || {};
    const parts = [];
    const key = t.id;
    // The result's images, after its text: inside the result's box where it has one, else a box of their own.
    let imgs = toolThumbs(t, ctx);
    const takeImgs = () => { const h = imgs; imgs = ''; return h; };
    const imgSec = () => imgs ? `<div class="sec">${takeImgs()}</div>` : '';
    switch (d.type) {
      case 'diff':
        (d.files || []).forEach((f, i) => parts.push(diffHtml(f, ctx, key + ':diff' + i)));
        break;
      case 'shell': {
        const out = t.output;
        // Succeeded: the check mark; failed (or any other non-zero code): the exit code.
        const exit = t.state === 'succeeded' && !d.exit_code ? '<span class="ok" aria-label="Succeeded">✓</span>'
          : d.exit_code != null ? `<span class="${t.state === 'failed' ? 'bad' : ''}">exit ${d.exit_code}</span>` : '';
        const since = t.state === 'running' && t.started_at ? `<span data-elapsed="${esc(t.started_at)}" data-fmt="clock"></span>` : '';
        let body = '';
        if (out && out.text != null) body = linesHtml(out.text, { key: key + ':out', canMore: true, shown: ctx.ui.more(key + ':out') });
        else if (out) body = bodySection('output', out, ctx, key + ':out');
        else if (t.state === 'running') body = '<pre class="pv"></pre>';
        if (out && out.text != null) {
          parts.push(`<div class="yx-tterm"><div class="yx-tterm-head"><span>Tool terminal</span><code>${esc(firstLine(d.command))}</code><span class="sp"></span>${since}${exit}<button class="cpy" type="button" data-act="copy" data-text="${esc(d.command)}" title="Copy command" aria-label="Copy command"><i aria-hidden="true"></i></button></div>${body}</div>`);
        } else {
          parts.push(`<div class="yx-tterm"><div class="yx-tterm-head"><span>Tool terminal</span><code>${esc(firstLine(d.command))}</code><span class="sp"></span>${since}${exit}<button class="cpy" type="button" data-act="copy" data-text="${esc(d.command)}" title="Copy command" aria-label="Copy command"><i aria-hidden="true"></i></button></div></div>` + body);
        }
        break;
      }
      case 'read': {
        const out = t.output;
        const label = `${esc(rel(d.path, ctx.cwd).split('/').pop())}` + (d.start_line && d.end_line ? ` · lines ${fmtNum(d.start_line)}–${fmtNum(d.end_line)}` + (d.total_lines ? ` of ${fmtNum(d.total_lines)}` : '') : '') + (ctx.machine ? ` · ${esc(ctx.machine)}` : '');
        parts.push(`<div class="gb"><div class="sec"><div class="lab">${label}<span class="sp"></span><button class="cpy" type="button" data-act="copy" data-text="${esc(d.path)}" title="Copy path" aria-label="Copy path"><i aria-hidden="true"></i></button></div>` +
          (out && out.text != null ? readLines(out.text, ctx, key) : '') + (out && out.text == null ? '' : takeImgs()) + `</div></div>` + (out && out.text == null ? bodySection('content', out, ctx, key + ':out') : ''));
        break;
      }
      case 'search': {
        const out = t.output;
        const lab = [d.pattern, d.mode].filter(Boolean).join(' · ');
        if (out && out.text != null) parts.push(`<div class="gb"><div class="sec"><div class="lab">${esc(lab)}<span class="sp"></span>${d.pattern ? `<button class="cpy" type="button" data-act="copy" data-text="${esc(d.pattern)}" title="Copy pattern" aria-label="Copy pattern"><i aria-hidden="true"></i></button>` : ''}</div>${searchHits(out.text, d)}</div></div>`);
        else if (out) parts.push(bodySection('results', out, ctx, key + ':out'));
        break;
      }
      case 'web': {
        if (d.op === 'search' && d.results && d.results.length) {
          parts.push(`<div class="gb"><div class="sec"><div class="lab">${esc(d.query || '')} · ${d.results.length} results<span class="sp"></span></div><div class="wr">` +
            d.results.map((r, i) => `<div class="r"><span class="cite">${i + 1}</span><span><b>${esc(r.title || r.url)}</b><small>${linkTarget(r.url) ? linkHtml(linkTarget(r.url), domainHtml(r.url.replace(/^https?:\/\//, ''))) : domainHtml(r.url)}</small></span></div>`).join('') + `</div></div></div>`);
        } else if (t.output) parts.push(`<div class="gb">${bodySection('Result', t.output, ctx, key + ':out')}</div>`);
        break;
      }
      case 'todo': {
        // The agent's note with its list (`explanation`), above the steps.
        parts.push(`<div class="gb"><div class="sec">${planNote(d.explanation)}${stepList(d.entries || [])}</div></div>`);
        break;
      }
      case 'question': parts.push(questionDetail(t, ctx)); break;
      case 'skill': {
        // The arguments it was given (`args`), then what the call returned.
        const secs = [];
        if (d.args) secs.push(`<div class="sec"><div class="lab">Arguments<span class="sp"></span><button class="cpy" type="button" data-act="copy" data-text="${esc(d.args)}" title="Copy" aria-label="Copy"><i aria-hidden="true"></i></button></div><pre>${esc(d.args)}</pre></div>`);
        if (t.output) secs.push(bodySection('Output', t.output, ctx, key + ':out'));
        secs.push(imgSec());
        if (secs.join('')) parts.push(`<div class="gb">${secs.join('')}</div>`);
        break;
      }
      case 'plan': {
        const h = planDetail(t, ctx);
        if (h) { parts.push(h); break; }
        // No document recorded: what the call carried, as a generic row has it.
        if (t.input) parts.push(`<div class="gb">${bodySection('Input', t.input, ctx, key + ':in', { json: true })}</div>`);
        if (t.output) parts.push(`<div class="gb">${bodySection('Output', t.output, ctx, key + ':out')}</div>`);
        break;
      }
      case 'task': {
        const task = ctx.task(t.id);
        const child = task && task.child_conversation;
        const who = [d.agent_type || (task && task.agent && task.agent.agent_type) || 'Subagent', task && task.agent && task.agent.name, task && task.model].filter(Boolean).join(' · ');
        parts.push(`<div class="gb"><div class="sec"><div class="lab">${esc(who)}${d.background ? ' · background' : ''}<span class="sp"></span>` +
          (child ? `<a class="lnk" data-act="open-child" data-target="${esc(child)}" data-title="${esc(d.description || task.title || 'Subagent')}">Open subagent</a>` : '') + `</div>` +
          (t.output && t.output.text != null ? `<pre>${esc(t.output.text)}</pre>` : '') + `</div></div>` + (t.output && t.output.text == null ? bodySection('Result', t.output, ctx, key + ':out') : ''));
        // What the sub-agent handed back, when the parent recorded it apart from the launch call's output.
        if (task && task.summary) {
          const sum = bodyText(task.summary, ctx);
          if (sum == null) parts.push(`<div class="gb">${bodySection('Result', task.summary, ctx, key + ':tsum')}</div>`);
          else if (!(t.output && t.output.text === sum)) parts.push(`<div class="gb"><div class="sec"><div class="lab">Result</div><pre>${esc(sum)}</pre></div></div>`);
        }
        break;
      }
      default: {
        const secs = [];
        const sent = agentMessageInput(t, ctx);
        if (sent) secs.push(sent);
        else if (t.input) secs.push(t.input.text != null ? `<div class="sec"><div class="lab">${d.type === 'mcp' ? 'Arguments' : 'Input'}<span class="sp"></span><button class="cpy" type="button" data-act="copy-body" data-target="${esc(key + ':in')}" title="Copy" aria-label="Copy"><i aria-hidden="true"></i></button></div><pre>${jsonHtml(t.input.text)}</pre></div>` : bodySection('Input', t.input, ctx, key + ':in', { json: true }));
        if (t.output) secs.push(bodySection(d.type === 'mcp' ? 'Result' : 'Output', t.output, ctx, key + ':out'));
        secs.push(imgSec());
        if (t.output_cleared) secs.push(`<div class="sec"><div class="more">Output no longer available</div></div>`);
        if ((t.locations || []).length) secs.push(`<div class="sec"><div class="lab">Locations</div><div class="loc">${t.locations.map(l => `<a>${esc(rel(l.path, ctx.cwd))}${l.line ? ':' + l.line : ''}</a>`).join('')}</div></div>`);
        parts.push(`<div class="gb">${secs.join('')}</div>`);
      }
    }
    if (imgs) parts.push(`<div class="gb">${imgSec()}</div>`);
    if (t.state === 'failed' && d.type !== 'shell' && t.error && !t.output) parts.push(`<div class="gb"><div class="sec"><pre>${esc(t.error)}</pre></div></div>`);
    return `<div class="wk-d">${parts.join('')}</div>`;
  }

  function readLines(text, ctx, key) {
    // Claude's Read output is "  N\tline"; show its numbers when present.
    const lines = text.replace(/\n$/, '').split('\n');
    const m = lines.every(l => /^\s*\d+[\t→]/.test(l));
    const limit = 40 + ctx.ui.more(key + ':out');
    const cells = lines.slice(0, limit).map(l => {
      if (m) { const x = /^\s*(\d+)[\t→](.*)$/.exec(l); return `<span>${x[1]}</span><span>${esc(x[2])}</span>`; }
      return `<span></span><span>${esc(l)}</span>`;
    }).join('');
    const more = lines.length > limit ? `<div class="elide">${fmtNum(lines.length - limit)} more lines in this range<span class="sp"></span><a class="lnk" data-act="more" data-target="${esc(key + ':out')}">Show more</a></div>` : '';
    return `<div class="lp">${cells}</div>${more}`;
  }

  function searchHits(text, d) {
    const lines = text.replace(/\n$/, '').split('\n');
    const byFile = new Map();
    let plain = true;
    for (const l of lines) {
      const m = /^([^:\n]+):(\d+):(.*)$/.exec(l);
      if (m) { plain = false; if (!byFile.has(m[1])) byFile.set(m[1], []); byFile.get(m[1]).push([m[2], m[3]]); }
    }
    if (plain) return `<pre>${esc(lines.slice(0, 40).join('\n'))}</pre>` + (lines.length > 40 ? `<div class="more">Showing 40 of ${fmtNum(lines.length)}</div>` : '');
    const pat = d.pattern ? new RegExp(d.pattern.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'g') : null;
    const mark = s => pat ? esc(s).replace(new RegExp(esc(d.pattern).replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'g'), m => `<mark>${m}</mark>`) : esc(s);
    let h = '<div class="sf">', files = 0;
    for (const [f, hits] of byFile) {
      if (files++ >= 10) break;
      h += `<div class="fh">${esc(f)} <span>· ${hits.length}</span></div>` + hits.slice(0, 3).map(([n, s]) => `<div class="hit"><span>${n}</span><span>${mark(s)}</span></div>`).join('');
    }
    h += '</div>';
    if (byFile.size > 10) h += `<div class="more">Showing 10 of ${byFile.size} files</div>`;
    return h;
  }

  /** The agent's note on its plan or todo list (`explanation`), above the steps. */
  function planNote(text) { return text ? `<p class="plan-x">${esc(text)}</p>` : ''; }

  function stepList(entries) {
    return `<ol class="yx-steplist">` + entries.map(e => {
      const cls = { completed: 'done', in_progress: 'now', skipped: 'skip', cancelled: 'skip', blocked: 'blocked' }[e.status] || '';
      const tag = e.priority === 'high' ? '<span class="yx-tag">High</span>' : '';
      const known = ['completed', 'in_progress', 'pending', 'skipped', 'cancelled', 'blocked'].includes(e.status);
      return `<li class="yx-step ${cls}"><span class="st" aria-hidden="true"></span><span class="tx">${esc(e.status === 'in_progress' && e.active_form ? e.content : e.content)}${e.note ? `<small>${esc(e.note)}</small>` : ''}</span><span class="ex">${tag}${known ? '' : `<span class="yx-tag">${esc(e.status)}</span>`}</span></li>`;
    }).join('') + `</ol>`;
  }

  // ------------------------------------------------------------------
  // Rows.

  const SPIN = '<span class="spin" aria-hidden="true"></span>';
  /** Whether drawn rows hold a spinner (a running or preparing call, thinking that streams). */
  const spins = html => /class="(yx-)?spin[ "]/.test(html);

  /** An open fold whose runs' members are being read (or could not be): one line under what it holds. */
  function foldWait(row, ctx) {
    const runs = row.runs || [];
    if (!ctx.loads || !runs.length) return '';
    if (runs.some(id => ctx.loads.busy(id))) return '<div class="wk-more">Loading…</div>';
    if (runs.some(id => ctx.loads.failed(id))) return `<div class="wk-more">Couldn't load the steps</div>`;
    return '';
  }

  function foldRow(row, ctx) {
    const open = ctx.ui.isOpen(row.key);
    const s = row.summary;
    const meta = s.add != null || s.del != null ? `<span class="yx-add">+${s.add || 0}</span> <span class="yx-del">−${s.del || 0}</span>` : '';
    let head;
    const label = s.text.replace('{elapsed}', '');
    let body = '';
    if (open) {
      body = '<div class="wk-b">' + row.items.map(it => {
        if (it.kind === 'tool_call') return toolItemHtml(it, ctx);
        if (it.kind === 'reasoning') return `<div class="wk-m">${thinkingHtml(it, ctx)}</div>`;
        if (it.kind === 'assistant_message') return `<div class="ans wmsg" data-item="${esc(it.id)}">${answerBlocksHtml(it, ctx)}</div>` + answerFooter({ item: it, work: true }, ctx).html;
        if (it.kind === 'peer_message') return peerRow(it, ctx);
        return '';
      }).join('') + foldWait(row, ctx) + '</div>';
    }
    let liveHtml = '';
    if (row.running && !open) {
      // Collapsed while work runs: the working summary, then the live calls
      // as rows (never folded away), up to three, then "+N more running".
      const c = row.current;
      const f = c ? toolFacts(c, ctx) : null;
      // The current tool waits for a request (tool-kinds: "Needs approval").
      const asking = c && root.YahuiChatRequests ? root.YahuiChatRequests.asking(ctx.live && ctx.live.requests, c.id) : null;
      const live = row.live || [];
      const n = live.length + (row.moreLive || 0);
      const title = s.startedAt ? s.text.replace('{elapsed}', `<span data-elapsed="${esc(s.startedAt)}" data-fmt="dur"></span>`) : esc(label);
      // One live step (a call, or the agent thinking: projection.js) carries its id: the page rolls
      // the old one up and the new one in when it changes (chat.js, VList.update).
      const th = row.thought;
      const one = row.thinking ? 'think' + (th ? ':' + th.id : '') : live.length === 1 && !row.moreLive ? live[0].id : '';
      if (row.thinking) {
        // The block's title (its subject, else its text's first line), one line, after "Thinking".
        const t = th ? th.subject || (th.visibility !== 'encrypted' && th.visibility !== 'redacted' ? firstLine(bodyText(th.body, ctx) || '').replace(/\*\*/g, '').trim() : '') : '';
        liveHtml = `<div class="wk-live" data-live="${esc(one)}"><div class="wk-r run think" role="status"><span class="lead"><span class="spin" aria-hidden="true"></span></span><span class="ki k-think"></span><span class="n">Thinking</span><code class="tt1">${esc(t)}</code><span class="end"></span></div></div>`;
      } else if (live.length) {
        liveHtml = `<div class="wk-live"${one ? ` data-live="${esc(one)}"` : ''}>` + live.map(it => toolItemHtml(it, ctx)).join('') + (row.moreLive ? `<div class="wk-more">+${row.moreLive} more running</div>` : '') + '</div>';
      }
      // One spinner says the turn runs: the head's, unless a live row under it already spins.
      const lead = asking ? '<span class="st-ic st-ask" aria-hidden="true">?</span>' : spins(liveHtml) ? dis(false) : SPIN;
      head = `<div class="wk-h" data-act="fold" data-target="${esc(row.key)}" role="button" tabindex="0" aria-expanded="false" aria-label="${esc((asking || (s.ended ? 'Worked' : 'Working')) + ', ' + (c ? (f.name || c.name) + ' ' + f.arg : 'thinking') + ', ' + s.tools + ' tools' + (n ? ', ' + n + ' running' : '') + ', collapsed')}">` +
        `<span class="lead">${lead}</span><span class="tt">${title}</span><span class="meta">${asking ? `<span class="end warn"><span class="w">${esc(asking)}</span></span>` : ''}${meta}</span></div>`;
    } else {
      const title = row.running && s.startedAt ? s.text.replace('{elapsed}', `<span data-elapsed="${esc(s.startedAt)}" data-fmt="dur"></span>`) : esc(label);
      // The whole ended turn's tokens and cost last (projection.js foldSummary gives them only then).
      const use = usageFacts(s.usage);
      // An open fold shows its disclosure, also while running (Generic tool row: "Working for 41s", open); its rows keep their marks.
      // While it runs and none of its rows spins (the agent thinks before writing anything), the spinner instead.
      const lead = row.running && open && !spins(body) ? SPIN : dis(open);
      head = `<div class="wk-h" data-act="fold" data-target="${esc(row.key)}" role="button" tabindex="0" aria-expanded="${open}" aria-label="${esc(label.replace(/ · /g, ', ') + (use ? ', ' + use.words.replace(/ · /g, ', ') : '') + (open ? ', expanded' : ', collapsed'))}">` +
        `<span class="lead">${lead}</span><span class="tt">${title}${use ? ' · ' + usageSpan(use) : ''}</span><span class="meta">${meta}</span></div>`;
    }
    return `<div class="wk${row.running ? ' live' : ''}${open ? ' open' : ''}">${head}${liveHtml}${body}</div>`;
  }

  function thinkingHtml(it, ctx) {
    const open = ctx.ui.isOpen('think:' + it.id);
    const v = it.visibility;
    if (v === 'encrypted') return `<div class="unk"><div class="h"><span class="ki g-lock"></span><b>Encrypted content</b><span>· not shown</span></div></div>`;
    if (it.streaming) {
      const text = bodyText(it.body, ctx) || '';
      const tail = text.split('\n').slice(-3).join('\n');
      return `<div class="yx-think-row"><span class="yx-spin" aria-hidden="true"></span>Thinking…<span data-elapsed="${esc(it.created_at || '')}" data-fmt="dur"></span></div><div class="yx-think-body live">${esc(tail)}</div>`;
    }
    const dur = it.duration_ms != null ? (it.duration_ms < 1000 ? '<1s' : Math.round(it.duration_ms / 1000) + 's') : null;
    let label = v === 'redacted' ? 'Thinking redacted' : v === 'count_only' ? 'Thought' + (it.tokens ? ` · ${fmtTokens(it.tokens)} tokens` : '') : (v === 'summary' ? 'Thinking summarized' : dur ? `Thought for ${dur}` : 'Thought');
    if (v === 'summary' && dur) label += ` · ${dur}`;
    if (it.subject) label += ` · ${it.subject}`;
    // A head has no body yet: it opens all the same, and its body is read then.
    const can = !!it.body || !!it.head;
    const head = `<div class="yx-think-row"${can ? ` data-act="think" data-target="${esc(it.id)}" role="button" tabindex="0" aria-expanded="${open}"` : ''}>${can ? `<span class="chev">${dis(open)}</span>` : ''}${esc(label)}</div>`;
    if (!open || !can) return head;
    if (it.head) return head + headWait(it, ctx);
    const t = bodyText(it.body, ctx);
    return head + (t != null ? `<div class="yx-think-body">${esc(t)}</div>` : bodySection('thinking', it.body, ctx, it.id + ':body'));
  }

  function answerBlocksHtml(it, ctx) {
    return answerBlocks(it, ctx).map(blockBox).join('');
  }
  /** A message's top-level block in its box; a Markdown block's box keeps its source (`data-md`), which
   *  copymd.js copies for a block a selection holds whole. */
  const blockBox = b => `<div data-assistant-block${b.md != null ? ` data-md="${esc(b.md)}"` : ''}>${b.html}</div>`;

  /** The answer's blocks: Markdown text blocks (`md` their source), other blocks as their own shapes. */
  function answerBlocks(it, ctx) {
    const out = [];
    for (const b of it.blocks || []) {
      if (b.type === 'text') {
        const t = bodyText(b.body, ctx);
        // An agent's message: its Herdr addresses linked.
        if (t != null) out.push(...mdBlocks(t, ctx.md, { herdr: it.kind === 'assistant_message' }).map(x => x.html.includes('<span class="mdimg"') ? mdImages(x, ctx, it.id) : x));
        else out.push({ raw: 'ref:' + (b.body.content && b.body.content.id), html: bodySection('answer', b.body, ctx, it.id + ':' + (b.body.content && b.body.content.id)) });
      } else out.push({ raw: JSON.stringify(b) + (b.type === 'image' ? '\u0000img' + imageSig(imageRef(b), ctx) : ''), html: blockHtml(b, ctx, it.id) });
    }
    return out;
  }

  /** A path written in an answer, made absolute against the session's folder and normalised; null when it cannot be. */
  function absPath(path, cwd) {
    if (!path || path.startsWith('~')) return null;
    const full = path.startsWith('/') ? path : cwd ? cwd + '/' + path : null;
    if (!full) return null;
    const out = [];
    for (const s of full.split('/')) {
      if (!s || s === '.') continue;
      if (s === '..') { if (!out.length) return null; out.pop(); } else out.push(s);
    }
    return '/' + out.join('/');
  }
  // The thumbnail cap of image blocks: larger ones are not read for a thumbnail (the viewer reads them).
  const THUMB_CAP = 4 * MB;
  /** A Markdown block with local images (the image hook's placeholders): each local path is a
   * thumbnail read through the controlled read (`att:<path>`, as an attachment image, under the
   * permission of a click on its link: docs/01-overview/01.04 "Images in messages") that opens the
   * image viewer. One outside the session's folder that is not an attachment stays the file link it
   * was written as when its read fails (missing, too large, refused, not an image). The image is
   * drawn only as an `<img>` from a `data:` URL, so an SVG's scripts never run and nothing it
   * references is fetched: it needs no sanitising. The block's raw carries the thumbnails' state, so
   * a loaded one is redrawn. */
  const MDIMG = /<span class="mdimg" data-p="([^"]*)" data-u="([^"]*)" data-alt="([^"]*)" data-r="([^"]*)"><\/span>/g;
  /** A Markdown image's local file: {abs, name, ref, inside (in the session's folder or an
   * attachment's)}; null when the path cannot be made absolute (it stays a file link). */
  function mdLocalImage(path, alt, ctx) {
    const abs = absPath(path, ctx.cwd);
    if (!abs) return null;
    const inside = !!((ctx.cwd && abs.startsWith(ctx.cwd.replace(/\/$/, '') + '/')) || (ctx.attached && ctx.attached(abs)));
    return { abs, name: alt || abs.split('/').pop(), inside, ref: { id: 'att:' + abs, version: 'a', size: 0, mime: null } };
  }
  /** Whether a Markdown image outside the session's folder is drawn as its file link: its read failed. */
  const mdImageFailed = (loc, st) => !loc.inside && !!st && !st.dataUrl && !!(st.gone || st.tooLarge || st.error);
  function mdImages(block, ctx, key) {
    let sig = '';
    const html = block.html.replace(MDIMG, (m, p, u, a, r) => {
      const path = decodeURIComponent(p), url = decodeURIComponent(u), alt = decodeURIComponent(a);
      // The image as written (copymd.js copies an image a selection touches as this).
      const src = ` data-md-atom="${esc(decodeURIComponent(r))}"`;
      const loc = mdLocalImage(path, alt, ctx);
      const link = () => linkHtml({ kind: 'local', url, path }, esc(alt || path)).replace('<a ', () => '<a' + src + ' ');
      if (!loc) return link();
      const { abs, ref, name } = loc;
      ctx.request(ref, key + ':img', 'image', THUMB_CAP);
      const st = ctx.content(ref);
      const data = st && !st.tooLarge && st.dataUrl;
      sig += '|' + abs + imageSig(ref, ctx);
      if (mdImageFailed(loc, st)) return link();
      if (st && st.gone) return `<span class="yx-thumbs mdimg-l"${src}>${goneImage(name)}</span>`;
      const note = st && st.tooLarge ? ' · too large for a preview' : st && st.error ? ' · ' + st.error : '';
      const busy = !data && imageLoading(st);
      return `<span class="yx-thumbs mdimg-l"${src}><span class="yx-thumb" role="button" tabindex="0" data-act="img" data-target="${esc(ref.id + '@' + ref.version)}" data-path="${esc(abs)}" data-name="${esc(name)}" title="${esc(rel(abs, ctx.cwd) + note)}" aria-label="Open image ${esc(name)}"${busy ? ' aria-busy="true"' : ''}${thumbShape(null, st)}>${data ? `<img src="${data}" alt="${esc(name)}">` : busy ? LOADING_FILL : '<i class="img-a"></i>'}</span></span>`;
    });
    return { raw: block.raw + '\u0000img' + sig, md: block.md != null ? block.md : block.raw, html };
  }

  /** The images of a conversation in the order the pane draws them, each a thumbnail that opens the
   * image viewer: per item, its blocks in order (an image block; a text block's Markdown images, for
   * an answer, and for a user's text drawn as Markdown), then a tool call's images. An image whose
   * bytes are gone has no thumbnail and is left out. [{ref, name, path}] */
  function imageList(items, ctx) {
    const out = [];
    const add = (ref, name, path) => { if (!ref) return; const st = ctx.content(ref); if (st && st.gone) return; out.push({ ref, name, path: path || null }); };
    for (const it of items) {
      for (const b of it.blocks || []) {
        if (b.type === 'image') add(imageRef(b), b.name || 'Image', b.path);
        else if (b.type === 'text' && (it.kind === 'assistant_message' || it.kind === 'user_message')) {
          const t = bodyText(b.body, ctx);
          if (t == null || t.indexOf('![') < 0) continue;
          if (it.kind === 'user_message' && !(lineCount(t) > USER_LONG_LINES && looksLikeMarkdown(t))) continue;
          for (const x of mdBlocks(t, ctx.md, { herdr: true })) {
            for (const m of x.html.matchAll(MDIMG)) {
              const loc = mdLocalImage(decodeURIComponent(m[1]), decodeURIComponent(m[3]), ctx);
              if (loc && !mdImageFailed(loc, ctx.content(loc.ref))) add(loc.ref, loc.name, loc.abs);
            }
          }
        }
      }
      if (it.kind === 'tool_call') for (const x of toolImages(it)) add(x.ref, x.name, x.b.path);
    }
    return out;
  }

  /** An image's load state for a block's raw (`:ok`, `:big`, `:gone`, `:err`; while loading '', or `:s<w>x<h>` once
   * the read said the image's size): an answer redraws a block only when its raw changes, so every image in it
   * carries this. */
  function imageSig(ref, ctx) {
    const st = ref && ctx.content(ref);
    return !st ? '' : st.tooLarge ? ':big' : st.dataUrl ? ':ok' : st.gone ? ':gone' : st.error ? ':err' : st.loading && st.width ? `:s${st.width}x${st.height}` : '';
  }

  /** The content reference of an image block: its body, else its attachment file (`att:<path>`). */
  function imageRef(b) {
    if (b.content) return b.content.mime || !b.mime ? b.content : Object.assign({}, b.content, { mime: b.mime });
    if (b.path) return { id: 'att:' + b.path, version: 'a', size: b.size || 0, mime: b.mime || null };
    return null;
  }
  /** An image whose bytes are gone (the host's answer `gone`): where its thumbnail would be, a
   * chip-sized notice with a red exclamation mark; nothing to open. */
  const goneImage = name => `<span class="chipx img-gone" role="note" title="${esc(name)}"><span class="ki g-warn" aria-hidden="true"></span>Image no longer available</span>`;
  const fileGlyph = b => `<span class="att-g" aria-hidden="true">${esc(((b.name || '').split('.').pop() || '').slice(0, 4).toUpperCase())}</span>`;
  /** An image whose read was asked and has not answered: its thumbnail is the box with a light shimmer
   *  (chat.css `.img-l`) until the image, or the failure's stand-in fill or notice, takes its place. */
  const imageLoading = st => !!st && !!st.loading && !st.dataUrl;
  const LOADING_FILL = '<i class="img-l"></i>';
  /** The thumbnail's square (the design's `--attachment-thumb`): an image smaller than it both ways sits in it. */
  const THUMB_SQUARE = 72;
  /** The thumbnail of an image whose size is known has the image's shape (chat.css `.yx-thumb[style]`) in every
   *  state: being read, read and not yet decoded, shown, failed. So no change of state changes its row's height. The
   *  size the record says (the block's `width`, `height`) wins; else the size the read stated with its first chunk
   *  (the content state's, host `contentSize`). Unknown, or smaller than the square both ways: the square. */
  const thumbShape = (b, st) => {
    const s = b && b.width > 0 && b.height > 0 ? b : st && st.width > 0 && st.height > 0 ? st : null;
    return s && (s.width >= THUMB_SQUARE || s.height >= THUMB_SQUARE) ? ` style="--iw:${Math.round(s.width)};--ih:${Math.round(s.height)}"` : '';
  };

  /** One image's thumbnail (a message's image block, a tool result's image): the image once read
   * (up to the thumbnail cap), the loading box while it is read, else the stand-in fill (too large,
   * unreadable, or no data in the record); a click opens the image viewer on it. Bytes gone: the
   * notice instead. An image of unknown size is read only up to the cap. */
  function thumbHtml(b, ctx, key, name) {
    // A body by reference, or a file (01.07: read through files.read, link scope).
    const ref = imageRef(b);
    if (ref && ref.size <= THUMB_CAP) ctx.request(ref, key + ':img', 'image', ref.size ? undefined : THUMB_CAP);
    const st = ref && ctx.content(ref);
    if (st && st.gone) return goneImage(name);
    const src = st && st.dataUrl;
    const busy = !src && imageLoading(st);
    const note = st && st.tooLarge ? ' · too large for a preview' : st && st.error ? ' · ' + st.error : '';
    return `<div class="yx-thumb" role="button" tabindex="0" data-act="img" data-target="${esc(ref ? ref.id + '@' + ref.version : '')}" title="${esc(name)}${b.size != null ? ' · ' + fmtBytes(b.size) : ''}${esc(note)}" aria-label="Open image ${esc(name)}"${busy ? ' aria-busy="true"' : ''}${thumbShape(b, st)}>${src ? `<img src="${src}" alt="${esc(name)}">` : busy ? LOADING_FILL : '<i class="img-a"></i>'}</div>`;
  }

  /** A tool call's images (`images`, record order), each with its content reference and a name:
   * the block's, else its file's, else the file a read row read. */
  function toolImages(t) {
    const d = t.display || {};
    const read = d.type === 'read' && d.path ? d.path.split('/').pop() : null;
    return (t.images || []).map(b => ({ b, ref: imageRef(b), name: b.name || (b.path ? b.path.split('/').pop() : read) || 'Image' }));
  }
  /** A tool call's image thumbnails in one wrapping strip: all of them, or the first `n`. */
  function toolThumbs(t, ctx, n) {
    const xs = toolImages(t).slice(0, n || undefined);
    return xs.length ? `<div class="yx-thumbs timgs">${xs.map((x, i) => thumbHtml(x.b, ctx, t.id + ':timg' + i, x.name)).join('')}</div>` : '';
  }
  /** What an opened row held only as its head (surface view, 03.03 §8.1) says until its whole item comes, by the
   *  loader's state for it: Loading… while it is being read; failed, or not being read at all (a read that ended and
   *  left it a head), that it could not be loaded, with Retry (`head-retry`: asks again; so does opening it again). */
  function headWait(it, ctx) {
    if (!ctx.loads || ctx.loads.busy(it.id)) return '<div class="sec"><div class="more" role="status">Loading…</div></div>';
    return `<div class="sec"><div class="more">Couldn't load the details · <a class="lnk" data-act="head-retry" data-target="${esc(it.id)}" role="button" tabindex="0">Retry</a></div></div>`;
  }

  /** A tool row with its detail when open. Collapsed, an image read (a read row whose media is an
   * image) shows its first image under the row: the image is its result. A head opened: its detail
   * waits for the whole item. */
  function toolItemHtml(t, ctx) {
    const o = ctx.ui.isOpen('tool:' + t.id);
    if (o && t.head) return toolRow(t, ctx, true) + `<div class="wk-d">${headWait(t, ctx)}</div>`;
    if (o) return toolRow(t, ctx, true) + toolDetail(t, ctx);
    const d = t.display || {};
    const peek = d.type === 'read' && d.media === 'image' ? toolThumbs(t, ctx, 1) : '';
    return toolRow(t, ctx, false) + (peek ? `<div class="wk-peek">${peek}</div>` : '');
  }

  function blockHtml(b, ctx, key) {
    switch (b.type) {
      case 'image': return `<div class="yx-thumbs">${thumbHtml(b, ctx, key, b.name || 'Image')}</div>`;
      case 'file': return b.path
        ? `<span class="chipx att-file" role="button" tabindex="0" data-act="att-file" data-target="${esc(b.path)}" title="Open ${esc(b.name)} in the viewer">${fileGlyph(b)}${esc(b.name)}${b.size != null ? ' · ' + fmtBytes(b.size) : ''}</span>`
        : `<span class="chipx" title="${esc(b.mime || 'File')}">${esc(b.name)}${b.size != null ? ' · ' + fmtBytes(b.size) : ''}</span>`;
      case 'mention': return `<span class="chipx" title="${esc(b.path)}">@ ${esc(b.path.split('/').pop())}</span>`;
      case 'link': { const lt = linkTarget(b.uri); return lt ? linkHtml(lt, esc(b.title || b.uri)) : esc(b.title || b.uri); }
      case 'command': return `<b style="font-weight:600">${esc(b.name)}</b> ${esc(b.args || '')}`;
      case 'paste': {
        const t = bodyText(b.body, ctx);
        const n = t != null ? lineCount(t) : null;
        const open = ctx.ui.isOpen('paste:' + key);
        return `<div class="paste" data-act="paste" data-target="${esc(key)}" role="button" tabindex="0" aria-expanded="${open}"><b>Pasted</b> · ${n != null ? fmtNum(n) + ' lines' : fmtBytes(b.body.content && b.body.content.size)} ${dis(open)}</div>` +
          (open ? (t != null ? `<div class="paste-body">${esc(t)}</div>` : bodySection('Pasted', b.body, ctx, key + ':paste')) : '');
      }
      default: return '';
    }
  }

  /** Whether a user's text is written in Markdown: a heading, a list (two items in a row), a fenced
   * code block, a table, emphasis or math. Plain prose with a stray `*` or `-` is not. */
  function looksLikeMarkdown(s) {
    s = String(s || '');
    if (/^ {0,3}#{1,6}[ \t]+\S/m.test(s)) return true;
    if (/^ {0,3}(?:[-*+]|\d{1,9}[.)])[ \t]+\S[^\n]*\n[ \t]*(?:[-*+]|\d{1,9}[.)])[ \t]+\S/m.test(s)) return true;
    if (/^ {0,3}(`{3,}|~{3,})[^\n]*\n[\s\S]*?\n {0,3}\1/m.test(s)) return true;
    if (/^[^\n]*\|[^\n]*\n[ \t]*\|?[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)+\|?[ \t]*$/m.test(s)) return true;
    if (/(^|[^\w*])(\*\*?)[^\s*](?:[^*\n]*[^\s*])?\2(?![\w*])|(^|[^\w])(__?)[^\s_](?:[^_\n]*[^\s_])?\4(?!\w)/m.test(s)) return true;
    for (let i = s.search(/\$|\\[([]/); i >= 0; ) {
      if (!(s[i] === '$' && s[i - 1] === '\\') && mathAt(s.slice(i))) return true;
      const j = s.slice(i + 1).search(/\$|\\[([]/);
      i = j < 0 ? -1 : i + 1 + j;
    }
    return false;
  }

  /** The longest user text shown whole; a longer one shows its first lines and Show all. */
  const USER_LONG_LINES = 20, USER_PREVIEW_LINES = 8;
  /** A user's text: as written (its URLs and Herdr addresses linked), or, when long and written in Markdown, drawn
   *  as an answer is. */
  function userTextHtml(t, md, cls, ctx, key) {
    if (!md) return `<div class="plain-text${cls}">${linkifyText(t, { herdr: true })}</div>`;
    const blocks = mdBlocks(t, ctx.md, { herdr: true }).map(x => x.html.includes('<span class="mdimg"') ? mdImages(x, ctx, key) : x);
    return `<div class="assistant-markdown user-md${cls}">${blocks.map(b => blockBox({ md: b.md != null ? b.md : b.raw, html: b.html })).join('')}</div>`;
  }

  function userRow(row, ctx) {
    const it = row.item;
    const bubble = [], chips = [];
    for (const b of it.blocks || []) {
      if (b.type === 'text') {
        const t = bodyText(b.body, ctx);
        if (t == null) { bubble.push(bodySection('Prompt', b.body, ctx, it.id + ':text')); continue; }
        const n = lineCount(t);
        const all = ctx.ui.isOpen('long:' + it.id);
        const md = n > USER_LONG_LINES && looksLikeMarkdown(t);
        if (n > USER_LONG_LINES && !all) {
          bubble.push(`${userTextHtml(t.split('\n').slice(0, USER_PREVIEW_LINES).join('\n'), md, ' longp', ctx, it.id)}<div class="more-l" data-act="long" data-target="${esc(it.id)}" role="button" tabindex="0" aria-expanded="false">Show all ${fmtNum(n)} lines</div>`);
        } else if (n > USER_LONG_LINES) {
          // Expanded: all of it, and Show less back to the preview.
          bubble.push(`${userTextHtml(t, md, '', ctx, it.id)}<div class="more-l" data-act="long" data-target="${esc(it.id)}" role="button" tabindex="0" aria-expanded="true">Show less</div>`);
        } else bubble.push(`<div class="plain-text">${linkifyText(t, { herdr: true })}</div>`);
      } else if (b.type === 'mention' || b.type === 'file') chips.push(blockHtml(b, ctx, it.id));
      else if (b.type === 'command') bubble.push(`<div class="plain-text">${blockHtml(b, ctx, it.id)}</div>`);
      else bubble.push(blockHtml(b, ctx, it.id + ':' + bubble.length));
    }
    const tag = it.delivery === 'steer' ? '<span class="dtag" title="Sent while the agent worked">Steer</span>' : it.delivery === 'queued' ? '<span class="dtag">Queued</span>' : '';
    // A send of this client the record does not show yet: its state, and a line under it when there is something to say.
    const s = row.sent;
    if (s && !bubble.length && !chips.length) bubble.push('<div class="plain-text sent-att">Sent with attachments</div>');
    return `<div class="transcript-node node-user" role="article" aria-label="You"${s ? ` data-sent="${esc(s.state)}"` : ''}>${tag}${bubble.join('')}</div>` +
      (chips.length ? `<div class="chips">${chips.join('')}</div>` : '') + (msgTime(it, ctx) ? `<div class="msg-f user">${msgTime(it, ctx)}</div>` : '') + (s && s.note ? sentNote(s) : '');
  }
  /** The line under a send: {cls, head, words, acts: [{act, label, title?}], details?}; every act names the
   *  send's command. `details`: a refusal's diagnosis of a screen not recognised (`diagnosisHtml`). */
  function sentNote(s) {
    const n = s.note;
    const acts = (n.acts || []).map(a => `<a class="lnk" role="button" tabindex="0" data-act="${esc(a.act)}" data-target="${esc(s.id)}"${a.title ? ` title="${esc(a.title)}"` : ''}>${esc(a.label)}</a>`).join('');
    return `<div class="unkb${n.cls ? ' ' + esc(n.cls) : ''}" role="status"><b>${esc(n.head)}</b>${n.words ? `<span>· ${esc(n.words)}</span>` : ''}${acts}${diagnosisHtml(n.details, n.agent)}</div>`;
  }

  /** A refusal's Details (03.03 §9 "Send anyway"): what a screen the agent's reader did not recognise looked
   *  like (`screen_shape`, as given, monospaced, selectable to copy) and the agent's version. Folded; nowhere
   *  else. Empty without a diagnosis. */
  function diagnosisHtml(d, agent) {
    if (!d || !d.screen_shape) return '';
    const v = d.agent_version ? `<div class="why-v">${esc(agent || 'Agent')} ${esc(d.agent_version)}</div>` : '';
    return `<details class="why-d"><summary>Details</summary><pre class="why-shape">${esc(d.screen_shape)}</pre>${v}</details>`;
  }

  /** A message's time (Settings › Chat › Show message times): the time today, else the date and time. */
  function msgTime(it, ctx) {
    if (!ctx.showTimes || !it.created_at) return '';
    const d = new Date(it.created_at);
    if (isNaN(d)) return '';
    const today = new Date().toDateString() === d.toDateString();
    return `<time class="msg-t" datetime="${esc(it.created_at)}">${esc(today ? fmtTime(it.created_at) : fmtDate(it.created_at))}</time>`;
  }
  /** Under an answer: its time, the usage of a turn without work (`row.usage`: it has no Worked
   * line to give it), and after the turn's final answer or an interim answer (`row.work`, live or in
   * an open Worked) the copy button (Settings › Chat): `sig` says which, so a kept answer's DOM is
   * redrawn when it changes. */
  function answerFooter(row, ctx) {
    const it = row.item;
    const t = it.streaming ? '' : msgTime(it, ctx);
    const use = it.streaming ? null : usageFacts(row.usage);
    const copy = ctx.showCopyFinal && (row.final || row.work) && !it.streaming
      ? `<button class="msg-copy cpy" type="button" data-act="copy-answer" data-target="${esc(it.id)}" title="Copy as Markdown" aria-label="Copy as Markdown"><i aria-hidden="true"></i></button>` : '';
    const sig = (t ? 't' : '') + (use ? 'u' + use.parts.join(';') : '') + (copy ? 'c' : '');
    return { sig, html: sig ? `<div class="msg-f" data-sig="${esc(sig)}">${t}${use ? usageSpan(use) : ''}${copy}</div>` : '' };
  }

  function answerRow(row, ctx) {
    const it = row.item;
    const cls = row.work ? 'ans wmsg' : 'transcript-node assistant-markdown ans';
    const sup = it.ending === 'superseded' && !ctx.ui.isOpen('sup:' + it.id);
    // A sub-agent wrote it (`author`): its name and type above it, never drawn as the main agent's.
    const by = it.author ? [it.author.name, it.author.agent_type].filter(Boolean) : null;
    const who = by ? (by[0] || 'Subagent') : ctx.agentName || 'Agent';
    const head = by ? `<div class="ans-by"><span class="ki k-agent" aria-hidden="true"></span><b>${esc(who)}</b>${by[1] && by[1] !== who ? `<span>· ${esc(by[1])}</span>` : ''}<span>· subagent</span></div>` : '';
    let h = head + `<div class="${cls}${it.ending === 'superseded' ? ' superseded' : ''}${by ? ' by-sub' : ''}" data-item="${esc(it.id)}" role="article" aria-label="${esc(who)}">${sup ? '' : answerBlocksHtml(it, ctx)}</div>`;
    const end = {
      stopped: ['', 'Stopped by you', '· partial answer', `<button class="cpy" type="button" data-act="copy-answer" data-target="${esc(it.id)}" title="Copy as Markdown" aria-label="Copy as Markdown"><i aria-hidden="true"></i></button>`],
      max_tokens: ['warn', 'Cut off at the output limit', '· max_tokens', ''],
      refusal: ['bad', 'The model declined to answer', '· refusal', ''],
      superseded: ['', 'Replaced by a later answer', '', sup ? `<a class="lnk" data-act="sup" data-target="${esc(it.id)}">Show anyway</a>` : ''],
    }[it.ending];
    if (end) h += `<div class="endm ${end[0]}"><b>${end[1]}</b><span>${end[2]}</span><span class="sp"></span><span class="acts">${end[3]}</span></div>`;
    else if (it.ending) h += `<div class="endm"><b>${esc(it.ending)}</b></div>`;
    if (it.streaming) h += `<div class="wait1"><span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>Writing…</div>`;
    return h + answerFooter(row, ctx).html;
  }

  function outcomeRow(row) {
    const t = row.turn;
    const dur = t.duration_ms != null ? ' · ' + P.fmtDur(t.duration_ms) : '';
    switch (t.outcome) {
      case 'interrupted': return `<div class="mark-int" role="note">Interrupted by you${dur}</div>`;
      case 'failed': {
        const e = t.error || {};
        const reason = { transient: 'Connection lost', rate_limit: 'Rate limited', usage_limit: 'Usage limit reached', context_too_long: 'Context too long',
          compaction_failed: 'Compaction failed', auth: 'Signed out', policy: 'Declined by policy', invalid_request: 'Invalid request', provider: e.code && /overload/i.test(e.code) ? 'Overloaded' : 'Provider error' }[e.category] || 'Error';
        const details = [e.code, e.message && e.message.text].filter(Boolean).join(' · ');
        // The details on hover over the line, and copied by the button (it
        // copies: so it says so). No Retry: sending again is not built, and a
        // button that cannot work is worse than none.
        return `<div class="mark-int bad" role="note"${details ? ` title="${esc(details)}"` : ''}>Failed · ${esc(reason)}</div>` +
          (details ? `<div class="acts2"><button class="cpy" type="button" data-act="details" data-text="${esc(details)}" title="Copy details" aria-label="Copy details"><i aria-hidden="true"></i></button></div>` : '');
      }
      case 'replaced': return `<div class="mark-int" role="note">Replaced by a new prompt</div>`;
      case 'budget_limited': return `<div class="mark-int" role="note">Stopped: budget reached</div>`;
      case 'truncated': return `<div class="mark-int warn" role="note">Cut off at the output limit</div>`;
      case 'refused': return `<div class="mark-int bad" role="note">The model declined to answer</div>`;
      default: return `<div class="mark-int" role="note">${esc(t.outcome)}${dur}</div>`;
    }
  }

  // A turn that started without the user (`turn.origin`, P1-19): one line where a prompt would be
  // (its words: projection.js originLine).
  function originRow(row) {
    const t = row.turn, l = row.line;
    return `<div class="nl origin" role="note" data-origin="${esc(t.origin.kind)}"><span class="ic" aria-hidden="true">${esc(l.mark)}</span><span class="tx"><b>${esc(l.head)}</b> <span>${l.label ? '· ' + esc(l.label) : ''}</span></span><span class="t">${esc(fmtTime(t.started_at))}</span></div>`;
  }

  function noticeLine(src, text, time, opt) {
    opt = opt || {};
    const style = opt.level === 'error' ? ' style="color:var(--danger)"' : opt.level === 'warning' ? ' style="color:var(--attention)"' : '';
    const mark = opt.spin ? '<span class="yx-spin" style="width:10px;height:10px;align-self:center"></span>'
      : opt.level === 'error' ? '<span class="yx-dot bad" style="align-self:center"></span>'
      : opt.level === 'warning' ? '<span class="yx-dot" style="align-self:center;background:var(--attention)"></span>'
      : `<span class="mac-ico ${opt.icon || 'gear'}" style="width:13px;height:13px;align-self:center"></span>`;
    const lv = opt.tag ? `<span class="lv ${opt.level === 'error' ? 'err' : opt.level === 'warning' ? 'warn' : 'info'}">${esc(opt.tag)}</span> ` : '';
    const chev = opt.expandable ? ` <a class="lnk" data-act="${opt.act}" data-target="${esc(opt.key)}" aria-expanded="${!!opt.open}">${dis(opt.open)}</a>` : '';
    return `<div class="yx-notice"${style} role="note"${opt.title ? ` title="${esc(opt.title)}"` : ''}><span class="mk" aria-hidden="true">${mark}</span><span class="src"${opt.level === 'error' ? ' style="color:var(--danger)"' : ''}>${esc(src)}</span><span>${lv}${opt.html ? text : esc(text)}${chev}</span><span class="t">${esc(fmtTime(time))}</span></div>`;
  }

  function eventRow(row, ctx) {
    const it = row.item;
    const open = ctx.ui.isOpen('ev:' + it.id);
    switch (it.kind) {
      case 'notice': {
        if (it.ephemeral) return `<div style="text-align:center"><span class="yx-toastline"><span class="yx-dot ${it.level === 'error' ? 'bad' : 'ok'}"></span>${esc(it.text)} · not added to the conversation</span></div>`;
        const retry = it.attempt != null ? ` · retrying <b>${it.attempt}${it.max_attempts ? ' of ' + it.max_attempts : ''}</b>` : '';
        const lvTag = it.level ? ({ info: 'Info', warning: 'Warning', error: 'Error' }[it.level] || it.level) : null;
        return noticeLine(it.source_label || ctx.agentName || 'Agent', esc(it.text) + retry, it.created_at, { level: it.level, tag: lvTag, html: true });
      }
      case 'hook': {
        const src = 'Hook · ' + (it.event || 'hook');
        const word = { running: 'running…', passed: 'ran', blocked: 'blocked', failed: 'failed' }[it.outcome] || it.outcome;
        const level = it.outcome === 'blocked' || it.outcome === 'failed' ? 'error' : null;
        const target = it.target && ctx.item(it.target);
        // A hook that blocked an answer (a Stop hook): the agent goes on; one compact line,
        // "Stop hook: continuing · <reason>", the answer above it drawn as interim work.
        if (it.outcome === 'blocked' && target && target.kind === 'assistant_message') {
          const why = it.output && it.output.text ? firstLine(it.output.text) : '';
          let h = `<div class="nl hookgo" role="note"${it.name ? ` title="${esc(it.name)}"` : ''}><span class="ic" aria-hidden="true">↻</span><span class="tx"><b>${esc((it.event || 'Stop') + ' hook')}: continuing</b>` +
            ` <span>${why ? '· ' + esc(why) : ''}${it.output ? ` <a class="lnk" data-act="ev" data-target="${esc(it.id)}" aria-expanded="${open}" aria-label="Output">${dis(open)}</a>` : ''}</span></span><span class="t">${esc(fmtTime(it.created_at))}</span></div>`;
          if (open && it.output) { const t = bodyText(it.output, ctx); h += t != null ? `<div class="yx-cmdout">${esc(t)}</div>` : bodySection('output', it.output, ctx, it.id + ':out'); }
          return h;
        }
        let text = `${esc(it.name || 'hook')} ${esc(word)}`;
        if (target && target.kind === 'tool_call') text += ` <b>${esc(target.name)}</b> <code>${esc(toolFacts(target, ctx).arg)}</code>`;
        if (it.outcome === 'passed' && it.output && it.output.text) text = esc(firstLine(it.output.text));
        const facts = [it.exit_code != null ? 'exit ' + it.exit_code : null, it.duration_ms != null ? (it.duration_ms < 1000 ? it.duration_ms + ' ms' : P.fmtDur(it.duration_ms)) : null].filter(Boolean).join(' · ');
        let h = noticeLine(src, text, it.created_at, { level, html: true, spin: it.outcome === 'running', expandable: !!it.output, act: 'ev', key: it.id, open });
        if (open && it.output) {
          const t = bodyText(it.output, ctx);
          h += `<div class="gb"><div class="sec"><div class="lab">${esc(it.name || 'hook')}<span class="sp"></span>${esc(facts)}${t != null ? ` · <button class="cpy" type="button" data-act="copy" data-text="${esc(t)}" title="Copy" aria-label="Copy"><i aria-hidden="true"></i></button>` : ''}</div>${t != null ? `<pre>${esc(t)}</pre>` : bodySection('output', it.output, ctx, it.id + ':out')}</div></div>`;
        }
        return h;
      }
      case 'command': {
        const shell = it.shell || it.name === '!';
        const name = shell ? (it.args || '') : [it.name, it.args].filter(Boolean).join(' ');
        const out = it.output ? bodyText(it.output, ctx) : null;
        const first = out != null && !shell ? firstLine(out) : '';
        let h = `<div class="nl" role="note"><span class="ic" aria-hidden="true">${shell ? '!' : '⌘'}</span><span class="tx"><b>${esc(name)}</b> <span>${esc(first)}${it.output ? ` <a class="lnk" data-act="ev" data-target="${esc(it.id)}" aria-expanded="${open}" aria-label="Output">${dis(open)}</a>` : ''}</span></span><span class="t">${esc(fmtTime(it.created_at))}</span></div>`;
        if (open && it.output) h += out != null ? `<div class="yx-cmdout">${esc(out)}</div>` : bodySection('output', it.output, ctx, it.id + ':out');
        return h;
      }
      case 'config_change': {
        const cat = { model: 'Model', effort: 'Effort', mode: 'Mode', approval_policy: 'Approvals', sandbox: 'Sandbox', fast: 'Fast mode', other: 'Setting' }[it.category] || it.category;
        if (it.by === 'fallback') return `<div class="nl" style="color:var(--attention)" role="note"><span class="ic">↯</span><span class="tx"><b style="color:var(--attention)">Switched to ${esc(it.value)}</b> <span>${it.previous ? 'fallback from ' + esc(it.previous) : ''}</span></span><span class="t">${esc(fmtTime(it.created_at))}</span></div>`;
        return `<div class="nl" role="note"${it.reason ? ` title="${esc(it.reason)}"` : ''}><span class="ic">⌘</span><span class="tx"><b>${esc(cat)} → ${esc(it.value)}</b> <span>${it.previous ? 'was ' + esc(it.previous) : ''}</span></span><span class="t">${esc(fmtTime(it.created_at))}</span></div>`;
      }
      case 'recap': {
        // The agent's "while you were away" summary (design P1-06): a card in place, never an
        // answer, never folded; clamped to three lines with Show more (chat.css `.recap`).
        const t = bodyText(it.body, ctx);
        const src = `From ${esc(ctx.agentName || 'the agent')}'s away summary`;
        if (t == null) return `<div class="recap" role="note"><div class="rc-t"><b>Recap</b></div>${bodySection('recap', it.body, ctx, it.id + ':body')}<span class="src">${src}</span></div>`;
        const when = it.created_at ? ` · written ${esc(fmtTime(it.created_at))}` : '';
        // Show more / Show less only when the three lines leave text out at this width: hidden until
        // the page measures the drawn card (fitRecap), again whenever the pane's width changes.
        const more = `<span class="rc-more" hidden> · <a class="lnk" data-act="ev" data-target="${esc(it.id)}" role="button" tabindex="0" aria-expanded="${open}">${open ? 'Show less' : 'Show more'}</a></span>`;
        return `<div class="recap${open ? ' open' : ''}" role="note"><div class="rc-t"><b>Recap</b> · ${esc(t.trim())}</div><span class="src">${src}${when}${more}</span></div>`;
      }
      case 'side_question': {
        // A question the user asked beside the conversation, and its answer (03.03 §3): in no turn, never the
        // user's bubble nor the agent's answer, so a quiet block set apart by its rule: "Aside", the question in
        // the user's words, the answer as Markdown; selected and copied like other text, nothing else to do.
        const q = it.question ? bodyText(it.question, ctx) : null;
        const word = { running: 'Answering…', failed: 'No answer' }[it.state] || '';
        const st = word ? `<span class="sq-st">${it.state === 'running' ? '<span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>' : ''}${word}</span>` : '';
        const qh = !it.question ? '' : q != null ? `<div class="sq-q">${esc(q.trim())}</div>` : bodySection('question', it.question, ctx, it.id + ':q');
        const ah = it.answer ? `<div class="sq-a assistant-markdown">${answerBlocksHtml({ id: it.id, kind: 'side_question', blocks: [{ type: 'text', body: it.answer }] }, ctx)}</div>` : '';
        return `<div class="side-q${it.state === 'failed' ? ' bad' : ''}" role="note" aria-label="Aside"><div class="sq-h"><b>Aside</b>${st}<span class="sp"></span><span class="t">${esc(fmtTime(it.asked_at || it.created_at))}</span></div>${qh}${ah}</div>`;
      }
      case 'peer_message': return `<div class="wk-b">${peerRow(it, ctx)}</div>`;
      case 'task_notice': {
        // Notices of one task drawn next to each other (projection.js noticeRows): the latest, how many there are and
        // the row's disclosure (on the row's key, which it keeps while any of its notices is held); opened, the
        // earlier ones in their order under it.
        const run = row.items && row.items.length > 1 ? row.items : null;
        const opened = !!run && ctx.ui.isOpen('ev:' + row.key);
        const head = taskNoticeLine(it, ctx, run ? { key: row.key, n: run.length, open: opened } : null);
        return opened ? head + `<div class="nt-earlier">${run.slice(0, -1).map(n => taskNoticeLine(n, ctx, null, true)).join('')}</div>` : head;
      }
      case 'request_record': {
        const words = OUTCOME_WORDS;
        const d = it.decision || {};
        // An answer to a question (Codex's asynchronous question, answered in the terminal or from the
        // card): "Answered", the question dimmed, the answer.
        if (it.request_kind === 'question' && d.outcome === 'answered' && it.title)
          return `<div class="nl rq-ans" role="note"><span class="ic">✓</span><span class="tx"><b>Answered</b> <span><span class="rq-q">${esc(it.title)}</span>${d.label ? ` · <span class="rq-a">${esc(d.label)}</span>` : ''}</span></span><span class="t">${esc(fmtTime(it.created_at))}</span></div>`;
        return `<div class="nl" role="note"><span class="ic">${d.outcome === 'denied' ? '⊘' : '✓'}</span><span class="tx"><b>${esc(words[d.outcome] || d.outcome)}</b> <span>${esc([it.title, d.label].filter(Boolean).join(' · '))}</span></span><span class="t">${esc(fmtTime(it.created_at))}</span></div>`;
      }
      case 'boundary': {
        const words = { session_changed: 'New session', cleared: 'Cleared in the terminal', rolled_back: 'Rewound', history_reloaded: 'History reloaded from the source', resumed: 'Resumed', forked: 'Forked' };
        // How many turns it hid (`turns_hidden`): a rewind says how far it went; any other boundary adds it.
        const n = it.turns_hidden > 0 ? it.turns_hidden : null;
        const turns = n ? (n === 1 ? '1 turn' : fmtNum(n) + ' turns') : '';
        const word = it.reason === 'rolled_back' && n ? 'Rewound ' + turns : words[it.reason] || it.reason;
        const facts = [it.reason !== 'rolled_back' && n ? turns + ' hidden' : '', it.detail || '', it.created_at ? fmtTime(it.created_at) : ''].filter(Boolean);
        return `<div class="sessdiv" role="separator"><span class="ln"></span><b>${esc(word)}</b><span>${facts.length ? '· ' + esc(facts.join(' · ')) : ''}</span><span class="ln"></span></div>`;
      }
      case 'gap': {
        const n = it.records != null ? (it.records === 1 ? '1 record' : fmtNum(it.records) + ' records') : 'Records';
        const why = { unreadable: 'unreadable in the transcript', missing: 'missing from the transcript', syncing: 'still syncing' }[it.reason] || it.reason;
        // Retry (P0-16) only when the source says retrying can help and can read it again (the
        // capability `agent.reread`): disabled while asked, back with a short reason when it failed.
        const can = it.retryable && ctx.canReread;
        const st = can && ctx.gapRetry ? ctx.gapRetry(it.id) : null;
        const retry = !can ? ''
          : st && st.busy ? `<a class="lnk gap-retry busy" role="button" aria-disabled="true" aria-busy="true">Retrying…</a>`
          : (st && st.reason ? `<span class="gap-why" role="status">${esc(st.reason)}</span>` : '') + `<a class="lnk gap-retry" data-act="retry-gap" data-target="${esc(it.id)}" role="button" tabindex="0">Retry</a>`;
        let h = `<div class="gap" role="note"><span class="ki g-warn"></span><span><b>${esc(n)} can't be shown</b> · ${it.bytes != null ? fmtBytes(it.bytes) + ' ' : ''}${esc(why)}</span><span class="sp"></span>${retry}<a class="lnk" data-act="ev" data-target="${esc(it.id)}" aria-expanded="${open}" aria-label="Why">${dis(open)}</a></div>`;
        if (open) h += `<div class="yx-note">${it.reason === 'unreadable' ? 'The source could not decode these records (a corrupt or partly written line).' : it.reason === 'missing' ? 'This range of the transcript is no longer there.' : 'The source is still reading this range.'}${can ? ' Retry reads it again.' : it.retryable ? '' : ' Retrying will not help.'}</div>`;
        return h;
      }
      case 'unsupported': {
        if (it.encrypted) return `<div class="unk" role="note"><div class="h"><span class="ki g-lock"></span><b>Encrypted content</b><span>· not shown</span></div></div>`;
        const can = !!it.preview;
        let h = `<div class="unk" role="note"><div class="h"${can ? ` data-act="ev" data-target="${esc(it.id)}" role="button" tabindex="0" aria-expanded="${open}"` : ''}><span class="ki k-other"></span><b>Unsupported item</b><code>${esc(it.label)}</code><span>${it.size != null ? '· ' + fmtBytes(it.size) : ''}${it.created_at ? ' · ' + esc(fmtTime(it.created_at)) : ''}</span><span class="sp"></span>${can ? dis(open) : ''}</div>`;
        if (open && can) {
          const pv = esc(it.preview).replace(/&quot;hidden&quot;/g, '<span class="redact">hidden</span>');
          h += `<pre>${pv}</pre><div class="more" style="display:flex;gap:10px;margin-top:6px;font-size:11.5px"><span>First lines · read-only</span><span class="sp" style="flex:1"></span><button class="cpy" type="button" data-act="copy" data-text="${esc(JSON.stringify({ label: it.label, size: it.size, time: it.created_at, agent: ctx.agentKind }))}" title="Copy diagnostics" aria-label="Copy diagnostics"><i aria-hidden="true"></i></button></div>`;
        }
        return h + `</div>`;
      }
      case 'compaction': {
        const p = [it.while_idle ? 'Context compacted while idle' : 'Context compacted'];
        if (it.trigger && !it.while_idle) p.push(it.trigger === 'manual' ? 'by you' : it.trigger);
        if (it.tokens_before != null && it.tokens_after != null) p.push(`${fmtTokens(it.tokens_before)} → ${fmtTokens(it.tokens_after)}`);
        if (it.duration_ms != null) p.push(P.fmtDur(it.duration_ms));
        if (it.state === 'failed') p[0] = 'Compaction failed';
        if (it.state === 'running') p[0] = 'Compacting…';
        const can = !!it.summary;
        let h = `<div class="yx-boundary" role="separator">${esc(p.join(' · '))} ${can ? `<a class="lnk" data-act="ev" data-target="${esc(it.id)}" aria-expanded="${open}" aria-label="Summary">${dis(open)}</a>` : ''}</div>`;
        if (open && can) {
          const t = bodyText(it.summary, ctx);
          h += (t != null ? `<div class="yx-summary">${esc(t)}</div>` : bodySection('summary', it.summary, ctx, it.id + ':sum')) +
            `<div class="acts2"><button class="cpy" type="button" data-act="copy-body" data-target="${esc(it.id + ':sum')}" title="Copy summary" aria-label="Copy summary"><i aria-hidden="true"></i></button></div>`;
        }
        return h;
      }
      default:
        return `<div class="unk"><div class="h"><span class="ki k-other"></span><b>${esc(it.kind)}</b></div></div>`;
    }
  }

  /** A sub-agent with nothing recorded (the iPhone's sheet, the side view): working while its task runs
   *  (projection.js taskRuns), else nothing was recorded. No task (no `state`): nothing was recorded. */
  function subagentEmpty(state) {
    return !!state && P.taskRuns({ state })
      ? `<div class="empty sa-empty" role="note"><b>Working…</b><div class="wait1" style="justify-content:center"><span class="dots"><i></i><i></i><i></i></span></div><div>Nothing recorded yet.</div></div>`
      : `<div class="empty sa-empty" role="note"><div>Nothing was recorded for this sub-agent.</div></div>`;
  }

  function emptyRow(row, ctx) {
    if (ctx.subagent) return subagentEmpty(ctx.subagent.state);
    const info = ctx.info || {};
    const model = ctx.setting('model');
    const name = ctx.agentName || 'Agent';
    const act = (ctx.live && ctx.live.activity) || null;
    const starting = act && act.state === 'starting';
    const meta = [info.cwd ? `<code>${esc(ctx.displayPath(info.cwd))}</code>` : null, info.branch ? `<span class="ki g-branch" style="width:12px;height:12px"></span><code>${esc(info.branch)}</code>` : null].filter(Boolean).join('<span>·</span>');
    return `<div class="empty" role="note"><span class="mk2">${ctx.markHtml}</span><b>${starting ? 'Starting ' + esc(name) + '…' : esc(name) + (model ? ' · ' + esc(model) : '')}</b>` +
      (meta ? `<div class="meta">${meta}</div>` : '') + (starting ? `<div class="wait1" style="justify-content:center"><span class="dots"><i></i><i></i><i></i></span></div>` : `<div>No messages yet.</div>`) +
      `<div class="acts">${ctx.canOpenTerminal ? `<a class="lnk" data-act="open-terminal" role="button" tabindex="0">Open terminal</a>` : ''}</div></div>`;
  }

  /** The conversation is still loading: a quiet spinner and the shape of what comes (the design's skeleton lines). */
  function loadingRow() {
    return `<div class="loading-c" role="status" aria-label="Loading the conversation"><div class="loading-h"><span class="yx-spin" style="width:11px;height:11px"></span>Loading…</div>` +
      `<div class="skel" style="width:46%;margin-left:auto"></div><div class="skel" style="width:30%;margin-left:auto"></div>` +
      `<div class="skel" style="width:88%;margin-top:18px"></div><div class="skel" style="width:76%"></div><div class="skel" style="width:58%"></div></div>`;
  }
  function loadFailRow(row, ctx) {
    return `<div class="empty" role="alert"><b>Couldn't load this conversation</b><div>${esc(row.reason)}</div>` +
      `<div class="acts">${ctx.canOpenTerminal ? `<a class="lnk" data-act="open-terminal" role="button" tabindex="0">Open terminal</a>` : ''}</div></div>`;
  }

  function topRow(row) {
    if (row.loading) return `<div class="htop" role="status"><span class="yx-spin" style="width:10px;height:10px"></span>Loading earlier messages…</div>`;
    if (row.ver === 'more') return `<div class="htop"><a class="lnk" data-act="earlier" role="button" tabindex="0">Load earlier messages</a></div>`;
    return `<div class="htop"><span class="ln"></span><b>Start of conversation</b><span>${row.start ? '· ' + esc(fmtDate(row.start)) : ''}</span><span class="ln"></span></div>`;
  }

  function workingRow(row) {
    if (row.waiting) return `<div class="wait1" role="status"><span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>${esc(row.label)}</div>`;
    return `<div class="wk live"><div class="wk-h" role="status"><span class="lead"><span class="spin" aria-hidden="true"></span></span><span class="tick"><span class="still" title="${esc(row.label)}">${esc(row.label)}</span></span><span class="meta">${row.since ? `<span data-elapsed="${esc(row.since)}" data-fmt="clock"></span>` : ''}</span></div></div>`;
  }

  /** What a turn changed (design P1-07): "Edited N files +A −R" under the answer (the turn's summary,
   * drawn without reading anything); open, the files (status, path, +/−); a file open, its edits'
   * diffs inline and, with the file viewer, Open in Diff (the host's Changes view at that file). In
   * the surface view the list comes from the turn's runs with edits, read as heads when the card
   * opens, and a file's diffs from its edits' whole items, read when it opens (03.03 §8.1): until
   * then the card says Loading… under what it holds, or that the read failed, with Retry. */
  function changesHtml(row, ctx) {
    const k = P.changesTarget(row);
    const open = ctx.ui.isOpen('ev:' + k);
    const runs = row.runs || [];
    // Openable with files to list or runs to read them from.
    const can = row.files.length > 0 || runs.length > 0;
    const n = row.files_changed;
    const label = 'Edited ' + (n === 1 ? '1 file' : fmtNum(n) + ' files');
    let h = `<div class="chg" role="group" aria-label="${esc(label)}"><div class="hd"${can ? ` data-act="chg" data-target="${esc(k)}" role="button" tabindex="0" aria-expanded="${open}"` : ''}>` +
      `<span class="ki k-edit"></span><b>${esc(label)}</b><span><span class="yx-add">+${fmtNum(row.add || 0)}</span> <span class="yx-del">−${fmtNum(row.del || 0)}</span></span><span class="sp"></span>${can ? dis(open) : ''}</div>`;
    if (open && can) {
      h += '<div class="ls">' + row.files.map(f => {
        const fk = P.changesTarget(row, f.path);
        const fo = ctx.ui.isOpen('ev:' + fk);
        const name = esc(rel(f.path, ctx.cwd)) + (f.status === 'R' && f.move_to ? ' → ' + esc(rel(f.move_to, ctx.cwd)) : '');
        let x = `<div class="f${fo ? ' on' : ''}" data-act="chg" data-target="${esc(fk)}" role="button" tabindex="0" aria-expanded="${fo}"><span class="st2 ${f.status}">${f.status}</span><span class="d">${name}</span><span class="n"></span><span><span class="yx-add">+${fmtNum(f.added)}</span> <span class="yx-del">−${fmtNum(f.removed)}</span></span></div>`;
        if (fo) {
          const heads = [];
          x += f.parts.map(p => {
            const it = ctx.item(p.id);
            if (it && it.head) { heads.push(it.id); return ''; }
            const fd = it && it.display && (it.display.files || [])[p.idx];
            return fd ? diffHtml(fd, ctx, p.id + ':diff' + p.idx) : '';
          }).join('');
          // Edits held as heads: their diffs come with their whole items. Loading… only while one is being read; one
          // that failed, or that nothing reads (a read that ended and left it a head), could not be loaded: Retry.
          if (heads.length) {
            const busy = !!ctx.loads && heads.some(id => ctx.loads.busy(id));
            x += changesWait(row, ctx, (!!ctx.loads && heads.some(id => ctx.loads.failed(id))) || !busy, busy, 'the diff');
          }
          if (ctx.fileViewer) x += `<div class="acts2"><a class="lnk" data-act="chg-open" data-target="${esc(f.path)}" role="button" tabindex="0">Open in Diff</a></div>`;
        }
        return x;
      }).join('') + (ctx.loads ? changesWait(row, ctx, runs.some(id => ctx.loads.failed(id)), runs.some(id => ctx.loads.busy(id)), 'the files') : '') + '</div>';
    }
    return h + '</div>';
  }
  /** A read of the changes card's: failed (or nothing on its way for what is still missing), said with Retry (asks
   *  again what is not held and not being read); on its way, Loading…. */
  function changesWait(row, ctx, failed, busy, what) {
    if (failed) return `<div class="cw">Couldn't load ${what} · <a class="lnk" data-act="chg-retry" data-target="${esc(row.key)}" role="button" tabindex="0">Retry</a></div>`;
    return busy ? '<div class="cw" role="status">Loading…</div>' : '';
  }

  /**
   * A drawn changes card opened or closed (or a file in it) in place: its frame and head stay the
   * same elements, only the open state and the file list change, so the card never leaves the screen
   * while it is drawn again. False when the card is not there or its head says something else (the
   * caller draws the row afresh).
   */
  function patchChanges(el, row, ctx) {
    const card = el.querySelector(':scope > .chg');
    const hd = card && card.querySelector(':scope > .hd');
    if (!hd) return false;
    const tmp = el.ownerDocument.createElement('div');
    tmp.innerHTML = changesHtml(row, ctx);
    const next = tmp.firstElementChild, nhd = next && next.querySelector(':scope > .hd');
    const plain = h => h.outerHTML.replace(/ aria-expanded="(true|false)"/, '').replace('class="dis open"', 'class="dis"');
    if (!nhd || next.getAttribute('aria-label') !== card.getAttribute('aria-label') || plain(nhd) !== plain(hd)) return false;
    const open = nhd.getAttribute('aria-expanded');
    if (open != null) hd.setAttribute('aria-expanded', open);
    const dis = hd.querySelector('.dis');
    if (dis) dis.classList.toggle('open', open === 'true');
    const ls = card.querySelector(':scope > .ls'), nls = next.querySelector(':scope > .ls');
    if (ls && nls) ls.replaceWith(nls);
    else if (ls) ls.remove();
    else if (nls) card.appendChild(nls);
    return true;
  }

  /**
   * A drawn recap card (in `el`, laid out): its Show more / Show less shown only when the card
   * clamped to three lines leaves text out. An open card is measured clamped for the moment
   * (no frame is drawn in between).
   */
  function fitRecap(el) {
    const card = el.querySelector('.recap'), body = card && card.querySelector(':scope > .rc-t'), more = card && card.querySelector('.rc-more');
    if (!body || !more) return;
    const open = card.classList.contains('open');
    if (open) card.classList.remove('open');
    const cut = body.scrollHeight > body.clientHeight + 1;
    if (open) card.classList.add('open');
    if (more.hidden === cut) more.hidden = !cut;
  }

  function renderRow(row, ctx) {
    switch (row.type) {
      case 'changes': return changesHtml(row, ctx);
      case 'top': return topRow(row);
      case 'empty': return emptyRow(row, ctx);
      case 'loading': return loadingRow();
      case 'loadfail': return loadFailRow(row, ctx);
      case 'user': return userRow(row, ctx);
      case 'answer': return answerRow(row, ctx);
      case 'thinking': return thinkingHtml(row.item, ctx);
      case 'fold': return foldRow(row, ctx);
      case 'outcome': return outcomeRow(row);
      case 'origin': return originRow(row);
      case 'working': return workingRow(row);
      default: return eventRow(row, ctx);
    }
  }

  /** Text as a Markdown quote for the composer: each line after `> ` (an empty line `>`), then a blank line. */
  function quoteText(text) {
    const lines = String(text).replace(/\r\n?/g, '\n').replace(/^\n+|\s+$/g, '').split('\n');
    return lines.map(l => (l ? '> ' + l : '>')).join('\n') + '\n\n';
  }

  /** A diff in a request card: its first `lines` lines, Show N more lines for the rest. */
  function diffPreview(f, ctx, key, lines) { return diffHtml(f, ctx, key, lines); }

  const api = { renderRow, patchChanges, fitRecap, subagentEmpty, diagnosisHtml, imageRef, toolImages, imageList, answerBlocks, answerFooter, looksLikeMarkdown, copyHtml, USER_PREVIEW_LINES, USER_LONG_LINES, esc, fmtBytes, fmtTime, fmtDate, fmtClock, limitWords, fmtTokens, usageFacts, fmtNum, stepList, planNote, questionAnswers, questionEnding, toolFacts, mdBlocks, tierOf, lineCount, firstLine, bodyText, diffPreview, rel, linkTarget, linkHtml, linkifyText, herdrAddresses, quoteText };
  if (typeof module === 'object' && module.exports) module.exports = api;
  root.YahuiChatRender = api;
})(typeof globalThis !== 'undefined' ? globalThis : this);
