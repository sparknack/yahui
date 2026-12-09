/* Mermaid diagrams (render.js mermaidHtml), shared by the chat page and the
 * file viewer's Markdown preview (../Viewer). Mermaid (vendor/mermaid.min.js,
 * vendor/mermaid.LICENSE.md, beside this file) is loaded the first time a
 * page shows a diagram, never before; each diagram is drawn once per theme and
 * kept (a block drawn again, e.g. a row scrolled back into view, takes it from
 * the cache). Strict security (no scripts or links in labels). A block that
 * does not parse shows its source as a code block.
 *
 *   YahuiDiagrams.draw()     draws every `.mmd` not drawn yet
 *   YahuiDiagrams.redraw()   the theme changed: every diagram again, in its colours
 *   YahuiDiagrams.toggleSource(el)  `[data-act="mmd-source"]`: the source under the diagram, or hidden again
 */
(function () {
  'use strict';
  // Mermaid sits beside this script, wherever the page that loads it is.
  const base = (document.currentScript && document.currentScript.src) || location.href;
  const mermaidURL = new URL('vendor/mermaid.min.js', base).href;
  const mmd = { loading: null, theme: null, cache: new Map(), n: 0, busy: false, again: false };
  function loadMermaid() {
    if (!mmd.loading) {
      mmd.loading = new Promise((res, rej) => {
        const s = document.createElement('script');
        s.src = mermaidURL;
        s.onload = () => (window.mermaid ? res(window.mermaid) : rej(new Error('no mermaid')));
        s.onerror = () => rej(new Error('mermaid did not load'));
        document.head.appendChild(s);
      });
    }
    return mmd.loading;
  }
  function darkTheme() {
    const cs = getComputedStyle(document.documentElement).colorScheme || '';
    if (cs.trim() === 'dark') return true;
    if (cs.trim() === 'light') return false;
    return !!(window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches);
  }
  function failed(el) {
    el.dataset.state = 'failed';
    const src = el.querySelector('.mmd-src');
    el.replaceWith(Object.assign(src, { hidden: false }));
  }
  async function draw() {
    if (mmd.busy) { mmd.again = true; return; }
    const els = [...document.querySelectorAll('.mmd:not([data-state])')];
    if (!els.length) return;
    mmd.busy = true;
    try {
      let m;
      try { m = await loadMermaid(); } catch (e) { els.forEach(failed); return; }
      const theme = darkTheme() ? 'dark' : 'default';
      if (mmd.theme !== theme) {
        m.initialize({ startOnLoad: false, securityLevel: 'strict', theme, fontFamily: getComputedStyle(document.body).fontFamily });
        mmd.theme = theme;
      }
      for (const el of els) {
        if (!el.isConnected || el.dataset.state) continue;
        el.dataset.state = 'drawing';
        const src = el.dataset.src || '';
        const key = theme + '\n' + src;
        let svg = mmd.cache.get(key);
        if (svg === undefined) {
          const id = 'mmd' + (++mmd.n);
          try { svg = (await m.render(id, src)).svg; } catch (e) { svg = null; }
          // What Mermaid leaves in the document when it fails.
          for (const x of [document.getElementById(id), document.getElementById('d' + id)]) if (x && !x.closest('.mmd')) x.remove();
          mmd.cache.set(key, svg);
        }
        if (!el.isConnected) continue;
        if (svg == null) { failed(el); continue; }
        el.querySelector('.mmd-d').innerHTML = svg;
        el.dataset.state = 'ok';
      }
    } finally {
      mmd.busy = false;
      if (mmd.again) { mmd.again = false; draw(); }
    }
  }
  function redraw() {
    document.querySelectorAll('.mmd[data-state="ok"]').forEach(el => { el.removeAttribute('data-state'); });
    draw();
  }
  function toggleSource(el) {
    const box = el.closest('.mmd'), src = box && box.querySelector('.mmd-src');
    if (src) { src.hidden = !src.hidden; el.setAttribute('aria-expanded', String(!src.hidden)); el.textContent = src.hidden ? 'Source' : 'Hide Source'; }
  }
  if (window.matchMedia) {
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    (mq.addEventListener ? mq.addEventListener.bind(mq, 'change') : mq.addListener.bind(mq))(() => redraw());
  }
  window.YahuiDiagrams = { draw, redraw, toggleSource, darkTheme };
})();
