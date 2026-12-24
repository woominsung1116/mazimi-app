// A link to a benefit on a first, signed-out visit, and what the page says of itself.
// Mock-only: node scripts/check-benefit-link-web.mjs EXPORT_DIR
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { serveExport, launchBrowser, gotoApp, waitText, clickLabel } from './web-check-kit.mjs';

const dir = process.argv[2];
const PROGRAM = 'aaaaaaaa-1111-4111-8111-111111111111';
const TITLE = '2026년 청년 월세 링크 fixture';
const { origin, close } = await serveExport(dir);
let browser;
try {
  // What a search engine or a message preview reads, before any script runs.
  for (const file of ['index.html', 'login.html', '+not-found.html']) {
    const html = await readFile(join(dir, file), 'utf8');
    assert.match(html, /<html [^>]*lang="ko"/, file);
    assert.match(html, /<title[^>]*>마지미<\/title>/, file);
    assert.equal(html.match(/<title/g).length, 1, file);
    for (const tag of ['name="description"', 'property="og:title"', 'property="og:description"', 'property="og:image" content="http']) assert.ok(html.includes(tag), `${file}: ${tag}`);
  }
  assert.match(await readFile(join(dir, 'robots.txt'), 'utf8'), /^User-agent: \*$/m);

  browser = await launchBrowser();
  const errors = [];
  const visit = async path => {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
    await context.route('**/*', route => {
      const url = new URL(route.request().url());
      if (url.pathname.startsWith('/api/v1/')) {
        const found = url.pathname.endsWith(`/programs/${PROGRAM}`);
        if (url.pathname.includes('/auth/')) return route.fulfill({ status: 401, json: {} });
        return route.fulfill({ json: found ? { program: { id: PROGRAM, title: TITLE, program_type: 'policy', regions: [], program_status: 'active' } } : { items: [], total: 0 } });
      }
      return url.origin === origin ? route.continue() : route.abort();
    });
    const page = await context.newPage();
    page.on('pageerror', error => errors.push(error.message));
    await gotoApp(page, origin + path);
    return page;
  };
  const page = await visit(`/programs/${PROGRAM}`);
  await waitText(page, TITLE);
  assert.equal(new URL(page.url()).pathname, `/programs/${PROGRAM}`, 'the link leads to its benefit');
  await page.waitForFunction(title => document.title === `${title} | 마지미`, TITLE);
  // Back goes home, as for anyone who browses without an account.
  await clickLabel(page, '뒤로 가기', 'button');
  await page.waitForFunction(() => location.pathname === '/');
  await page.waitForFunction(() => document.title === '마지미');
  assert.equal(await page.getByText('소셜 계정으로 로그인').count(), 0);
  // Any other first visit still opens on login.
  const first = await visit('/');
  await waitText(first, '소셜 계정으로 로그인');
  assert.deepEqual(errors, []);
  console.log('ok: a benefit link opens its benefit on a first visit; the pages have a language, a title and a preview');
} finally {
  await browser?.close();
  await close();
}
