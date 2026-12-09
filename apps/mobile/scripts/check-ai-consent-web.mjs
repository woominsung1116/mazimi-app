// Browser check of AI 비서 대화 학습 동의 on the web export (policy decision 2026-12-09 §3):
// the popup on entering the 비서, its detail screen, the choice it sends, no popup once
// decided, and the 마이페이지 toggle. All API calls are mocked; nothing leaves the page.
// node scripts/check-ai-consent-web.mjs EXPORT_DIR
import assert from 'node:assert/strict';
import { mkdtemp } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { serveExport, launchBrowser, gotoApp, waitText as waitFor, clickText } from './web-check-kit.mjs';

const TITLE = '더 똑똑해지는 마지미 비서';
const output = await mkdtemp(join(tmpdir(), 'mazimi-ai-consent-'));
const { origin, close } = await serveExport(process.argv[2] ?? '../../releases/mobile-figma');
let browser;
try {
  browser = await launchBrowser();
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 1, isMobile: true });
  const page = await context.newPage(); const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  const evaluate = expression => page.evaluate(expression);
  const waitText = text => waitFor(page, text);
  const hasText = text => evaluate(`document.body.innerText.includes(${JSON.stringify(text)})`);
  await context.addInitScript({ content: `
    localStorage.setItem('mazimi_consent_v1', JSON.stringify({required:{termsAgreed:true,privacyAgreed:true,agreedAt:'2026-12-08',termsVersion:'2026-12-08',privacyVersion:'2026-12-08'},healthInsurance:{agreed:false}}));
    sessionStorage.setItem('mazimi_auth_token','fixture-only-token');
    const stored = JSON.parse(sessionStorage.getItem('__consent') || 'null');
    window.__puts = JSON.parse(sessionStorage.getItem('__puts') || '[]');
    const view = c => ({ status: c?.status ?? null, version: c?.version ?? null, decided_at: c ? '2026-12-09T00:00:00Z' : null, current_version: 1, available: true,
      training: c?.status === 'granted', ask: !c || (c.status === 'deferred' && !!c.due) });
    let consent = stored;
    const nativeFetch = window.fetch.bind(window);
    window.fetch = async (url, options = {}) => {
      const path = String(url);
      if (!path.includes('/api/v1/')) { if (new URL(path, location.href).origin !== location.origin) throw new Error('External network disabled'); return nativeFetch(url, options); }
      let body = { items: [], total: 0, unread: 0 };
      if (path.endsWith('/auth/me')) body = { id: 'fixture-user', nickname: '테스트 사용자', role: 'user' };
      if (path.endsWith('/assistant/agent')) body = { enabled: true, model_planner_available: false, retention: { months: 12 }, retention_days: 366, run_timeout_secs: 60, goals: [{ kind: 'find', goal: '받을 수 있는 혜택 찾아줘', needs_program: false }] };
      if (path.endsWith('/my/ai-training-consent')) {
        if (options.method === 'PUT') {
          const decision = JSON.parse(options.body); window.__puts.push(decision); sessionStorage.setItem('__puts', JSON.stringify(window.__puts));
          consent = { status: decision.status, version: decision.version }; sessionStorage.setItem('__consent', JSON.stringify(consent));
        }
        body = view(consent);
      }
      return new Response(JSON.stringify(body), { status: 200, headers: { 'Content-Type': 'application/json' } });
    };
  ` });

  // Undecided: the popup on entry, with the policy's copy and buttons.
  await gotoApp(page, `${origin}/agent`);
  await waitText(TITLE);
  for (const text of ['더 정확한 혜택 추천을 위해 대화 내용을 AI 비서 모델 학습에 활용해도 될까요?', '동의하지 않아도 모든 기능을 이용할 수 있으며, 설정의 AI 비서 학습 데이터 활용에서 언제든 변경할 수 있어요.', '개인정보 활용 상세 안내', '허용하기', '나중에 결정하기', '허용하지 않기'])
    assert.ok(await hasText(text), text);
  const deny = await page.locator('[role="button"]').filter({ hasText: /^\s*허용하지 않기\s*$/ }).boundingBox();
  assert.ok(deny && deny.height >= 44, `허용하지 않기 target ${deny?.height}`);
  await page.screenshot({ path: join(output, 'popup.png') });

  // The detail link opens a real screen; coming back shows the popup again, still undecided.
  await clickText(page, '개인정보 활용 상세 안내', 'link');
  await waitText('철회 방법'); await waitText('외부 AI 업체');
  // The popup fades out (Modal animationType fade) while the detail screen is on top.
  await page.waitForFunction(t => !document.body.innerText.includes(t), TITLE, { timeout: 5_000 });
  await page.screenshot({ path: join(output, 'detail.png'), fullPage: true });
  await page.goBack(); await waitText(TITLE);
  assert.deepEqual(await evaluate('window.__puts'), []);

  // 허용하지 않기: one PUT, popup gone, not shown on the next entry.
  await clickText(page, '허용하지 않기');
  await page.waitForFunction(t => !document.body.innerText.includes(t), TITLE);
  assert.deepEqual(await evaluate('window.__puts'), [{ status: 'denied', version: 1, source: 'popup' }]);
  await gotoApp(page, `${origin}/agent`); await waitText('무엇을 맡길까요?');
  assert.equal(await hasText(TITLE), false, 'asked again after 허용하지 않기');

  // 마이페이지: turning it on shows the same popup; only 허용하기 grants. Off withdraws at once.
  await gotoApp(page, `${origin}/profile`); await waitText('AI 비서 학습 데이터 활용');
  const toggle = page.locator('[role="switch"][aria-label="AI 비서 학습 데이터 활용"]');
  const checked = () => evaluate(`document.querySelector('[role="switch"][aria-label="AI 비서 학습 데이터 활용"]')?.getAttribute('aria-checked')`);
  assert.equal(await checked(), 'false');
  await toggle.click(); await waitText(TITLE);
  await clickText(page, '나중에 결정하기');
  await page.waitForFunction(t => !document.body.innerText.includes(t), TITLE);
  assert.equal((await evaluate('window.__puts')).length, 1, '나중에 결정하기 from settings changes nothing');
  assert.equal(await checked(), 'false');
  await toggle.click(); await waitText(TITLE);
  await clickText(page, '허용하기'); await page.waitForFunction(() => window.__puts.length === 2);
  await page.waitForFunction(t => !document.body.innerText.includes(t), TITLE);
  await page.waitForFunction(() => document.querySelector('[role="switch"][aria-label="AI 비서 학습 데이터 활용"]')?.getAttribute('aria-checked') === 'true');
  await toggle.click(); await page.waitForFunction(() => window.__puts.length === 3);
  assert.equal(await hasText(TITLE), false, 'turning off asks nothing');
  assert.deepEqual((await evaluate('window.__puts')).slice(1), [{ status: 'granted', version: 1, source: 'settings' }, { status: 'withdrawn', version: 1, source: 'settings' }]);
  assert.deepEqual(errors, []);
  console.log(JSON.stringify({ passed: true, checks: ['popup on entry', 'policy copy and order', 'deny target', 'detail screen', 'deny sent once', 'not asked again', 'settings on asks first, grants only on allow', 'settings off withdraws'], screenshots: [join(output, 'popup.png'), join(output, 'detail.png')] }));
} finally {
  await browser?.close(); await close();
}
