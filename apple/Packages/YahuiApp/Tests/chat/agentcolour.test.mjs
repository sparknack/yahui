// node --test apple/Packages/YahuiApp/Tests/chat/agentcolour.test.mjs
// An agent without its own colour (its grey slate read as
// disabled): `--agent` is `agent-generic` (tokens.json), at full opacity,
// clearly coloured (not the grey of secondary text or a disabled control)
// and readable on the page, in light and dark; Chromium and WebKit.
// Claude's colour is #cc7c5e, RGB (204, 124, 94), in light and dark.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const rgba = s => { const m = s.match(/[\d.]+/g).map(Number); return {r: m[0] / 255, g: m[1] / 255, b: m[2] / 255, a: m.length > 3 ? m[3] : 1}; };
const sat = c => { const mx = Math.max(c.r, c.g, c.b), mn = Math.min(c.r, c.g, c.b), l = (mx + mn) / 2; return mx === mn ? 0 : (mx - mn) / (1 - Math.abs(2 * l - 1)); };
const lum = c => { const f = x => x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b); };
const contrast = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: an agent without its own colour is drawn in an active colour, light and dark`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: [], turns: [], provider: 'opencode', agentName: 'OpenCode'});
      for (const theme of ['light', 'dark']) {
        const c = await t.page.evaluate(theme => {
          document.documentElement.dataset.theme = theme;
          const probe = v => { const el = document.createElement('i'); el.style.color = `var(${v})`; document.body.appendChild(el); const c = getComputedStyle(el).color; el.remove(); return c; };
          // The plate (tokens.json native-theme-tile-plate): white, and the lighter of the dark grounds.
          const ground = theme === 'light' ? 'rgb(255, 255, 255)' : 'rgb(43, 43, 48)';
          return {agent: probe('--agent'), generic: probe('--agent-generic'), secondary: probe('--secondary'), ground};
        }, theme);
        assert.equal(c.agent, c.generic, `${theme}: --agent is agent-generic`);
        const a = rgba(c.agent), s = rgba(c.secondary);
        assert.equal(a.a, 1, `${theme}: full opacity`);
        assert.ok(sat(a) >= 0.35, `${theme}: a colour, not a grey (saturation ${sat(a).toFixed(2)})`);
        assert.ok(sat(a) - sat(s) >= 0.25, `${theme}: apart from the secondary grey`);
        assert.ok(contrast(a, rgba(c.ground)) >= 4.5, `${theme}: readable on the plate`);
      }
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: Claude's colour is RGB (204, 124, 94), light and dark`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: [], turns: [], provider: 'claude', agentName: 'Claude Code'});
      for (const theme of ['light', 'dark']) {
        const c = await t.page.evaluate(theme => {
          document.documentElement.dataset.theme = theme;
          const probe = v => { const el = document.createElement('i'); el.style.color = `var(${v})`; document.body.appendChild(el); const c = getComputedStyle(el).color; el.remove(); return c; };
          return {agent: probe('--agent'), claude: probe('--agent-claude')};
        }, theme);
        assert.equal(c.claude, 'rgb(204, 124, 94)', `${theme}: --agent-claude`);
        assert.equal(c.agent, c.claude, `${theme}: a Claude pane's --agent is it`);
      }
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
