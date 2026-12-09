// node --test apple/Packages/YahuiApp/Tests/chat/gapretry.test.mjs
// Gaps and unsupported items (design P0-16 "History loading", P0-13
// "Unsupported content"), drawn when Settings shows items Yahui can't
// display: a gap the source marks `retryable` has Retry on its row while the
// capabilities list `agent.reread` (03.03 §8), which asks the host to read the
// record again (`retryGap {id}`); while asked it shows "Retrying…" and is
// disabled; when nothing was recovered it comes back with a short reason; a
// recovered gap stays "Retrying…" until the reset replaces it. A gap that is
// not retryable has none and says retrying will not help; without the
// capability there is no Retry either. An unsupported item has no Retry: its
// folded fallback line and read-only preview only. CONSTRUCTED items,
// Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

let pos = 0;
const it = (kind, extra) => Object.assign({id: kind[0] + (++pos), kind, position: String(pos * 256), revision: '1', turn_id: null, created_at: '2026-01-01T14:02:00Z'}, extra);
const items = () => {
  pos = 0;
  return [
    it('gap', {id: 'g1', reason: 'unreadable', bytes: 12288, records: 3, retryable: true}),
    it('gap', {id: 'g2', reason: 'missing', records: 1, retryable: false}),
    it('unsupported', {id: 'u1', label: 'custom:deploy-status', size: 120, preview: '{"a": 1}'}),
  ];
};
const CAN = {available: ['agent.reread']};

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: Retry on a retryable gap asks the host to read it again; none on other gaps or unsupported items`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: items(), turns: [], capabilities: CAN});
      await t.page.evaluate(() => yahuiChat.setMeta({showUnrenderable: true}));
      await t.frame();
      const retries = () => t.page.evaluate(() => [...document.querySelectorAll('#rows [data-act="retry-gap"]')].map(a => [a.dataset.target, a.textContent]));
      assert.deepEqual(await retries(), [['g1', 'Retry']], 'Retry only on the retryable gap');
      assert.equal(await t.page.locator('#rows .unk [data-act="retry-gap"]').count(), 0);
      await t.page.click('#rows [data-act="retry-gap"]');
      assert.deepEqual(t.posted.filter(m => m.type === 'retryGap'), [{type: 'retryGap', id: 'g1'}]);
      // Expanded: why, and whether retrying helps.
      await t.page.click('#rows .gap:has(.gap-retry) [data-act="ev"]');
      await t.frame();
      assert.match(await t.page.locator('#rows .yx-note').first().textContent(), /Retry reads it again\.$/);
      await t.page.click('#rows .gap:not(:has(.gap-retry)) [data-act="ev"]');
      await t.frame();
      assert.match(await t.page.locator('#rows .yx-note').last().textContent(), /Retrying will not help\.$/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: while a retry is asked the button shows progress and is disabled; a failure brings it back with a reason`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: items(), turns: [], capabilities: CAN});
      await t.page.evaluate(() => yahuiChat.setMeta({showUnrenderable: true}));
      await t.frame();
      const row = t.page.locator('#rows .gap:has(.gap-retry)');
      await t.page.click('#rows [data-act="retry-gap"]');
      await t.frame();
      // In flight: "Retrying…", disabled, no second request.
      const busy = row.locator('.gap-retry');
      assert.equal(await busy.textContent(), 'Retrying…');
      assert.equal(await busy.getAttribute('aria-disabled'), 'true');
      assert.equal(await row.locator('[data-act="retry-gap"]').count(), 0);
      await busy.click({force: true});
      assert.equal(t.posted.filter(m => m.type === 'retryGap').length, 1, 'no second request while one is asked');
      // Still unreadable: Retry is back, with the reason.
      await t.page.evaluate(() => yahuiChat.gapRetryResult('g1', {outcome: 'not_recovered', reason: 'still_unreadable', generation: 'g.0'}));
      await t.frame();
      assert.equal(await row.locator('.gap-why').textContent(), 'Still unreadable');
      assert.equal(await row.locator('[data-act="retry-gap"]').textContent(), 'Retry');
      // Asked again: the reason goes while it is asked.
      await t.page.click('#rows [data-act="retry-gap"]');
      await t.frame();
      assert.equal(await row.locator('.gap-why').count(), 0);
      assert.equal(t.posted.filter(m => m.type === 'retryGap').length, 2);
      // The host could not ask (null): a short reason as well.
      await t.page.evaluate(() => yahuiChat.gapRetryResult('g1', null));
      await t.frame();
      assert.equal(await row.locator('.gap-why').textContent(), "Couldn't reach the source");
      // Recovered: it stays "Retrying…" until the reset replaces the gap.
      await t.page.click('#rows [data-act="retry-gap"]');
      await t.page.evaluate(() => yahuiChat.gapRetryResult('g1', {outcome: 'recovered', generation: 'g.1'}));
      await t.frame();
      assert.equal(await row.locator('.gap-retry').textContent(), 'Retrying…');
      await load(t.page, {items: [it('user_message', {id: 'p1', blocks: [{type: 'text', body: {text: 'Recovered prompt'}}]})], turns: [], capabilities: CAN});
      await t.frame();
      assert.equal(await t.page.locator('#rows .gap').count(), 0);
      assert.match(await t.page.locator('#rows').textContent(), /Recovered prompt/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: without the agent.reread capability a retryable gap offers no Retry`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: items(), turns: [], capabilities: {available: ['prompt.submit']}});
      await t.page.evaluate(() => yahuiChat.setMeta({showUnrenderable: true}));
      await t.frame();
      assert.equal(await t.page.locator('#rows [data-act="retry-gap"]').count(), 0);
      await t.page.click('#rows .gap >> nth=0 >> [data-act="ev"]');
      await t.frame();
      assert.doesNotMatch(await t.page.locator('#rows .yx-note').first().textContent(), /Retry/);
      // The capability arrives: Retry appears.
      await t.page.evaluate(() => yahuiChat.apply({header: {capabilities: {available: ['agent.reread']}}}));
      await t.frame();
      assert.equal(await t.page.locator('#rows [data-act="retry-gap"]').count(), 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
