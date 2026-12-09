// The PDF renderer (서류 보기, 서류 작성 도우미 미리보기) runs pdf.js shipped with the
// app: no network request, the pinned build byte-for-byte, Korean character maps
// from the app, and a password asked for a protected PDF and kept for that view only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');

const root = path.resolve(__dirname, '..');
const read = rel => fs.readFileSync(path.join(root, rel), 'utf8');
const sri = rel => `sha384-${crypto.createHash('sha384').update(fs.readFileSync(path.join(root, rel))).digest('base64')}`;

test('pdf.js ships with the app, byte-identical to the pinned 3.11.174 build', () => {
  // The subresource-integrity values the renderer pinned when it loaded these from the CDN.
  assert.equal(sri('assets/pdfjs/pdf.min.pdfjs'), 'sha384-/1qUCSGwTur9vjf/z9lmu/eCUYbpOTgSjmpbMQZ1/CtX2v/WcAIKqRv+U1DUCG6e');
  assert.equal(sri('assets/pdfjs/pdf.worker.min.pdfjs'), 'sha384-SnzOobpRMLXZ52iJvZm/C0fYw0OQemTXzTjIsdsfMcrCtCEe9qgzxTd3RSklO5x2');
  assert.match(read('assets/pdfjs/LICENSE'), /Apache License/);
  assert.match(read('components/formFill/pdfjsAssets.ts'), /export const PDFJS_VERSION = '3\.11\.174';/);
  const metro = read('metro.config.js');
  assert.match(metro, /config\.resolver\.assetExts\.push\("pdfjs", "bcmap"\);/, 'read as files, never bundled as code');
});

test('character maps: every bundled file is listed, every listed one exists, Korean only', () => {
  const files = fs.readdirSync(path.join(root, 'assets/pdfjs/cmaps')).filter(f => f.endsWith('.bcmap')).map(f => f.replace(/\.bcmap$/, '')).sort();
  const source = read('components/formFill/pdfjsAssets.ts');
  const listed = [...source.matchAll(/'([A-Za-z0-9-]+)': require\('@\/assets\/pdfjs\/cmaps\/\1\.bcmap'\)/g)].map(m => m[1]).sort();
  assert.deepEqual(listed, files);
  assert.ok(files.includes('UniKS-UCS2-H') && files.includes('Adobe-Korea1-2'));
  for (const name of files) assert.match(name, /KSC|UniKS|Korea1/, name);
  assert.match(source, /Object\.prototype\.hasOwnProperty\.call\(PDFJS_CMAPS, name\)/, 'a name the page sends is looked up, never used as a path');
});

