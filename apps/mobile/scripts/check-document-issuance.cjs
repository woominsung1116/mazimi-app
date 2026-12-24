// 서류 발급 → 보관함 (lib/documentIssuance.ts): official links only on the catalog's
// https hosts, the sheet tagged with the type the user started from and dated
// today, the sheet held open while it saves, and the pickers' plaintext cache
// copies deleted. No network.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const ts = require('typescript');
require.extensions['.ts'] = (module, filename) => module._compile(ts.transpileModule(fs.readFileSync(filename, 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true } }).outputText, filename);

const root = path.resolve(__dirname, '..');
const read = rel => fs.readFileSync(path.join(root, rel), 'utf8');
const issuance = require('../lib/documentIssuance.ts');
const { DOCUMENT_CATALOG } = require('../lib/documentReadiness.ts');
const { documentStatus } = require('../lib/detailStatus.ts');

test('URL allowlist: one host read the same way everywhere, exactly a catalog host', () => {
  const ok = [
    'https://www.gov.kr/mw/AA020InfoCappView.do?CappBizCD=13100000015',
    'https://efamily.scourt.go.kr/pt/PtFrrpApplrInfoInqW.do?menuFg=02',
    'https://WWW.GOV.KR/mw/',
    'https://www.gov.kr',
    'https://www.gov.kr?x=1',
    'https://www.gov.kr#top',
  ];
  for (const url of ok) assert.ok(issuance.isIssuanceUrl(url), url);
  const bad = [
    'http://www.gov.kr/mw/AA020InfoCappView.do',
    'https://www.gov.kr.example.com/',
    'https://example.com/?next=https://www.gov.kr/',
    'https://www.gov.kr@example.com/',
    'https://:evil.com/:@www.gov.kr/',
    'https://evil.com:@www.gov.kr/',
    'https://evil.com\\@www.gov.kr/',
    'https://www.gov.kr\\@evil.com/',
    'https://user:pw@www.gov.kr/',
    'https://www.gov.kr:8443/',
    'https://www.gov.kr./',
    'https://sub.www.gov.kr/',
    'https://gov.kr/',
    'https://www.hometax.go.kr/',
    'https://www.nhis.or.kr/',
    ' https://www.gov.kr/',
    'javascript:alert(1)',
    'data:text/html,hi',
    'intent://www.gov.kr#Intent;scheme=https;end',
    'www.gov.kr/mw/',
    '',
  ];
  for (const url of bad) assert.equal(issuance.isIssuanceUrl(url), false, url);
  assert.equal(issuance.httpsHost('https://www.gov.kr/x'), 'www.gov.kr');
  assert.equal(issuance.httpsHost('https://:evil.com/:@www.gov.kr/'), null);
  // Only the hosts the catalog links to, each used at least once.
  const catalogHosts = [...new Set(DOCUMENT_CATALOG.flatMap(e => e.issuer.url ? [new URL(e.issuer.url).hostname] : []))].sort();
  assert.deepEqual([...issuance.ISSUER_HOSTS].sort(), catalogHosts);
  assert.doesNotMatch(read('lib/documentIssuance.ts'), /new URL\(/, 'no runtime URL parser decides the host');
});

test('issuance targets come from the one catalog and pass the allowlist', () => {
  for (const entry of DOCUMENT_CATALOG) {
    const target = issuance.issuanceTarget(entry.type);
    if (entry.issuer.url) {
      assert.ok(target, `${entry.type} has an issuance page`);
      assert.equal(target.url, entry.issuer.url, 'no second list of links');
      assert.ok(issuance.isIssuanceUrl(target.url));
    } else assert.equal(target, null, entry.type);
  }
  for (const type of ['resident_register', 'family_relation', 'income_proof', 'health_insurance', 'disability_cert']) assert.ok(issuance.issuanceTarget(type), type);
  for (const type of ['enrollment_cert', 'leave_cert', 'graduation_cert', 'bank_statement', 'other']) assert.equal(issuance.issuanceTarget(type), null, type);
});

test('route param: only an issuable type opens the sheet', () => {
  assert.equal(issuance.issueParam('resident_register'), 'resident_register');
  assert.equal(issuance.issueParam('health_insurance'), 'health_insurance');
  for (const value of ['enrollment_cert', 'other', 'bogus', '', undefined, null, ['resident_register'], 1]) assert.equal(issuance.issueParam(value), null, String(value));
});

test('no suggested 유효기간: issuance sets only 발급일 today; readiness flags 90 days after issue', () => {
  const source = read('lib/documentIssuance.ts');
  assert.doesNotMatch(source, /DEFAULT_VALIDITY|defaultExpiry|addDays/);
  const screen = read('app/document-vault.tsx');
  assert.doesNotMatch(screen, /defaultExpiryDate/);
  assert.match(screen, /useState<string>\(\(\) => editing \? vaultDateOf\(editing\.expiresAt\) : ""\)/, 'a new sheet starts without a 유효기간');
  assert.match(screen, /function issueToday\(\) \{\s*setIssuedDate\(todayVaultDate\(\)\);\s*\}/, 'the link only dates the paper today');
});

test('import tagging: the sheet starts from the type the user came for, dated today, and saves through the one vault path', () => {
  const screen = read('app/document-vault.tsx');
  assert.match(screen, /const initialType = editing\?\.type \?\? preset \?\? "resident_register";/, 'a 서류 발급하기 sheet starts on its type');
  assert.match(screen, /useState<string>\(editing\?\.name \?\? \(receipt \|\| DOC_TYPE_CONFIG\[initialType\]\.label\)\)/, 'the receipt shortcut names a new receipt, ordinary imports use their type');
  assert.match(screen, /if\(receipt!=="1"\|\|issue\|\|!user\?\.id\)return;router\.setParams\(\{receipt:undefined,receiptProgram:undefined\}\);openSheet\(null,"other",receiptName\(user\.id,receiptProgram\)\)/);
  assert.match(screen, /if \(receipt && !pickedFile\) \{[^}]+return;/, 'a receipt always requires an attached file');
  assert.match(screen, /const type=issueParam\(issue\);if\(!type\|\|!user\?\.id\)return;router\.setParams\(\{issue:undefined\}\);openSheet\(null,type\)/, 'the route param opens the sheet once, for a signed-in member');
  assert.match(screen, /setPreset\(doc\?null:type\)/, 'an edit never takes a preset');
  assert.match(screen, /onPress=\{\(\) => \{ onIssue\(\); void openExternal\(target\.url, \{ source: 'vault', linkKind: 'issuer' \}\)/, 'the link opens the allowlisted page in the system browser');
  assert.match(screen, /const target = issuanceTarget\(type\);\s*if \(!target\) return null;/);
  assert.match(screen, /issuer\.url&&isIssuanceUrl\(issuer\.url\)\?void openExternal\(issuer\.url,/, 'the card link is checked too');
  // The masking check and the separate health consent still apply to an issued file.
  assert.match(screen, /const requiresMaskingConfirm = fileUnderNewType && !!RRN_MASKING_INFO\[selectedType\];/);
  assert.match(screen, /if\(file\)await storeVaultFile\(owner,/, 'the file is encrypted by storeVaultFile, nothing else writes it');
  for (const rel of ['app/document-vault.tsx', 'lib/documentIssuance.ts']) {
    const source = read(rel);
    assert.doesNotMatch(source, /react-native-webview|injectedJavaScript|fetch\(|downloadAsync|createDownloadResumable/, `${rel}: the app never loads, scripts or downloads the official site`);
  }
});

test('entry points: a missing or out-of-date issuable paper links to 서류 발급하기', () => {
  const now = new Date('2026-12-09T03:00:00Z');
  const vault = [{ id: 'a', type: 'income_proof', name: '소득', fileUri: 'file:///x/a.pdf.enc', mimeType: 'application/pdf', issuedAt: '2026-06-01T00:00:00Z', expiresAt: null, addedAt: '', note: null, encrypted: true },
    { id: 'b', type: 'family_relation', name: '가족', fileUri: 'file:///x/b.pdf.enc', mimeType: 'application/pdf', issuedAt: '2026-12-01T00:00:00Z', expiresAt: null, addedAt: '', note: null, encrypted: true }];
  const { rows } = documentStatus([
    { name: '주민등록등본', detail: '최근 3개월 이내' },
    { name: '소득금액증명', detail: '최근 1개월 이내 발급' },
    { name: '가족관계증명서', detail: '최근 3개월 이내' },
    { name: '재학증명서' },
    { name: '자기소개서' },
  ], vault, now);
  assert.deepEqual(rows.map(r => r.issue ?? null), ['resident_register', 'income_proof', null, null, null]);
  const detail = read('app/programs/[id].tsx');
  assert.match(detail, /\{row\?\.issue && <Tappable accessibilityRole="link" hitSlop=\{8\} onPress=\{\(\) => router\.push\(`\/document-vault\?issue=\$\{row\.issue\}`\)\}><LinkLabel>서류 발급하기<\/LinkLabel>/);
  const assistant = read('app/apply-assistant.tsx');
  assert.match(assistant, /const issue = found\?\.type && \(found\.status === 'missing' \|\| found\.status === 'stale'\) && issuanceTarget\(found\.type\) \? found\.type : null;/);
  assert.match(assistant, /\{issue \? <Pressable accessibilityRole="link" onPress=\{\(\) => \{ reachDocuments\(\); router\.push\(`\/document-vault\?issue=\$\{issue\}`\); \}\}[^\n]*\n\s*: \(task\.kind === 'document' \|\| task\.kind === 'documents_unknown'\) && <Pressable onPress=\{\(\) => \{ reachDocuments\(\); router\.push\('\/document-vault'\); \}\}/, 'one link per row: 서류 발급하기 replaces 서류 보관함 열기');
});

test('temp files: the pickers\' cache copies are deleted when the sheet closes; files outside the cache are never touched', async () => {
  const cache = 'file:///data/app/cache/';
  assert.ok(issuance.isAppTempCopy(`${cache}DocumentPicker/abc.pdf`, cache));
  assert.ok(issuance.isAppTempCopy(`${cache}ImagePicker/1.jpg`, cache));
  for (const uri of [`${cache}../files/vault/x.enc`, `${cache}a/%2E%2E/b`, `${cache}`, `${cache}a//b`, 'file:///data/app/files/vault/u/doc.pdf.enc', 'content://com.android.providers.downloads/document/1', 'file:///storage/emulated/0/Download/등본.pdf']) {
    assert.equal(issuance.isAppTempCopy(uri, cache), false, uri);
  }
  assert.equal(issuance.isAppTempCopy(`${cache}a.pdf`, null), false, 'no cache directory (web): nothing is deleted');

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'issuance-'));
  const cacheDir = `file://${dir}/cache/`;
  fs.mkdirSync(path.join(dir, 'cache', 'DocumentPicker'), { recursive: true });
  fs.mkdirSync(path.join(dir, 'Download'), { recursive: true });
  const picked = `${cacheDir}DocumentPicker/등본.pdf`;
  const page = `${cacheDir}ImageManipulator/2.jpg`;
  const own = `file://${dir}/Download/등본.pdf`;
  fs.writeFileSync(picked.replace('file://', ''), 'plain');
  fs.writeFileSync(own.replace('file://', ''), 'plain');
  const deletedUris = [];
  const shim = {
    cacheDirectory: cacheDir,
    deleteAsync: async (uri) => { deletedUris.push(uri); if (uri === page) throw new Error('already gone'); fs.rmSync(uri.replace('file://', ''), { force: true }); },
  };
  const count = await issuance.discardTempCopies([picked, picked, page, own], shim);
  assert.equal(count, 1);
  assert.deepEqual(deletedUris, [picked, page], 'each cache copy once, the user\'s own file never');
  assert.equal(fs.existsSync(picked.replace('file://', '')), false);
  assert.equal(fs.existsSync(own.replace('file://', '')), true);
  fs.rmSync(dir, { recursive: true, force: true });

  const screen = read('app/document-vault.tsx');
  assert.match(screen, /setScanRawUri\(keepTemp\(asset\.uri\)\)/, 'camera shots');
  assert.match(screen, /keepTemp\(processedUri\);/, 'scan previews');
  assert.match(screen, /setMorePages\(result\.assets\.slice\(1, MAX_PAGES\)\.map\(a => keepTemp\(a\.uri\)\)\)/, 'gallery pages');
  assert.equal((screen.match(/uri: keepTemp\(asset\.uri\),/g) ?? []).length, 2, 'gallery and file picker');
  assert.match(screen, /useEffect\(\(\) => \{ if \(!visible && !saving\.current\) discardTemps\(\); \}, \[visible\]\);/, 'deleted when the sheet closes, not while a save reads them');
  assert.match(screen, /useEffect\(\(\) => \(\) => \{ if \(!saving\.current\) discardTemps\(\); \}, \[\]\);/);
  assert.match(screen, /saving\.current = false;\s*setIsSaving\(false\);\s*\/\/[^\n]*\n\s*if \(!visibleNow\.current\) discardTemps\(\);/, 'a save that closed the sheet deletes the copies once it settles');
  // iOS reports the same container under /private/var and /var.
  assert.ok(issuance.isAppTempCopy('file:///private/var/mobile/Containers/Data/Application/X/Library/Caches/DocumentPicker/a.pdf', 'file:///var/mobile/Containers/Data/Application/X/Library/Caches/'));
  assert.ok(issuance.isAppTempCopy('file:///var/mobile/Containers/Data/Application/X/Library/Caches/ImagePicker/a.jpg', 'file:///private/var/mobile/Containers/Data/Application/X/Library/Caches/'));
  assert.equal(issuance.isAppTempCopy('file:///private/var/mobile/Containers/Data/Application/X/Documents/a.pdf', 'file:///var/mobile/Containers/Data/Application/X/Library/Caches/'), false);
  assert.equal(issuance.isAppTempCopy(`${cache}a\\..\\b`, cache), false);
  assert.deepEqual([...issuance.PICKER_CACHE_DIRS], ['DocumentPicker', 'ImagePicker', 'ImageManipulator']);
  assert.match(read('lib/vault.ts'), /for \(const dir of \["vault_tmp", \.\.\.PICKER_CACHE_DIRS\]\)/, 'the startup sweep removes what a closed sheet left');
});

test('the sheet cannot be closed while it saves', async () => {
  const screen = read('app/document-vault.tsx');
  assert.match(screen, /function handleClose\(\) \{\s*if \(saving\.current\) return;/, 'backdrop, back button and 취소 wait for the save');
  assert.match(screen, /onRequestClose=\{handleClose\}/);
  assert.match(screen, /<Pressable style=\{StyleSheet\.absoluteFill\} onPress=\{handleClose\}/);
  assert.match(screen, /saving\.current = true;\s*setIsSaving\(true\);/);

  // The order the screen relies on, run with the real cleanup: a close during the
  // save is ignored, the save's own close leaves the copy until the save settles.
  const deleted = [];
  const fsShim = { cacheDirectory: 'file:///c/', deleteAsync: async uri => { deleted.push(uri); } };
  const temps = new Set(['file:///c/DocumentPicker/a.pdf']);
  const saving = { current: false }, visibleNow = { current: true };
  const discardTemps = () => { const uris = [...temps]; temps.clear(); if (uris.length) return issuance.discardTempCopies(uris, fsShim); };
  const handleClose = () => { if (saving.current) return false; visibleNow.current = false; return true; };
  const onVisible = () => { if (!visibleNow.current && !saving.current) return discardTemps(); };
  saving.current = true;
  assert.equal(handleClose(), false, 'a backdrop tap mid-save does nothing');
  visibleNow.current = false; await onVisible(); // the save closes the sheet before it settles
  assert.deepEqual(deleted, [], 'the file the save reads is still there');
  saving.current = false; if (!visibleNow.current) await discardTemps();
  assert.deepEqual(deleted, ['file:///c/DocumentPicker/a.pdf']);
});