test('the renderer page makes no network request', () => {
  const renderer = read('components/formFill/PdfRenderer.tsx');
  assert.doesNotMatch(renderer, /https?:\/\//, 'no URL in the renderer');
  assert.doesNotMatch(renderer, /jsdelivr|cMapUrl|connect-src/i);
  assert.match(renderer, /const CSP = "default-src 'none'; script-src 'unsafe-inline'; img-src data: blob:; style-src 'unsafe-inline'; font-src data: blob:; worker-src blob:; form-action 'none'; base-uri 'none'";/);
  assert.match(renderer, /CMapReaderFactory: AppCMapReader, useWorkerFetch: false/, 'character maps come from the app');
  assert.match(renderer, /onShouldStartLoadWithRequest=\{request => request\.url === 'about:blank'\}/);
  assert.match(renderer, /replace\(\/<\\\/\(script\)\/gi/, 'inlined script text cannot close its element');
  for (const rel of ['app/privacy-policy.tsx', 'app/vault-viewer.tsx', 'app/form-fill.tsx']) assert.doesNotMatch(read(rel), /jsdelivr/i, rel);
});

test('password-protected PDFs: asked in the Figma pop-up, used for this view only, cancel falls back to 저장·공유', () => {
  const renderer = read('components/formFill/PdfRenderer.tsx');
  assert.match(renderer, /task\.onPassword = \(update, reason\) =>/);
  assert.match(renderer, /incorrect: reason === pdfjsLib\.PasswordResponses\.INCORRECT_PASSWORD/);
  assert.match(renderer, /if \(onPassword\) onPassword\(job\.id, message\.incorrect === true, answer\); else answer\(null\);/, 'the form helper (no prompt) stops instead of waiting');
  assert.match(renderer, /cancelPassword = \(\) => \{ task\.destroy\(\); post\(\{ type: 'error', job, message: 'password_cancelled' \}\); \};/);
  const viewer = read('app/vault-viewer.tsx');
  assert.match(viewer, /onPassword=\{onPassword\}/);
  assert.match(viewer, /const MAX_PASSWORD_TRIES = 3;/);
  assert.match(viewer, /if \(wrongPasswords\.current >= MAX_PASSWORD_TRIES\) \{ answer\(null\); return; \}/);
  assert.match(viewer, /onConfirm: password => answer\(password\), onCancel: \(\) => answer\(null\)/);
  const dialog = read('components/ConfirmDialog.tsx');
  assert.match(dialog, /secureTextEntry autoFocus accessibilityLabel=\{request\.input\.label\}/);
  assert.match(dialog, /autoComplete="off" textContentType="none" importantForAutofill="no"/, 'never offered to a password manager');
  assert.match(dialog, /useEffect\(\(\) => \{ setValue\(""\); \}, \[request\]\);/, 'cleared for every request');
  for (const rel of ['components/formFill/PdfRenderer.tsx', 'app/vault-viewer.tsx', 'components/ConfirmDialog.tsx']) {
    const source = read(rel);
    assert.doesNotMatch(source, /console\.|logger|AsyncStorage|SecureStore|setItem/, `${rel}: the password is never logged or stored`);
  }
});

test('the shipped pdf.js asks for the password, takes a wrong then right one, and stops on cancel', async () => {
  // One blank page, user password "1234" (AES-128). Inline: the repo ignores *.pdf.
  const fixture = Buffer.from('JVBERi0xLjMKJeLjz9MKMSAwIG9iago8PAovUHJvZHVjZXIgPDlkYjQ5YTM5YjhmZTE2M2MwZmJkMDc0NWFkOTczNDQwMTRhOWE4MzA3MjUzZDE5YzAxNWZiNmYxNWFhZTY1NWI+Cj4+CmVuZG9iagoyIDAgb2JqCjw8Ci9UeXBlIC9QYWdlcwovQ291bnQgMQovS2lkcyBbIDQgMCBSIF0KPj4KZW5kb2JqCjMgMCBvYmoKPDwKL1R5cGUgL0NhdGFsb2cKL1BhZ2VzIDIgMCBSCj4+CmVuZG9iago0IDAgb2JqCjw8Ci9UeXBlIC9QYWdlCi9SZXNvdXJjZXMgPDwKPj4KL01lZGlhQm94IFsgMC4wIDAuMCAyMDAgMjAwIF0KL1BhcmVudCAyIDAgUgo+PgplbmRvYmoKNSAwIG9iago8PAovViA0Ci9SIDQKL0xlbmd0aCAxMjgKL1AgNDI5NDk2NzI5MgovRmlsdGVyIC9TdGFuZGFyZAovTyA8NmUzNTg2NjNlNmU4MTdiNDFlNTZiYWIyZmZjNjQ3MmZkZjcxMTM4MTNiYmViNWNmNmNjMjFiYjQxNDRkNzQ4Yj4KL1UgPGQzYzYyZDZhMGZlYjgzOGIyYmE4ZWE1MTJlZTAxYjkyMjhiZjRlNWU0ZTc1OGE0MTY0MDA0ZTU2ZmZmYTAxMDg+Ci9DRiA8PAovU3RkQ0YgPDwKL0F1dGhFdmVudCAvRG9jT3BlbgovQ0ZNIC9BRVNWMgovTGVuZ3RoIDE2Cj4+Cj4+Ci9TdG1GIC9TdGRDRgovU3RyRiAvU3RkQ0YKPj4KZW5kb2JqCnhyZWYKMCA2CjAwMDAwMDAwMDAgNjU1MzUgZiAKMDAwMDAwMDAxNSAwMDAwMCBuIAowMDAwMDAwMTEzIDAwMDAwIG4gCjAwMDAwMDAxNzIgMDAwMDAgbiAKMDAwMDAwMDIyMSAwMDAwMCBuIAowMDAwMDAwMzE1IDAwMDAwIG4gCnRyYWlsZXIKPDwKL1NpemUgNgovUm9vdCAzIDAgUgovSW5mbyAxIDAgUgovSUQgWyA8NDQzMzY0MDEzOGZmN2RiY2YzNTViZDg4MmM2NmRmNDk+IDw0NDMzNjQwMTM4ZmY3ZGJjZjM1NWJkODgyYzY2ZGY0OT4gXQovRW5jcnlwdCA1IDAgUgo+PgpzdGFydHhyZWYKNjIyCiUlRU9GCg==', 'base64');
  const vm = require('node:vm');
  const ctx = { console: { log() {}, warn() {}, error() {} }, setTimeout, clearTimeout, queueMicrotask, structuredClone, URL, TextDecoder, TextEncoder };
  ctx.globalThis = ctx; ctx.window = ctx; vm.createContext(ctx);
  vm.runInContext(read('assets/pdfjs/pdf.worker.min.pdfjs'), ctx);
  vm.runInContext(read('assets/pdfjs/pdf.min.pdfjs'), ctx);
  const lib = ctx.pdfjsLib;
  // The same options as the renderer page.
  class AppCMapReader { fetch() { return Promise.reject(new Error('unused')); } }
  async function open(answers) {
    const log = [];
    const task = lib.getDocument({ data: new Uint8Array(fixture), isEvalSupported: false, enableXfa: false, CMapReaderFactory: AppCMapReader, useWorkerFetch: false, stopAtErrors: false });
    task.onPassword = (update, reason) => {
      log.push(reason === lib.PasswordResponses.INCORRECT_PASSWORD ? 'incorrect' : 'need');
      const answer = answers.shift();
      if (typeof answer === 'string') update(answer); else { task.destroy(); log.push('cancelled'); }
    };
    try { const doc = await task.promise; log.push(`pages=${doc.numPages}`); await doc.destroy(); } catch (e) { log.push(e.name); }
    return log.join(',');
  }
  assert.equal(await open(['1234']), 'need,pages=1');
  assert.equal(await open(['0000', '1234']), 'need,incorrect,pages=1');
  assert.equal(await open([null]), 'need,cancelled,PasswordException', 'the page treats this exception as already reported');
});
