// 서류 보관함에 넣기 (detail card) and 보관함에 저장 (서류 작성 도우미): the shipped
// lib/vault.ts with the real lib/crypto.ts and lib/formFill/device.ts, over a
// file-system shim on a temp directory. No network: downloads come from a fixture map.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const Module = require('node:module');
const nodeCrypto = require('node:crypto');
const ts = require('typescript');
require.extensions['.ts'] = (module, filename) => module._compile(ts.transpileModule(fs.readFileSync(filename, 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true } }).outputText, filename);

const root = path.resolve(__dirname, '..');
const read = rel => fs.readFileSync(path.join(root, rel), 'utf8');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'form-to-vault-'));
const local = uri => uri.replace(/^file:\/\//, '');
const platform = { OS: 'ios' };
const storage = new Map();
const secure = new Map();
const downloads = new Map(); // url -> { status, body }
const calls = { download: [] };
const failures = { setItem: false, write: false };
const CHUNK = 1024 * 1024;
const download = { chunks: 0, cancelled: false, hideLength: false };
const fsShim = {
  EncodingType: { Base64: 'base64' },
  get documentDirectory() { return platform.OS === 'web' ? null : `file://${dir}/docs/`; },
  get cacheDirectory() { return platform.OS === 'web' ? null : `file://${dir}/cache/`; },
  readAsStringAsync: async u => fs.readFileSync(local(u)).toString('base64'),
  writeAsStringAsync: async (u, d) => { if (failures.slowWrite) await new Promise(r => setTimeout(r, failures.slowWrite)); if (failures.write) throw new Error('disk full'); fs.writeFileSync(local(u), Buffer.from(d, 'base64')); },
  getInfoAsync: async u => { const p = local(u); return fs.existsSync(p) ? { exists: true, size: fs.statSync(p).size } : { exists: false }; },
  makeDirectoryAsync: async u => { fs.mkdirSync(local(u), { recursive: true }); },
  // The vault never copies a plaintext file anywhere: every write encrypts from memory.
  copyAsync: async () => { throw new Error('copyAsync must not be used by the vault'); },
  deleteAsync: async u => { if (failures.deleteMatch && u.includes(failures.deleteMatch)) throw new Error('busy'); fs.rmSync(local(u), { recursive: true, force: true }); },
  // Streams the body in 1 MiB chunks with progress callbacks, as the native task does;
  // cancelAsync stops it and downloadAsync then resolves undefined.
  createDownloadResumable: (url, target, _options, callback) => {
    let cancelled = false;
    return {
      cancelAsync: async () => { cancelled = true; download.cancelled = true; },
      downloadAsync: async () => {
        calls.download.push(url);
        if (download.gate) await download.gate;
        const hit = downloads.get(url);
        if (!hit) return { status: 404, uri: target, headers: {} };
        fs.mkdirSync(path.dirname(local(target)), { recursive: true });
        fs.writeFileSync(local(target), Buffer.alloc(0));
        const expected = download.hideLength ? -1 : hit.body.length;
        for (let at = 0; at < hit.body.length; at += CHUNK) {
          if (cancelled) return undefined;
          fs.appendFileSync(local(target), hit.body.subarray(at, at + CHUNK));
          download.chunks++;
          callback?.({ totalBytesWritten: Math.min(at + CHUNK, hit.body.length), totalBytesExpectedToWrite: expected });
          await new Promise(r => setImmediate(r));
        }
        return cancelled ? undefined : { status: hit.status ?? 200, uri: target, headers: {} };
      },
    };
  },
  readDirectoryAsync: async u => fs.readdirSync(local(u)),
};
// The API the 서류 준비 알림 reads (public programme data only). `calls` counts reads.
const auth = { user: null };
const apiState = { prefs: { deadline: true }, saved: [], alerts: {}, applications: [], programs: {}, fail: false, calls: 0, read: [] };
const apiRead = (name, fn) => async (...args) => { apiState.calls++; apiState.read.push([name, ...args].join(' ')); if (apiState.fail) throw new Error('offline'); return fn(...args); };
const shims = {
  'react-native': { Platform: platform },
  'expo-crypto': {
    CryptoDigestAlgorithm: { SHA256: 'SHA-256' }, CryptoEncoding: { HEX: 'hex', BASE64: 'base64' },
    getRandomBytes: n => new Uint8Array(nodeCrypto.randomBytes(n)),
    digestStringAsync: async (_a, s, o) => nodeCrypto.createHash('sha256').update(s, 'utf8').digest(o?.encoding === 'base64' ? 'base64' : 'hex'),
    digest: async (_a, data) => { if (!ArrayBuffer.isView(data)) throw new TypeError('NotTypedArrayException'); const out = nodeCrypto.createHash('sha256').update(Buffer.from(data.buffer, data.byteOffset, data.byteLength)).digest(); return out.buffer.slice(out.byteOffset, out.byteOffset + out.byteLength); },
  },
  'expo-secure-store': { getItemAsync: async k => secure.get(k) ?? null, setItemAsync: async (k, v) => { secure.set(k, v); }, deleteItemAsync: async k => { secure.delete(k); }, WHEN_UNLOCKED_THIS_DEVICE_ONLY: 'WHEN_UNLOCKED_THIS_DEVICE_ONLY' },
  'expo-file-system/legacy': fsShim,
  'expo-sharing': { isAvailableAsync: async () => true, shareAsync: async () => {} },
  'expo-asset': { Asset: { fromModule: () => ({ downloadAsync: async () => {}, localUri: null }) } },
  '@react-native-async-storage/async-storage': { __esModule: true, default: {
    getItem: async k => storage.get(k) ?? null,
    setItem: async (k, v) => { if (storage.hang) await new Promise(r => setTimeout(r, 120)); if (failures.setItem) throw new Error('quota'); storage.set(k, v); },
    removeItem: async k => { if (storage.hangRemove) await new Promise(r => setTimeout(r, 120)); storage.delete(k); },
  } },
  '@tanstack/react-query': { useQuery: () => ({ data: [] }) },
  '@/store/auth': { useAuthStore: Object.assign(() => undefined, { getState: () => ({ user: auth.user }) }) },
  // 유효기간 알림 (lib/vaultReminders.ts): the OS schedule, as a list.
  'expo-notifications': {
    getAllScheduledNotificationsAsync: async () => notif.scheduled.map(n => ({ identifier: n.id, content: { data: n.data } })),
    cancelScheduledNotificationAsync: async id => { notif.scheduled = notif.scheduled.filter(n => n.id !== id); },
    getPermissionsAsync: async () => ({ status: notif.status }),
  },
  './api': {
    displayTitle: p => p.title,
    api: {
      getNotificationPreferences: apiRead('getNotificationPreferences', () => apiState.prefs),
      getSaved: apiRead('getSaved', () => ({ items: apiState.saved })),
      getMyApplications: apiRead('getMyApplications', () => ({ items: apiState.applications })),
      getAlertPreference: apiRead('getAlertPreference', id => ({ program_id: id, enabled: !!apiState.alerts[id] })),
      getProgram: apiRead('getProgram', id => apiState.programs[id]),
    },
  },
  './notifications': { scheduleLocalNotification: async (title, body, data, date) => { const id = `n${++notif.seq}`; notif.scheduled.push({ id, title, body, data, date }); return id; } },
};
const notif = { scheduled: [], status: 'granted', seq: 0 };
const load = Module._load;
Module._load = function (request, ...rest) { return shims[request] ?? load.call(this, request, ...rest); };
const V = { ...require('../lib/vault.ts'), ...require('../lib/vaultSave.ts') };
const C = require('../lib/crypto.ts');

const USER = '11111111-2222-4333-8444-555555555555';
const PROGRAM = { id: 'aaaaaaaa-1111-4111-8111-111111111111', title: '2026 부산 청년 월세 지원' };
const MAGIC = { pdf: Buffer.from('%PDF-1.7\n'), hwp: Buffer.from([0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]), hwpx: Buffer.from([0x50, 0x4b, 0x03, 0x04]) };
const sha = b => nodeCrypto.createHash('sha256').update(b).digest('hex');
let seq = 0;
function official(format = 'pdf', over = {}) {
  const body = Buffer.concat([MAGIC[format], nodeCrypto.randomBytes(2048)]);
  const id = `bbbbbbbb-2222-4222-8222-${String(++seq).padStart(12, '0')}`;
  const url = `https://official.example.org/forms/${id}.${format}`;
  downloads.set(url, { body });
  return { body, resource: { id, url, label: '신청서', file_format: format, byte_size: body.length, content_hash: sha(body), ...over } };
}
function files(sub) {
  const out = [];
  const walk = p => { if (!fs.existsSync(p)) return; for (const e of fs.readdirSync(p, { withFileTypes: true })) { const f = path.join(p, e.name); if (e.isDirectory()) walk(f); else out.push(f); } };
  walk(path.join(dir, sub));
  return out;
}
const docs = async () => V.loadVaultDocuments(USER);
const reset = () => { V.vaultWriteTimeout.ms = 90_000; storage.hang = false; storage.hangRemove = false; download.chunks = 0; download.cancelled = false; download.hideLength = false; download.gate = null; storage.clear(); fs.rmSync(path.join(dir, 'docs'), { recursive: true, force: true }); fs.rmSync(path.join(dir, 'cache'), { recursive: true, force: true }); calls.download.length = 0; platform.OS = 'ios'; failures.setItem = failures.write = false; failures.slowWrite = 0; };
const rejectsWith = (promise, problem) => assert.rejects(promise, e => e instanceof V.VaultSaveError && e.problem === problem, problem);

test('a reviewed official form is stored encrypted only, named "<title> – <label>", with its source', async () => {
  reset();
  const { body, resource } = official('pdf');
  const doc = await V.saveOfficialForm(USER, PROGRAM, resource);
  assert.equal(doc.name, '2026 부산 청년 월세 지원 – 신청서');
  assert.equal(doc.type, 'other', 'an existing type: no new vault tab');
  assert.equal(doc.encrypted, true);
  assert.equal(doc.mimeType, 'application/pdf');
  assert.deepEqual(doc.source, { kind: 'official_form', programId: PROGRAM.id, resourceId: resource.id, contentHash: resource.content_hash });
  assert.deepEqual((await docs()).map(d => d.id), [doc.id]);
  const stored = files('docs');
  assert.deepEqual(stored.map(f => path.basename(f)), [`${doc.id}.pdf.enc`], 'only ciphertext in the vault directory');
  const cipher = fs.readFileSync(stored[0]);
  assert.equal(cipher.subarray(0, 4).toString('latin1'), 'MV2H');
  assert.equal(cipher.includes(body.subarray(0, 64)), false, 'no plaintext run in the stored file');
  assert.deepEqual(files('cache'), [], 'the download temp file is gone');
  const plain = await C.decryptFile(doc.fileUri, await C.generateEncryptionKey(USER));
  assert.equal(Buffer.compare(fs.readFileSync(local(plain)), body), 0, 'decrypts to the reviewed file');
});

test('hash mismatch or a missing hash: nothing is saved', async () => {
  reset();
  const { resource } = official('pdf');
  downloads.set(resource.url, { body: Buffer.concat([MAGIC.pdf, Buffer.from('agency replaced the form')]) });
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, { ...resource, byte_size: null }), 'unverified');
  for (const content_hash of [null, '', 'hash1', 'z'.repeat(64)]) await rejectsWith(V.saveOfficialForm(USER, PROGRAM, { ...resource, content_hash }), 'unverified');
  assert.equal(calls.download.length, 1, 'a missing or malformed hash is refused before any download');
  assert.deepEqual(await docs(), []);
  assert.deepEqual(files('docs'), []);
  assert.deepEqual(files('cache'), []);
  // The size the server recorded must match too.
  const other = official('pdf');
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, { ...other.resource, byte_size: other.body.length + 1 }), 'unverified');
  assert.deepEqual(await docs(), []);
});

test('8 MiB cap: refused from the declared size before downloading, and from the bytes', async () => {
  reset();
  const { resource } = official('pdf');
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, { ...resource, byte_size: 8 * 1024 * 1024 + 1 }), 'too_large');
  assert.equal(calls.download.length, 0);
  const big = Buffer.concat([MAGIC.pdf, Buffer.alloc(8 * 1024 * 1024)]);
  const url = 'https://official.example.org/forms/big.pdf';
  downloads.set(url, { body: big });
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, { ...resource, url, byte_size: null, content_hash: sha(big) }), 'too_large');
  assert.throws(() => V.checkOfficialFormBytes(new Uint8Array(big), 'pdf'), e => e.problem === 'too_large');
  assert.throws(() => V.checkOfficialFormBytes(new Uint8Array(0), 'pdf'), e => e.problem === 'too_large');
  V.checkOfficialFormBytes(new Uint8Array(Buffer.concat([MAGIC.pdf, Buffer.alloc(8 * 1024 * 1024 - MAGIC.pdf.length)])), 'pdf');
  assert.deepEqual(await docs(), []);
  assert.deepEqual(files('docs'), []);
  assert.deepEqual(files('cache'), []);
});

test('format: only pdf, hwp and hwpx, and the magic bytes must match file_format', async () => {
  reset();
  for (const format of ['pdf', 'hwp', 'hwpx', 'PDF']) assert.equal(V.officialFormat(format), format.toLowerCase());
  for (const format of [null, undefined, '', 'docx', 'zip', 'exe', 'hwp.exe']) assert.equal(V.officialFormat(format), null, String(format));
  for (const format of ['pdf', 'hwp', 'hwpx']) {
    V.checkOfficialFormBytes(new Uint8Array(Buffer.concat([MAGIC[format], Buffer.alloc(16)])), format);
    for (const otherFormat of ['pdf', 'hwp', 'hwpx'].filter(f => f !== format)) assert.throws(() => V.checkOfficialFormBytes(new Uint8Array(Buffer.concat([MAGIC[otherFormat], Buffer.alloc(16)])), format), e => e.problem === 'format', `${otherFormat} bytes as ${format}`);
  }
  assert.throws(() => V.checkOfficialFormBytes(new Uint8Array([0x25, 0x50]), 'pdf'), e => e.problem === 'format', 'shorter than the magic');
  // Declared docx: refused before any download.
  const docx = official('pdf', { file_format: 'docx' });
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, docx.resource), 'format');
  assert.equal(calls.download.length, 0);
  // Declared pdf, reviewed hash matches, but the file is an HWP: refused after the hash check.
  const disguised = official('hwp', { file_format: 'pdf' });
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, disguised.resource), 'format');
  assert.deepEqual(await docs(), []);
  assert.deepEqual(files('docs'), []);
  // HWP and HWPX are kept with their own extension and type.
  const hwp = await V.saveOfficialForm(USER, PROGRAM, official('hwp').resource);
  const hwpx = await V.saveOfficialForm(USER, PROGRAM, official('hwpx').resource);
  assert.deepEqual([hwp.mimeType, hwpx.mimeType], ['application/x-hwp', 'application/hwp+zip']);
  assert.match(hwp.fileUri, /\.hwp\.enc$/); assert.match(hwpx.fileUri, /\.hwpx\.enc$/);
});

test('https only: an http or local URL is never downloaded', async () => {
  reset();
  const { resource } = official('pdf');
  for (const url of ['http://official.example.org/a.pdf', 'https://127.0.0.1/a.pdf', 'https://localhost/a.pdf', 'https://user:pw@official.example.org/a.pdf', 'https://official.example.org:8443/a.pdf', 'javascript:alert(1)']) {
    await rejectsWith(V.saveOfficialForm(USER, PROGRAM, { ...resource, url }), 'failed');
  }
  assert.equal(calls.download.length, 0);
  assert.deepEqual(await docs(), []);
});

test('duplicate: the same programme, resource and hash is detected ("이미 보관함에 있어요"), even when two saves race', async () => {
  reset();
  const { resource } = official('pdf');
  await V.saveOfficialForm(USER, PROGRAM, resource);
  const before = calls.download.length;
  await assert.rejects(V.saveOfficialForm(USER, PROGRAM, { ...resource, content_hash: resource.content_hash.toUpperCase() }), e => e.problem === 'duplicate' && e.message === '이미 보관함에 있어요.');
  assert.equal(calls.download.length, before, 'no second download');
  assert.equal((await docs()).length, 1);
  // A revised form (new hash) is a different file and is kept.
  const revised = Buffer.concat([MAGIC.pdf, Buffer.from('2027 revision')]);
  downloads.set(resource.url, { body: revised });
  await V.saveOfficialForm(USER, PROGRAM, { ...resource, byte_size: revised.length, content_hash: sha(revised) });
  assert.equal((await docs()).length, 2);
  const [newest, older] = await docs();
  assert.equal(newest.expiresAt, null);
  assert.ok(older.expiresAt && Date.parse(older.expiresAt) <= Date.now(), 'the superseded copy is kept but shows as expired');
  assert.ok(older.fileUri, 'never deleted');
  // Two taps at once: the second sees the first inside the serialised update.
  reset();
  const race = official('hwpx').resource;
  const results = await Promise.allSettled([V.saveOfficialForm(USER, PROGRAM, race), V.saveOfficialForm(USER, PROGRAM, race)]);
  assert.deepEqual(results.map(r => r.status).sort(), ['fulfilled', 'rejected']);
  assert.equal(results.find(r => r.status === 'rejected').reason.problem, 'duplicate');
  assert.equal((await docs()).length, 1);
  assert.equal(files('docs').length, 1, 'no orphaned ciphertext from the losing save');
  // A metadata-only entry (file removed) does not count as already stored.
  assert.equal(V.findOfficialForm([{ ...(await docs())[0], fileUri: null }], PROGRAM.id, race.id, race.content_hash), undefined);
});

test('a failed metadata write leaves no ciphertext behind; a failed encryption leaves no file at all', async () => {
  reset();
  const { resource } = official('pdf');
  failures.setItem = true;
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, resource), 'failed');
  failures.setItem = false;
  assert.deepEqual(files('docs'), []);
  failures.write = true;
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, resource), 'failed');
  failures.write = false;
  assert.deepEqual(files('docs'), []);
  assert.deepEqual(await docs(), []);
});

test('web: no encrypted file storage, so nothing is stored and both actions are hidden', async () => {
  reset();
  platform.OS = 'web';
  assert.equal(V.vaultFilesSupported(), false);
  const { resource } = official('pdf');
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, resource), 'unsupported');
  await rejectsWith(V.saveFilledForm(USER, new Uint8Array(MAGIC.pdf), { programId: PROGRAM.id, programTitle: PROGRAM.title, resourceId: resource.id, resourceLabel: '신청서', templateHash: 'a'.repeat(64) }), 'unsupported');
  assert.equal(calls.download.length, 0);
  assert.deepEqual(await docs(), [], 'no plaintext metadata-only entry either');
  assert.deepEqual(files(''), []);
  platform.OS = 'ios';
  assert.equal(V.vaultFilesSupported(), true);
  // The UI renders each action only behind vaultFilesSupported().
  const card = read('components/ApplicationResourcesCard.tsx');
  assert.match(card, /const canStore = vaultFilesSupported\(\);/);
  assert.match(card, /\{canStore && <Pressable[^\n]*>서류 보관함에 넣기<\/Text><\/Pressable>\}/);
  const fill = read('app/form-fill.tsx');
  assert.match(fill, /if \(user && vaultFilesSupported\(\)\) \{ vaultBytes\.current = filledBytes\.current; filledBytes\.current = null; setVaultOffer\('ready'\); \} else \{ setVaultOffer\('none'\); dropFilledBytes\(\); \}/);
  assert.match(fill, /\{vaultOffer === 'ready' && <Pressable[^\n]*>\{busy \? '저장 중…' : '보관함에 저장'\}<\/Text><\/Pressable>\}/);
  // The vault screen itself still stores no file on web.
  assert.match(read('app/document-vault.tsx'), /파일은 마지미 앱에서 보관할 수 있어요/);
});

test('filled PDF: encrypted straight from memory, the buffer is zeroed, and no plaintext exists anywhere', async () => {
  reset();
  const RRN = '900101-1234567', ACCOUNT = '110-123-456789';
  const plain = Buffer.concat([MAGIC.pdf, Buffer.from(`BT (${RRN}) Tj (${ACCOUNT}) Tj ET`), nodeCrypto.randomBytes(512)]);
  const bytes = new Uint8Array(plain);
  const doc = await V.saveFilledForm(USER, bytes, { programId: PROGRAM.id, programTitle: PROGRAM.title, resourceId: 'r1', resourceLabel: '신청서', templateHash: 'A'.repeat(64) });
  // Named after the programme (applicationFormName), never the agency's file label.
  assert.equal(doc.name, '2026 부산 청년 월세 지원 신청서 (작성본)');
  assert.equal(doc.type, 'other');
  assert.deepEqual(doc.source, { kind: 'filled_form', programId: PROGRAM.id, resourceId: 'r1', templateHash: 'a'.repeat(64) });
  assert.ok(bytes.every(b => b === 0), 'the in-memory PDF is zeroed once saved');
  for (const file of files('')) {
    const data = fs.readFileSync(file);
    assert.equal(data.includes(Buffer.from(RRN)) || data.includes(Buffer.from(ACCOUNT)), false, `plaintext in ${path.relative(dir, file)}`);
  }
  assert.deepEqual(files('docs').map(f => path.basename(f)), [`${doc.id}.pdf.enc`]);
  assert.doesNotMatch(storage.get(V.vaultStorageKey(USER)), new RegExp(`${RRN}|${ACCOUNT}`), 'metadata holds no field value');
  const out = await C.decryptFile(doc.fileUri, await C.generateEncryptionKey(USER));
  assert.equal(Buffer.compare(fs.readFileSync(local(out)), plain), 0);
  // Not a PDF: refused and zeroed. A transient failure keeps the bytes for 다시 시도, with nothing written.
  const junk = new Uint8Array(Buffer.from('not a pdf at all'));
  await rejectsWith(V.saveFilledForm(USER, junk, { programId: PROGRAM.id, programTitle: 'x', resourceId: 'r1', resourceLabel: 'y', templateHash: 'a' }), 'format');
  assert.ok(junk.every(b => b === 0));
  reset();
  const retry = new Uint8Array(plain);
  failures.write = true;
  await rejectsWith(V.saveFilledForm(USER, retry, { programId: PROGRAM.id, programTitle: 'x', resourceId: 'r1', resourceLabel: 'y', templateHash: 'a' }), 'failed');
  failures.write = false;
  assert.equal(Buffer.compare(Buffer.from(retry), plain), 0);
  assert.deepEqual(files('docs'), []);
});

test('form helper: sensitive fields are still cleared at export, and the kept PDF is dropped on every exit', () => {
  const fill = read('app/form-fill.tsx');
  const exportBody = fill.slice(fill.indexOf('async function exportPdf()'), fill.indexOf("const title = '서류 작성 도우미';"));
  const cleared = exportBody.indexOf('setState(s => clearSensitive(fields, s));');
  assert.ok(cleared > 0 && cleared < exportBody.indexOf("setPhase({ kind: 'done'"), 'clearSensitive runs before the done phase');
  assert.ok(cleared < exportBody.indexOf('vaultBytes.current = filledBytes.current'), 'state is cleared whether or not the PDF is kept');
  // I1: every other drop of the filled PDF zeroes it first; the only bare null is the move to the vault offer.
  assert.match(fill, /function dropFilledBytes\(\) \{ if \(filledBytes\.current && filledBytes\.current !== vaultBytes\.current\) filledBytes\.current\.fill\(0\); filledBytes\.current = null; \}/);
  assert.deepEqual([...fill.matchAll(/filledBytes\.current = null/g)].length, 2, 'the move and the helper itself');
  assert.match(fill, /useEffect\(\(\) => \(\) => \{ \+\+loadSeq\.current; importing\.current=null; templateBytes\.current\?\.fill\(0\); templateBytes\.current = null; dropFilledBytes\(\); dropVaultBytes\(\);/);
  assert.match(exportBody, /if \(local\) \{\s*dropFilledBytes\(\); setPages\(null\);setReviewPages\(null\);setJob\(null\);setState\(\{\}\);[\s\S]*?templateBytes\.current\?\.fill\(0\)/, 'local copy and field values are cleared without a verified resource');
  assert.match(fill, /dropFilledBytes\(\); filledBytes\.current = out;/);
  assert.match(fill, /onPress=\{\(\) => \{ dropFilledBytes\(\); setReviewPages\(null\); setExportUnconfirmed\(false\); setPhase\(\{ kind: 'fill' \}\);/, '수정하기 zeroes it');

  assert.match(fill, /useFocusEffect\(useCallback\(\(\) => \(\) => \{ if \(vaultBytes\.current\) \{ dropVaultBytes\(\); setVaultOffer\('none'\); \} \}, \[\]\)\);/, 'moving on (router.push) drops it too');
  assert.match(exportBody, /setReviewPages\(null\); setJob\(null\);/, 'the preview job holding the PDF as base64 is dropped');
  assert.match(fill, /function dropVaultBytes\(\) \{ vaultBytes\.current\?\.fill\(0\); vaultBytes\.current = null; \}/);
  assert.match(fill, /onPress=\{\(\) => \{ dropVaultBytes\(\); setVaultOffer\('none'\);[^\n]*setPhase\(\{ kind: 'fill' \}\)/, '다시 수정해서 만들기 drops it');
  const save = fill.slice(fill.indexOf('async function saveToVault()'), fill.indexOf("const title = '서류 작성 도우미';"));
  assert.ok(save.indexOf('vaultBytes.current = null;') < save.indexOf('await saveFilledForm('), 'the save takes the buffer before awaiting, so re-edit or exit cannot zero it mid-save');
  assert.match(save, /if \(e instanceof VaultSaveError && e\.problem === 'failed'\) vaultBytes\.current = bytes;/, 'only a retryable failure hands it back');
  assert.match(fill, /<Pressable accessibilityRole="button" disabled=\{busy\} onPress=\{\(\) => \{ dropVaultBytes\(\);/, 're-edit is disabled while saving');
  // Only the exported PDF reaches the vault: never the form state.
  assert.doesNotMatch(fill, /saveFilledForm\([^)]*state/);
  assert.match(fill, /vaultOffer === 'ready' \? '작성본 파일은 보관함에 저장하거나 이 화면을 나가면 앱 메모리에서 지워져요\.'/, 'the done copy stays true while the PDF is kept');
  assert.match(fill, /phase\.cleared\.length \? `입력한 \$\{phase\.cleared\.join\('·'\)\}는 지웠어요\.`/, 'it names only the sensitive values the form had');
});

test('detail card: refetches the programme first, offers 공식 양식 받기 on a refusal, uses only existing Figma components', () => {
  const card = read('components/ApplicationResourcesCard.tsx');
  const store = card.slice(card.indexOf('async function store('), card.indexOf('// Only what the person can act on'));
  assert.ok(store.indexOf('api.getProgram(programId)') < store.indexOf('currentResource(latest, resource)'));
  assert.ok(store.indexOf('currentResource(latest, resource)') < store.indexOf('saveOfficialForm('), 'the fresh resource is what gets downloaded');
  assert.match(store, /confirmAction\('보관함에 넣지 않았어요', e\.message, '공식 양식 받기', \(\) => void open\(official\)\)/);
  assert.match(store, /notify\('이미 보관함에 있어요'/);
  assert.match(store, /requireLogin\(router, /);
  assert.doesNotMatch(store, /Alert\.alert|console\.|logger/);
  const button = card.match(/\{canStore && (<Pressable[^\n]*<\/Pressable>)\}/)[1];
  assert.match(button, /style=\{ui\.outlineButton\}><Text style=\{ui\.outlineButtonText\}>/, 'the shared Figma outline button, unchanged');
  assert.doesNotMatch(button, /#[0-9a-f]{3,8}|fontSize|borderColor|backgroundColor/i);
});

test('vault screen: one save path, re-read on focus, and every change is a read-modify-write', () => {
  const vault = read('app/document-vault.tsx');
  assert.match(vault, /import \{ addVaultEntry, inVaultTab, loadVaultDocuments, missingVaultFiles, removeVaultEntries, storeVaultFile, updateVaultEntry, VAULT_TABS, vaultGeneration, VaultFileMissingError, type DocumentType, type StoredDocument, type VaultEntry, type VaultEntryPatch \} from "@\/lib\/vault";/);
  assert.doesNotMatch(vault, /persistFile|persistBytes|async function saveDocuments\(|encryptFile|interface StoredDocument|copyAsync/, 'no second copy of the save path or the type');
  // One write path: the picked file goes through storeVaultFile with the generation taken at the start of the save.
  assert.match(vault, /const started=vaultGeneration\(owner\);if\(file\)await storeVaultFile\(owner,"bytes" in file\?\{bytes:file\.bytes\}:\{sourceUri:file\.sourceUri\},\{\.\.\.entry,mimeType:file\.mimeType\},\{extension:file\.extension,started\}\);else await addVaultEntry\(owner,entry\);/);
  const lib = read('lib/vault.ts');
  assert.equal((lib.match(/encryptBytesToFile\(|encryptFileTo\(/g) ?? []).length, 2, 'storeVaultFile is the only place lib/vault.ts encrypts');
  assert.doesNotMatch(read('lib/vaultSave.ts'), /encryptBytesToFile|encryptFileTo|updateVault\(|persist(File|Bytes)|AsyncStorage|writeAsStringAsync/, 'vaultSave writes only through storeVaultFile');
  assert.match(vault, /useFocusEffect\(useCallback\(/);
  // Edits and deletes are lib/vault.ts read-modify-writes inside the queue; the screen writes no list itself.
  assert.doesNotMatch(vault, /updateVault\(|AsyncStorage\.|from "@react-native-async-storage/, 'no list write on the screen');
  assert.match(vault, /await updateVaultEntry\(owner,id,patch\)/, 'edit');
  assert.match(vault, /await removeVaultEntries\(owner,ids,\{onlyMissing\}\)/, 'delete');
  // Every list the screen shows goes through show(), which drops it when another account signed in meanwhile.
  assert.match(vault, /const show=useCallback\(async\(owner:string,docs:StoredDocument\[\]\)=>\{if\(useAuthStore\.getState\(\)\.user\?\.id!==owner\)return;setDocuments\(docs\)/, 'a late save never shows another account the old list');
  assert.equal((vault.match(/setDocuments\(/g) ?? []).length, 2, 'only show() and the account reset set the list');
  // Tabs by what the paper is for (user decision 2026-11-17, replaces the Figma tabs): every type has one home.
  assert.match(vault, /\{VAULT_TABS\.map\(\(\{id,label\}\)=>/);
  assert.match(vault, /const filtered=documents\.filter\(d=>inVaultTab\(d,category\)/);
});

test('no upload, no new route, no logging in the new path', () => {
  const lib = read('lib/vault.ts') + read('lib/vaultSave.ts');
  for (const pattern of [/fetch\(/, /uploadAsync/, /\bapi\./, /console\./, /logger/, /Linking/]) assert.doesNotMatch(lib, pattern, String(pattern));
  for (const file of ['components/ApplicationResourcesCard.tsx', 'app/form-fill.tsx']) assert.doesNotMatch(read(file), /console\.|logger\.|uploadAsync/, file);
  assert.doesNotMatch(read('lib/api.ts'), /vault/i, 'the api client has no vault route');
});

test('clearing the account while a save is in flight does not write it back', async () => {
  reset();
  const { resource } = official('pdf');
  let release; download.gate = new Promise(r => { release = r; });
  try {
    const saving = V.saveOfficialForm(USER, PROGRAM, resource);
    await new Promise(r => setTimeout(r, 10));
    await V.clearAccountVault(USER);
    release();
    await assert.rejects(saving, e => e instanceof V.VaultSaveError && e.problem === 'failed');
  } finally { download.gate = null; }
  assert.deepEqual(await docs(), []);
  assert.deepEqual(files('docs'), [], 'no ciphertext recreated for the cleared account');
});

test('an unreadable vault list is never overwritten by a save; names lose control and bidi characters', async () => {
  reset();
  storage.set(V.vaultStorageKey(USER), '{corrupt');
  const { resource } = official('pdf');
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, resource), 'failed');
  assert.equal(storage.get(V.vaultStorageKey(USER)), '{corrupt', 'the stored list is left as it was');
  assert.deepEqual(files('docs'), []);
  storage.set(V.vaultStorageKey(USER), '{"not":"a list"}');
  await rejectsWith(V.saveFilledForm(USER, new Uint8Array(MAGIC.pdf), { programId: 'p', programTitle: 't', resourceId: 'r', resourceLabel: 'l', templateHash: 'a' }), 'failed');
  assert.equal(storage.get(V.vaultStorageKey(USER)), '{"not":"a list"}');
  assert.equal(V.officialFormName('청년\u202E fdp.exe\n지원', '신청서\u2066'), '청년 fdp.exe 지원 – 신청서');
  await assert.rejects(V.storeVaultFile('../other', { bytes: new Uint8Array(MAGIC.pdf) }, { type: 'other', name: 'x' }, { extension: 'pdf' }), /Invalid account/);
});

test('vault list screens do not load the save code (download, pdf-lib)', () => {
  const vault = read('lib/vault.ts').replace(/\/\/[^\n]*|\/\*[\s\S]*?\*\//g, '');
  const statics = [...vault.matchAll(/^import[^;]*?from\s+["']([^"']+)["']/gm)].map(m => m[1]);
  assert.deepEqual(statics.filter(m => /formFill|pdf-lib|vaultSave/.test(m)), [], 'lib/vault.ts imports nothing heavy at load time');
  assert.match(vault, /await import\("\.\/formFill\/device"\)/, 'the form-fill cleanup loads only when an account is cleared');
  for (const file of ['app/(tabs)/profile.tsx', 'app/apply-assistant.tsx', 'components/AgentJourney.tsx', 'lib/documentReadiness.ts', 'app/document-vault.tsx']) {
    assert.doesNotMatch(read(file), /lib\/vaultSave|formFill\/pdf/, file);
  }
  for (const file of ['components/ApplicationResourcesCard.tsx', 'app/form-fill.tsx']) assert.match(read(file), /from '@\/lib\/vaultSave'/, file);
});

test('a stuck vault write times out, releases the queue and leaves nothing behind', async () => {
  reset();
  // A change that never finishes: the next write must still go through.
  V.vaultWriteTimeout.ms = 30;
  let finish; const stuck = V.updateVault(USER, () => new Promise(r => { finish = r; }));
  const next = V.updateVault(USER, async docs => ({ docs: [...docs, { id: 'doc_next' }], result: 'ok' }));
  await assert.rejects(stuck, e => e instanceof V.VaultTimeoutError);
  assert.equal(await next, 'ok', 'the queue moved on');
  finish({ docs: [{ id: 'doc_late' }], result: 'late' });
  await new Promise(r => setTimeout(r, 20));
  assert.deepEqual((await docs()).map(d => d.id), ['doc_next'], 'the late change never writes');

  // Through the real save: a hung list write times out with the fixed copy, and the queue is free again.
  reset();
  V.vaultWriteTimeout.ms = 40;
  storage.hang = true;
  const { resource } = official('pdf');
  await assert.rejects(V.saveOfficialForm(USER, PROGRAM, resource), e => e instanceof V.VaultSaveError && e.problem === 'failed' && e.message === '보관함에 저장하지 못했어요. 잠시 후 다시 시도해 주세요.');
  storage.hang = false;
  await new Promise(r => setTimeout(r, 150));
  V.vaultWriteTimeout.ms = 90_000;
  const other = official('hwpx');
  const doc = await V.saveOfficialForm(USER, PROGRAM, other.resource);
  assert.ok(doc.fileUri, 'a later save is not blocked');
  // The timed-out write had started, so it may land: its entry keeps its file, never an entry without one.
  for (const d of await docs()) assert.ok(d.fileUri && fs.existsSync(local(d.fileUri)), d.id);
  assert.equal(files('docs').length, (await docs()).length, 'no orphaned ciphertext');
});

test('L2: the 8 MiB cap holds while downloading: the task is cancelled early, nothing is kept', async () => {
  reset();
  const big = Buffer.concat([MAGIC.pdf, Buffer.alloc(40 * CHUNK)]);
  const url = 'https://official.example.org/forms/huge.pdf';
  downloads.set(url, { body: big });
  const { resource } = official('pdf');
  // Declared length over the cap: cancelled on the first chunk.
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, { ...resource, url, byte_size: null, content_hash: sha(big) }), 'too_large');
  assert.ok(download.cancelled && download.chunks <= 2, `stopped after ${download.chunks} chunks`);
  // No Content-Length: cancelled once the bytes written pass the cap.
  reset();
  download.hideLength = true;
  downloads.set(url, { body: big });
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, { ...resource, url, byte_size: null, content_hash: sha(big) }), 'too_large');
  assert.ok(download.cancelled && download.chunks <= 10, `stopped after ${download.chunks} chunks (of 41)`);
  assert.deepEqual(files('cache'), [], 'the partial download is deleted');
  assert.deepEqual(files('docs'), []);
  assert.deepEqual(await docs(), []);
  // A small file is unaffected.
  reset();
  assert.ok((await V.saveOfficialForm(USER, PROGRAM, official('pdf').resource)).fileUri);
  assert.equal(download.cancelled, false);
});

test('L3: one cleaner strips C0/C1, bidi, zero-width and line separators wherever a name is made', () => {
  const { cleanDocumentName } = require('../lib/documentName.ts');
  const hidden = ['\u0000', '\u0007', '\u001F', '\u007F', '\u0085', '\u009F', '\u061C', '\u200B', '\u200C', '\u200D', '\u200E', '\u200F', '\u2028', '\u2029', '\u202A', '\u202E', '\u2060', '\u2066', '\u2069', '\uFEFF'];
  for (const ch of hidden) assert.equal(cleanDocumentName(`청년${ch}지원`), '청년 지원', `U+${ch.charCodeAt(0).toString(16).padStart(4, '0')}`);
  assert.equal(cleanDocumentName('  a\n\n b\t'), 'a b');
  assert.equal(cleanDocumentName('가'.repeat(300)).length, 200);
  assert.equal(V.officialFormName('월세\u202Efdp.exe', '신청서\u200B'), '월세 fdp.exe – 신청서');
  // Every place that makes a document or file name uses it, and no ad-hoc cleaner is left.
  const device = read('lib/formFill/device.ts');
  assert.match(device, /const safe = cleanDocumentName\(title\.replace\(/, 'the filled-PDF file name');
  assert.match(device, /program_title: cleanDocumentName\(record\.program_title\), resource_label: cleanDocumentName\(record\.resource_label\)/, '작성 기록 labels');
  assert.match(read('lib/vault.ts'), /name: cleanDocumentName\(entry\.name\)/, 'every vault entry');
  for (const file of ['lib/vaultSave.ts', 'lib/vault.ts', 'lib/formFill/device.ts']) assert.doesNotMatch(read(file), /\\u0000-\\u001F|\\u202A/, `${file}: no second cleaner`);
});

test('L4: a picked file is encrypted from memory into the vault (never copied in plaintext)', async () => {
  reset();
  const picked = path.join(dir, 'picked-scan.jpg');
  const photo = Buffer.concat([Buffer.from([0xff, 0xd8, 0xff]), Buffer.from('주민등록번호 900101-1234567'), nodeCrypto.randomBytes(1000)]);
  fs.writeFileSync(picked, photo);
  const doc = await V.storeVaultFile(USER, { sourceUri: `file://${picked}` }, { type: 'resident_register', name: '주민등록등본\u202E', mimeType: 'image/jpeg', issuedAt: '2026-10-01T00:00:00.000Z' }, { extension: 'jpg' });
  assert.equal(doc.name, '주민등록등본');
  assert.equal(doc.encrypted, true);
  assert.equal(doc.issuedAt, '2026-10-01T00:00:00.000Z');
  assert.deepEqual(files('docs').map(f => path.basename(f)), [`${doc.id}.jpg.enc`], 'only ciphertext; copyAsync would have thrown');
  assert.equal(fs.readFileSync(files('docs')[0]).includes(Buffer.from('900101-1234567')), false);
  const out = await C.decryptFile(doc.fileUri, await C.generateEncryptionKey(USER));
  assert.equal(Buffer.compare(fs.readFileSync(local(out)), photo), 0);
  // A metadata-only entry has no file and is not marked encrypted.
  const bare = await V.addVaultEntry(USER, { type: 'income_proof', name: '소득증명원' });
  assert.deepEqual([bare.fileUri, bare.encrypted, bare.mimeType], [null, false, null]);
});

test('L4: the startup sweep removes decrypted copies and plaintext leftovers, never a file an entry points to', async () => {
  reset();
  const doc = await V.saveOfficialForm(USER, PROGRAM, official('pdf').resource);
  const vaultDir = path.join(dir, 'docs/vault', USER);
  fs.writeFileSync(path.join(vaultDir, 'doc_1_aa.pdf'), 'plaintext leftover');                // interrupted old copy-then-encrypt
  fs.writeFileSync(path.join(vaultDir, 'doc_2_bb.jpg'), 'legacy file the list still uses');
  const list = JSON.parse(storage.get(V.vaultStorageKey(USER)));
  list.push({ id: 'doc_2_bb', type: 'other', name: 'legacy', fileUri: `file://${vaultDir}/doc_2_bb.jpg`, mimeType: 'image/jpeg', issuedAt: '2020-01-01', expiresAt: null, addedAt: '2020-01-01', note: null, encrypted: false });
  storage.set(V.vaultStorageKey(USER), JSON.stringify(list));
  fs.mkdirSync(path.join(dir, 'cache/vault_tmp'), { recursive: true });
  fs.writeFileSync(path.join(dir, 'cache/vault_tmp/opened.pdf'), 'decrypted copy');
  // Picker copies a sheet left behind (closed by the system before its cleanup ran).
  for (const sub of ['DocumentPicker', 'ImagePicker', 'ImageManipulator']) {
    fs.mkdirSync(path.join(dir, 'cache', sub), { recursive: true });
    fs.writeFileSync(path.join(dir, 'cache', sub, 'copy.pdf'), 'plaintext picker copy');
  }
  fs.writeFileSync(path.join(dir, 'cache/other-app-cache.bin'), 'not a picker copy');
  fs.mkdirSync(path.join(dir, 'docs/vault/not-an-account'), { recursive: true });
  fs.writeFileSync(path.join(dir, 'docs/vault/not-an-account/x.pdf'), 'left alone');
  await V.sweepVaultLeftovers();
  assert.deepEqual(fs.readdirSync(vaultDir).sort(), [path.basename(local(doc.fileUri)), 'doc_2_bb.jpg'].sort());
  assert.equal(fs.existsSync(path.join(dir, 'cache/vault_tmp')), false);
  for (const sub of ['DocumentPicker', 'ImagePicker', 'ImageManipulator']) assert.equal(fs.existsSync(path.join(dir, 'cache', sub)), false, sub);
  assert.ok(fs.existsSync(path.join(dir, 'cache/other-app-cache.bin')), 'only the picker folders are swept');
  assert.ok(fs.existsSync(path.join(dir, 'docs/vault/not-an-account/x.pdf')), 'only account folders are swept');
  assert.match(read('app/_layout.tsx'), /void sweepVaultLeftovers\(\)\.catch\(\(\) => \{\}\);/, 'runs at startup');
  platform.OS = 'web';
  await V.sweepVaultLeftovers();
});

test('L5: a save that began before an account clear creates no folder, salt or file', async () => {
  reset();
  secure.clear();
  const started = V.vaultGeneration(USER);
  await V.clearAccountVault(USER);
  await assert.rejects(V.storeVaultFile(USER, { bytes: new Uint8Array(MAGIC.pdf) }, { type: 'other', name: 'late' }, { extension: 'pdf', started }), /Account cleared|no longer current/);
  assert.equal(fs.existsSync(path.join(dir, 'docs/vault', USER)), false, 'no folder');
  assert.deepEqual([...secure.keys()].filter(k => k.includes('salt')), [], 'no new salt');
  assert.deepEqual(files('docs'), []);
  // Cleared while the save is already running (after the queue's own check): still no folder, salt or file.
  reset(); secure.clear();
  await assert.rejects(V.storeVaultFile(USER, { bytes: new Uint8Array(MAGIC.pdf) }, { type: 'other', name: 'racing' }, {
    extension: 'pdf', refuse: () => { void V.clearAccountVault(USER).catch(() => {}); },
  }), /no longer current/);
  await V.updateVault(USER, async d => ({ docs: d, result: null }));
  assert.equal(fs.existsSync(path.join(dir, 'docs/vault', USER)), false, 'no folder (in-run)');
  assert.deepEqual([...secure.keys()].filter(k => k.includes('salt')), [], 'no new salt (in-run)');
  // The liveness check also sits inside the run, before the folder and the key.
  const lib = read('lib/vault.ts');
  const body = lib.slice(lib.indexOf('export async function storeVaultFile('), lib.indexOf('export function addVaultEntry('));
  const order = ['live();\n      const dir = await ensureVaultDir', 'live();\n      const key = await generateEncryptionKey', 'try { live(); } catch (e) { await FileSystem.deleteAsync(encUri'].map(x => body.indexOf(x));
  assert.ok(order.every(i => i > 0) && order[0] < order[1] && order[1] < order[2], 'live() before folder, before key, after encryption');
});

test('queue: a timed-out list write that had started holds the queue until it settles; clearing has the same deadline', async () => {
  reset();
  V.vaultWriteTimeout.ms = 30;
  storage.hang = true;
  const events = [];
  const first = V.updateVault(USER, async docs => ({ docs: [...docs, { id: 'doc_first' }], result: 'first' }));
  const second = V.updateVault(USER, async docs => { events.push(['second reads', docs.map(d => d.id)]); return { docs, result: 'second' }; });
  await assert.rejects(first, e => e instanceof V.VaultTimeoutError && e.writeStarted);
  storage.hang = false;
  assert.equal(await second, 'second');
  assert.deepEqual(events, [['second reads', ['doc_first']]], 'the next write ran after the stalled write landed, and saw it');
  // clearAccountVault: rejects at the deadline, and later work waits for its deletes.
  reset();
  await V.addVaultEntry(USER, { type: 'other', name: 'kept until clear' });
  V.vaultWriteTimeout.ms = 30;
  storage.hangRemove = true;
  const t0 = Date.now();
  await assert.rejects(V.clearAccountVault(USER), e => e instanceof V.VaultTimeoutError);
  assert.ok(Date.now() - t0 < 110, 'the caller is released at the deadline');
  storage.hangRemove = false;
  V.vaultWriteTimeout.ms = 90_000;
  const after = await V.updateVault(USER, async docs => ({ docs, result: docs.length }));
  assert.equal(after, 0, 'the next operation ran after the clear finished');
});

test('M1: the vault folder is kept out of iOS and Android backups (config plugin, new native build)', () => {
  const app = JSON.parse(read('app.json')).expo;
  assert.ok(app.plugins.includes('./plugins/withVaultBackupExclusion'), 'plugin registered');
  const secureStore = app.plugins.find(p => Array.isArray(p) && p[0] === 'expo-secure-store');
  assert.deepEqual(secureStore?.[1], { configureAndroidBackup: false, faceIDPermission: false }, 'the plugin owns the Android backup rules');
  const plugin = require('../plugins/withVaultBackupExclusion.js');
  // Android backs up only what an <include> names, so the vault (domain "file") stays
  // out because nothing outside shared preferences is ever included. Every exclude
  // must also sit inside an included path, or lintVitalRelease fails the release build.
  const sections = [plugin.backupXml(), ...plugin.extractionXml().match(/<(cloud-backup|device-transfer)>[\s\S]*?<\/\1>/g)];
  assert.equal(sections.length, 3, 'Android 11-, cloud backup and device transfer');
  for (const xml of sections) {
    const includes = [...xml.matchAll(/<include domain="([^"]+)" path="([^"]+)"\/>/g)].map(m => `${m[1]}:${m[2]}`);
    assert.deepEqual(includes, ['sharedpref:.'], 'only shared preferences are backed up, never files/vault');
    const excludes = [...xml.matchAll(/<exclude domain="([^"]+)" path="([^"]+)"\/>/g)].map(m => `${m[1]}:${m[2]}`);
    assert.deepEqual(excludes, ['sharedpref:SecureStore'], 'expo-secure-store’s own exclusion is kept');
    for (const e of excludes) assert.ok(includes.some(i => i.split(':')[0] === e.split(':')[0]), `${e} is inside an included domain (lint FullBackupContent)`);
  }
  assert.match(plugin.SWIFT, /appendingPathComponent\("vault", isDirectory: true\)/);
  assert.match(plugin.SWIFT, /values\.isExcludedFromBackup = true/);
  // Keychain items: device-only, unlocked-only.
  const crypto = read('lib/crypto.ts');
  assert.match(crypto, /const DEVICE_ONLY = \{ keychainAccessible: SecureStore\.WHEN_UNLOCKED_THIS_DEVICE_ONLY \};/);
  assert.equal((crypto.match(/setItemAsync\([^)]*DEVICE_ONLY\)/g) ?? []).length, 3, 'master key, salt and the migrated copy');
  assert.doesNotMatch(crypto, /setItemAsync\([^,]+,[^,)]+\)/, 'no keychain write without the option');
});

test('a save that times out while encrypting leaves no .enc behind, even when the write lands late', async () => {
  reset();
  V.vaultWriteTimeout.ms = 30;
  failures.slowWrite = 80;   // the encrypted file is written after the deadline
  const { resource } = official('pdf');
  await rejectsWith(V.saveOfficialForm(USER, PROGRAM, resource), 'failed');
  await new Promise(r => setTimeout(r, 150));
  failures.slowWrite = 0;
  V.vaultWriteTimeout.ms = 90_000;
  assert.deepEqual(files('docs'), [], 'the task removed the file it wrote after the deadline');
  assert.deepEqual(await docs(), []);
});

test('restored on another device: an entry whose file is gone gets its own message, and no key is created for it', async () => {
  reset(); secure.clear();
  const doc = await V.saveOfficialForm(USER, PROGRAM, official('pdf').resource);
  const opened = await V.decryptVaultFile(USER, doc);
  assert.ok(fs.existsSync(local(opened)), 'a present file opens');
  // The list came back from an iOS backup; the vault folder and the device-only key did not.
  fs.rmSync(path.join(dir, 'docs/vault'), { recursive: true, force: true });
  secure.clear();
  await assert.rejects(V.decryptVaultFile(USER, doc), e => e instanceof V.VaultFileMissingError && e.message === '다른 기기에서 복원된 항목이라 파일이 없어요. 다시 등록해 주세요.');
  assert.equal(secure.size, 0, 'no key material is made for a missing file');
  const viewer = read('app/vault-viewer.tsx');
  assert.match(viewer, /copy = await decryptVaultFile\(userId, found\)/, 'the viewer opens through the helper');
  assert.match(viewer, /e instanceof VaultFileMissingError \? e\.message : "서류를 열지 못했어요\. 다시 등록해 주세요\."/, 'same error, specific copy');
});

// ---------------------------------------------------------------------------
// 서류 정보 수정, 발급일·유효기간, 유효기간 알림, 파일 없는 항목
// ---------------------------------------------------------------------------
const D = require('../lib/vaultDates.ts');
const R = require('../lib/vaultReminders.ts');
const { documentReadiness } = require('../lib/documentReadiness.ts');
const label = type => ({ resident_register: '주민등록등본', income_proof: '소득증명원' }[type] ?? '기타 서류');

test('dates are Korean calendar days: 발급일 at 00:00 KST, 유효기간 through the end of its day', () => {
  const now = new Date('2026-11-16T15:30:00Z'); // 2026-11-17 00:30 KST
  assert.equal(D.todayVaultDate(now), '2026-11-17', 'today is the Korean date, not the UTC one');
  assert.equal(D.issuedAtIso('2026-11-17'), '2026-11-16T15:00:00.000Z');
  assert.equal(D.expiresAtIso('2026-11-17'), '2026-11-17T14:59:59.999Z');
  assert.equal(D.vaultDateOf(D.issuedAtIso('2026-02-28')), '2026-02-28');
  assert.equal(D.vaultDateOf(D.expiresAtIso('2026-02-28')), '2026-02-28');
  assert.equal(D.vaultDateOf('2026-08-01T00:00:00.000Z'), '2026-08-01', 'entries saved before (UTC midnight) keep their day');
  assert.equal(D.displayVaultDate(D.issuedAtIso('2026-01-05')), '2026.01.05');
  assert.equal(D.vaultDateOf('garbage'), '');
  assert.equal(D.daysUntilExpiry(D.expiresAtIso('2026-11-24'), now), 7);
  assert.equal(D.daysUntilExpiry(D.expiresAtIso('2026-11-17'), now), 0);
  assert.throws(() => D.issuedAtIso('2026-02-30'));
});

test('the sheet refuses a future, half-picked or too old 발급일 and a 유효기간 before it', () => {
  const now = new Date('2026-11-16T15:30:00Z');
  const p = (i, e = '') => D.vaultDateProblem(i, e, now);
  assert.equal(p('2026-11-17'), null, 'today');
  assert.equal(p('2026-08-01', '2027-08-01'), null);
  assert.equal(p('2026-11-18'), 'issued_future');
  assert.equal(p(D.INCOMPLETE_DATE), 'issued_missing');
  assert.equal(p(''), 'issued_missing');
  assert.equal(p('1999-12-31'), 'issued_too_old');
  assert.equal(p('2026-08-01', D.INCOMPLETE_DATE), 'expires_incomplete');
  assert.equal(p('2026-08-01', '2026-07-31'), 'expires_before_issued');
  assert.equal(p('2026-08-01', '2026-08-01'), null, 'valid for that one day');
  assert.equal(p('2026-08-01', '2037-01-01'), 'expires_too_far');
  for (const problem of Object.keys(D.VAULT_DATE_MESSAGES)) assert.ok(D.VAULT_DATE_MESSAGES[problem]);
});

test('the 발급일 the user picks is what the readiness check judges (a 100-day-old 등본 is stale for 3개월 이내)', () => {
  const now = new Date('2026-11-16T03:00:00Z');
  const doc = { id: 'd1', type: 'resident_register', name: '주민등록등본', fileUri: 'file:///x/doc_1_aa.pdf.enc', mimeType: 'application/pdf', issuedAt: D.issuedAtIso('2026-08-08'), expiresAt: null, addedAt: now.toISOString(), note: null, encrypted: true };
  const task = { id: 't', title: '주민등록등본', detail: '최근 3개월 이내 발급', kind: 'document' };
  const [row] = documentReadiness([task], [doc], now);
  assert.equal(row.status, 'stale');
  assert.equal(row.document.ageDays, 100);
  const [fresh] = documentReadiness([task], [{ ...doc, issuedAt: D.issuedAtIso('2026-10-01') }], now);
  assert.equal(fresh.status, 'have');
  const [expired] = documentReadiness([{ ...task, detail: null }], [{ ...doc, issuedAt: D.issuedAtIso('2026-10-01'), expiresAt: D.expiresAtIso('2026-11-15') }], now);
  assert.equal(expired.status, 'stale', 'a 유효기간 the user set is honoured');
});

test('edit: name, type and dates change; the file, its source and encryption stay; bad input writes nothing', async () => {
  reset();
  const doc = await V.saveOfficialForm(USER, PROGRAM, official('pdf').resource);
  const issuedAt = D.issuedAtIso('2026-09-01'), expiresAt = D.expiresAtIso('2027-02-28');
  const next = await V.updateVaultEntry(USER, doc.id, { type: 'income_proof', name: '  부모님‮ 소득증명원 ', issuedAt, expiresAt });
  assert.deepEqual(next[0], { ...doc, type: 'income_proof', name: '부모님 소득증명원', issuedAt, expiresAt }, 'only the four fields change; the name is cleaned');
  assert.deepEqual(await docs(), next, 'stored');
  await assert.rejects(V.updateVaultEntry(USER, doc.id, { type: 'other', name: ' ​ ', issuedAt, expiresAt: null }), /Empty name/);
  await assert.rejects(V.updateVaultEntry(USER, doc.id, { type: 'other', name: 'x', issuedAt: 'nope', expiresAt: null }), /Invalid date/);
  await assert.rejects(V.updateVaultEntry(USER, 'doc_missing', { type: 'other', name: 'x', issuedAt, expiresAt: null }), /not found/);
  assert.deepEqual(await docs(), next, 'a refused edit writes nothing');
  storage.set(V.vaultStorageKey(USER), '{broken');
  await assert.rejects(V.updateVaultEntry(USER, doc.id, { type: 'other', name: 'x', issuedAt, expiresAt: null }));
  assert.equal(storage.get(V.vaultStorageKey(USER)), '{broken', 'an unreadable list is never overwritten');
});

test('a new entry keeps the dates it was given', async () => {
  reset();
  const issuedAt = D.issuedAtIso('2026-10-02'), expiresAt = D.expiresAtIso('2026-12-31');
  const meta = await V.addVaultEntry(USER, { type: 'resident_register', name: '본인 등본', issuedAt, expiresAt });
  assert.equal(meta.issuedAt, issuedAt);
  assert.equal(meta.expiresAt, expiresAt);
  assert.equal((await V.addVaultEntry(USER, { type: 'other', name: 'x' })).expiresAt, null, 'no 유효기간 by default');
});

test('delete: the list is written first, then the file; a failed file delete is swept at the next start', async () => {
  reset();
  const a = await V.saveOfficialForm(USER, PROGRAM, official('pdf').resource);
  const b = await V.saveOfficialForm(USER, PROGRAM, official('pdf').resource);
  const kept = await V.removeVaultEntries(USER, [a.id]);
  assert.deepEqual(kept.map(d => d.id), [b.id]);
  assert.equal(fs.existsSync(local(a.fileUri)), false, 'the file is gone');
  assert.ok(fs.existsSync(local(b.fileUri)), 'the other file stays');
  failures.deleteMatch = path.basename(local(b.fileUri));
  assert.deepEqual(await V.removeVaultEntries(USER, [b.id]), [], 'the entry goes even when its file delete fails');
  failures.deleteMatch = null;
  assert.ok(fs.existsSync(local(b.fileUri)), 'an unlisted .enc is left');
  await V.sweepVaultLeftovers();
  assert.equal(fs.existsSync(local(b.fileUri)), false, 'the startup sweep removes an .enc no entry lists');
});

test('the sweep never deletes .enc files of an account whose list is missing or unreadable', async () => {
  reset();
  const doc = await V.saveOfficialForm(USER, PROGRAM, official('pdf').resource);
  const raw = storage.get(V.vaultStorageKey(USER));
  storage.set(V.vaultStorageKey(USER), '{broken');
  await V.sweepVaultLeftovers();
  assert.ok(fs.existsSync(local(doc.fileUri)), 'unreadable list');
  storage.delete(V.vaultStorageKey(USER));
  await V.sweepVaultLeftovers();
  assert.ok(fs.existsSync(local(doc.fileUri)), 'missing list');
  storage.set(V.vaultStorageKey(USER), raw);
  await V.sweepVaultLeftovers();
  assert.ok(fs.existsSync(local(doc.fileUri)), 'a listed file stays');
});

test('the app container moved (iOS update): files are found by name under the current vault folder', async () => {
  reset(); secure.clear();
  const doc = await V.saveOfficialForm(USER, PROGRAM, official('pdf').resource);
  const name = path.basename(local(doc.fileUri));
  // The list holds the path of the old container.
  const moved = { ...doc, fileUri: `file:///var/mobile/Containers/Data/Application/OLD-UUID/Documents/vault/${USER}/${name}` };
  storage.set(V.vaultStorageKey(USER), JSON.stringify([moved]));
  assert.equal(V.vaultFileUri(USER, moved), `file://${dir}/docs/vault/${USER}/${name}`);
  const opened = await V.decryptVaultFile(USER, moved);
  assert.ok(fs.existsSync(local(opened)), 'opens');
  assert.equal((await V.missingVaultFiles(USER, [moved])).size, 0, 'not shown as missing');
  await V.sweepVaultLeftovers();
  assert.ok(fs.existsSync(path.join(dir, 'docs/vault', USER, name)), 'the sweep keeps it (matched by name)');
  await V.removeVaultEntries(USER, [moved.id]);
  assert.equal(fs.existsSync(path.join(dir, 'docs/vault', USER, name)), false, 'delete finds it too');
  assert.equal(V.vaultFileUri(USER, { fileUri: null }), null);
  // A name the vault never writes (another account's folder, a parent folder) resolves to nothing:
  // never opened, never deleted, and the entry counts as missing.
  for (const fileUri of ['file:///x/../evil', `file://${dir}/docs/vault/22222222-2222-4333-8444-555555555555`, `file://${dir}/docs/vault`]) {
    assert.equal(V.vaultFileUri(USER, { fileUri }), null, fileUri);
  }
  const other = path.join(dir, 'docs/vault/22222222-2222-4333-8444-555555555555');
  fs.mkdirSync(other, { recursive: true });
  fs.writeFileSync(path.join(other, 'keep.enc'), 'other account');
  const crafted = { ...doc, id: 'doc_7_crafted', fileUri: `file://${other}` };
  storage.set(V.vaultStorageKey(USER), JSON.stringify([crafted]));
  assert.deepEqual([...await V.missingVaultFiles(USER, [crafted])], ['doc_7_crafted']);
  await assert.rejects(V.decryptVaultFile(USER, crafted), e => e instanceof V.VaultFileMissingError);
  await V.removeVaultEntries(USER, [crafted.id]);
  assert.ok(fs.existsSync(path.join(other, 'keep.enc')), "deleting a crafted entry never touches another account's folder");
});

test('restored entries: only those whose file is absent are listed as missing', async () => {
  reset();
  const here = await V.saveOfficialForm(USER, PROGRAM, official('pdf').resource);
  const gone = { ...here, id: 'doc_9_gone', fileUri: `file://${dir}/docs/vault/${USER}/doc_9_gone.pdf.enc` };
  const meta = { ...here, id: 'doc_8_meta', fileUri: null };
  assert.deepEqual([...await V.missingVaultFiles(USER, [here, gone, meta])], ['doc_9_gone']);
  // A lookup that fails is not "missing", and the cleanup re-checks inside the queue.
  const getInfo = fsShim.getInfoAsync;
  fsShim.getInfoAsync = async u => { if (u.includes(path.basename(local(here.fileUri)))) throw new Error('io'); return getInfo(u); };
  assert.deepEqual([...await V.missingVaultFiles(USER, [here, gone])], ['doc_9_gone']);
  fsShim.getInfoAsync = getInfo;
  storage.set(V.vaultStorageKey(USER), JSON.stringify([here, gone]));
  const kept = await V.removeVaultEntries(USER, [here.id, gone.id], { onlyMissing: true });
  assert.deepEqual(kept.map(d => d.id), [here.id], 'an entry whose file is there is kept, with its file');
  assert.ok(fs.existsSync(local(here.fileUri)));
  platform.OS = 'web';
  assert.equal((await V.missingVaultFiles(USER, [gone])).size, 0, 'web keeps no files');
});

test('a restored official form with no file is not a duplicate of the same form', async () => {
  reset();
  const form = official('pdf');
  const first = await V.saveOfficialForm(USER, PROGRAM, form.resource);
  fs.rmSync(local(first.fileUri));
  const second = await V.saveOfficialForm(USER, PROGRAM, form.resource);
  assert.notEqual(second.id, first.id);
  assert.ok(fs.existsSync(local(second.fileUri)));
});

test('the readiness note shows the Korean 발급일 the user picked', () => {
  const { readinessNote } = require('../lib/documentReadiness.ts');
  const row = { taskId: 't', title: '주민등록등본', done: false, type: 'resident_register', status: 'have', windowDays: 90, issuer: null, document: { id: 'd', name: '등본', issuedAt: D.issuedAtIso('2026-08-08'), ageDays: 100 } };
  assert.match(readinessNote(row), /^2026\.08\.08 발급\(100일 전\)/);
  assert.match(readinessNote({ ...row, document: { ...row.document, issuedAt: '2026-08-08T00:00:00.000Z' } }), /^2026\.08\.08 발급/, 'entries saved before keep their day');
});

test('reminders: 09:00 KST 7 days before and on the 유효기간 day, future only, type label only, nearest first, capped', () => {
  const now = new Date('2026-11-16T03:00:00Z'); // 12:00 KST
  const doc = (id, expires) => ({ id, type: 'resident_register', name: '엄마 등본 010-1234-5678', fileUri: null, mimeType: null, issuedAt: now.toISOString(), expiresAt: expires && D.expiresAtIso(expires), addedAt: now.toISOString(), note: null, encrypted: false });
  const plan = D.planVaultReminders([doc('a', '2026-12-01'), doc('b', '2026-11-20'), doc('c', null), doc('d', '2026-11-16'), doc('e', '2026-11-01')], label, now);
  assert.deepEqual(plan.map(r => [r.documentId, r.fireAt.toISOString()]), [
    ['b', '2026-11-20T00:00:00.000Z'],
    ['a', '2026-11-24T00:00:00.000Z'],
    ['a', '2026-12-01T00:00:00.000Z'],
  ], 'd fired at 09:00 today already, b is 4 days out (no D-7), c has none, e has passed');
  assert.deepEqual(plan.map(r => r.title), ['서류 유효기간 마지막 날', '서류 유효기간 D-7', '서류 유효기간 마지막 날']);
  assert.equal(plan[1].body, '보관함의 주민등록등본 유효기간이 7일 남았어요.');
  assert.ok(plan.every(r => !r.body.includes('엄마') && !r.body.includes('010')), 'the typed name never reaches the lock screen');
  const many = Array.from({ length: 30 }, (_, i) => doc(`m${i}`, `2027-0${1 + (i % 9)}-1${i % 10}`));
  assert.equal(D.planVaultReminders(many, label, now).length, D.MAX_VAULT_REMINDERS);
  // Default labels: health and disability papers are not named on the lock screen.
  const sensitive = D.planVaultReminders([{ ...doc('s', '2026-12-31'), type: 'disability_cert' }, { ...doc('h', '2026-12-31'), type: 'health_insurance' }], undefined, now);
  assert.ok(sensitive.length === 4 && sensitive.every(r => r.body.startsWith('보관함의 서류 유효기간')), sensitive.map(r => r.body).join(' / '));
  // An official form replaced at 08:00 KST is expired from that moment: no "오늘까지예요" at 09:00.
  assert.deepEqual(D.planVaultReminders([{ ...doc('r', null), expiresAt: '2026-11-15T23:00:00.000Z' }], label, new Date('2026-11-15T23:30:00.000Z')), []);
});

test('reminder sync: replaces every vault reminder from the stored list, leaves other notifications, schedules only when allowed', async () => {
  reset();
  notif.scheduled = [{ id: 'other', data: { type: 'program_deadline' } }, { id: 'stale', data: { type: D.VAULT_REMINDER_TYPE, documentId: 'old' } }];
  notif.status = 'granted';
  const x = await V.addVaultEntry(USER, { type: 'income_proof', name: '엄마 소득', issuedAt: D.issuedAtIso('2026-01-01'), expiresAt: D.expiresAtIso('2099-01-31') });
  await R.syncVaultReminders(USER);
  assert.deepEqual(notif.scheduled.map(n => n.data.documentId ?? n.id), ['other', x.id, x.id]);
  assert.equal(notif.scheduled[1].body, '보관함의 소득증명원 유효기간이 7일 남았어요.');
  await Promise.all([R.syncVaultReminders(USER), R.syncVaultReminders(USER)]);
  assert.equal(notif.scheduled.length, 3, 'overlapping syncs never double up');
  await V.removeVaultEntries(USER, [x.id]);
  await R.syncVaultReminders(USER);
  assert.deepEqual(notif.scheduled.map(n => n.id), ['other'], 'a sync reads the stored list: a deleted entry keeps no reminder');
  await V.addVaultEntry(USER, { type: 'income_proof', name: 'y', expiresAt: D.expiresAtIso('2099-01-31') });
  notif.status = 'denied';
  await R.syncVaultReminders(USER);
  assert.deepEqual(notif.scheduled.map(n => n.id), ['other'], 'no permission: cancelled, none scheduled');
  notif.status = 'granted';
  await R.syncVaultReminders(USER);
  assert.equal(notif.scheduled.length, 3);
  await R.syncVaultReminders(null);
  assert.deepEqual(notif.scheduled.map(n => n.id), ['other'], 'signed out: every vault reminder is cancelled');
  await R.syncVaultReminders(USER);
  await V.clearAccountVault(USER);
  assert.deepEqual(notif.scheduled.map(n => n.id), ['other'], 'deleting the account cancels its reminders');
  platform.OS = 'web';
  await R.syncVaultReminders(USER);
  assert.deepEqual(notif.scheduled.map(n => n.id), ['other'], 'web schedules nothing');
});

test('M10: an entry saved without a file gets its file in place; one that has a file keeps it', async () => {
  reset();
  const other = await V.addVaultEntry(USER, { type: 'other', name: '통장' });
  const bare = await V.addVaultEntry(USER, { type: 'income_proof', name: '소득증명원' });
  const patch = { type: 'income_proof', name: '부모님 소득증명원', issuedAt: '2026-10-01T00:00:00.000Z', expiresAt: null, mimeType: 'application/pdf' };
  const attach = id => V.storeVaultFile(USER, { bytes: new Uint8Array(MAGIC.pdf) }, patch, { extension: 'pdf', attachTo: id });
  const filled = await attach(bare.id);
  assert.deepEqual({ ...filled, fileUri: null }, { ...bare, name: patch.name, issuedAt: patch.issuedAt, mimeType: 'application/pdf', encrypted: true }, 'the same entry');
  assert.deepEqual((await docs()).map(d => d.id), [bare.id, other.id], 'no second entry, same order');
  assert.equal(files('docs').length, 1);
  await assert.rejects(attach(bare.id), /already has a file/);
  await assert.rejects(attach('doc_missing'), /not found/);
  assert.equal(files('docs').length, 1, 'a refused file leaves nothing behind');
  // The startup sweep keeps it, and it opens.
  await V.sweepVaultLeftovers();
  assert.ok(await V.decryptVaultFile(USER, filled));
  // Restored from a backup: listed, but the file is not on this device.
  fs.rmSync(files('docs')[0]);
  assert.equal((await attach(bare.id)).id, bare.id);
  const screen = read('app/document-vault.tsx');
  assert.match(screen, /const canAttach = !editing \|\| needsFile;/);
  assert.match(screen, /needsFile=\{!!editing&&!editing\.source&&\(!editing\.fileUri\|\|missing\.has\(editing\.id\)\)\}/);
  assert.match(screen, /\{\.\.\.patch,mimeType:file\.mimeType\},\{extension:file\.extension,started,attachTo:id\}/);
});

test('vault screen: edit sheet, reminder sync and permission ask, restored-entry cleanup, tap routing', () => {
  const screen = read('app/document-vault.tsx');
  assert.doesNotMatch(screen, /new Date\(issuedDate\)|toISOString\(\)\.split\("T"\)/, 'no UTC date as the 발급일');
  assert.match(screen, /const dates = \{ issuedAt: issuedAtIso\(issuedDate\), expiresAt: expiresDate \? expiresAtIso\(expiresDate\) : null \};/);
  assert.match(screen, /editing \? onEdit\(editing\.id, \{ type: selectedType, name: docName, \.\.\.dates \}, file\) : onAdd\(/);
  assert.match(screen, /void syncVaultReminders\(owner\)/, 'every shown list re-plans the reminders');
  assert.match(screen, /if\(!expiresAt\|\|Platform\.OS==="web"\)return;if\(!\(await requestPermissions\(\)/, 'permission is asked only when a 유효기간 is set');
  assert.match(screen, /onConfirm:\(\)=>void remove\(missingIds,true\)/, 'restored entries are cleared together, after a confirm, re-checked in the queue');
  assert.match(screen, /<AddDocModal key=\{sheetKey\}/, 'each opening starts fresh');
  assert.match(screen, /const requiresHealthConsent = fileUnderNewType && \(selectedType === "health_insurance" \|\| selectedType === "disability_cert"\) && !hasHealthInsuranceConsent;/, 'a type change into 건강보험 or 장애인증명서 asks for the consent');
  assert.match(screen, /const requiresMaskingConfirm = fileUnderNewType && !!RRN_MASKING_INFO\[selectedType\];/, 'a type change into a RRN type asks for the masking check');
  const routing = read('components/PushRouting.tsx');
  assert.match(routing, /if \(data\?\.type === VAULT_REMINDER_TYPE\) \{ router\.push\("\/vault"\); return; \}/);
  assert.match(routing, /useEffect\(\(\) => \{ void syncVaultReminders\(userId \?\? null\)\.catch\(\(\) => \{\}\); \}, \[userId\]\);/, 'login, logout and app start re-plan the reminders');
  assert.doesNotMatch(read('lib/vaultReminders.ts') + read('lib/vaultDates.ts') + read('lib/deadlineDocs.ts'), /fetch\(|console\./, 'reminders log nothing');
  // The only server reads are public programme data and the user's own alert choices; the vault is never sent.
  assert.deepEqual([...new Set(read('lib/vaultReminders.ts').match(/api\.\w+/g))].sort(), ['api.getAlertPreference', 'api.getMyApplications', 'api.getNotificationPreferences', 'api.getProgram', 'api.getSaved']);
  assert.doesNotMatch(read('lib/vaultDates.ts') + read('lib/deadlineDocs.ts'), /api\./);
});

test('tabs: every document type has exactly one tab besides 전체, and app-saved forms sit under 신청서', () => {
  const types = ['resident_register', 'income_proof', 'enrollment_cert', 'leave_cert', 'graduation_cert', 'health_insurance', 'family_relation', 'bank_statement', 'disability_cert', 'other'];
  const tabs = V.VAULT_TABS.filter(t => t.id);
  for (const type of types) {
    assert.deepEqual(tabs.filter(t => V.inVaultTab({ type }, t.id)).map(t => t.id).length, 1, type);
    assert.ok(V.inVaultTab({ type }, ''), '전체');
  }
  const form = { type: 'other', source: { kind: 'official_form', programId: 'p', resourceId: 'r', contentHash: 'h' } };
  assert.deepEqual(tabs.filter(t => V.inVaultTab(form, t.id)).map(t => t.label), ['신청서']);
  assert.deepEqual(tabs.filter(t => V.inVaultTab({ type: 'income_proof', source: { kind: 'filled_form' } }, t.id)).map(t => t.label), ['신청서']);
  assert.deepEqual(V.VAULT_TABS.map(t => t.label), ['전체', '주민·가족', '학교', '소득·보험', '신청서', '기타']);
});

// ---------------------------------------------------------------------------
// 서류 준비 알림, 보기 화면, 여러 장 스캔, 발급처 바로가기
// ---------------------------------------------------------------------------
const DD = require('../lib/deadlineDocs.ts');

const held = (type, issued) => ({ id: `v-${type}`, type, name: type, fileUri: `file:///x/doc_1_${type}.pdf.enc`, mimeType: 'application/pdf', issuedAt: D.issuedAtIso(issued), expiresAt: null, addedAt: '2026-01-01', note: null, encrypted: true });

test('deadline docs: candidates are open deadlines within 30 days, nearest first, at most 10', () => {
  const now = new Date('2026-11-16T03:00:00Z');
  const at = days => new Date(now.getTime() + days * 86_400_000).toISOString();
  const list = [{ id: 'far', deadline: at(40) }, { id: 'past', deadline: at(-1) }, { id: 'none', deadline: null }, { id: 'b', deadline: at(10) }, { id: 'a', deadline: at(2) }];
  assert.deepEqual(DD.deadlineCandidates(list, now).map(p => p.id), ['a', 'b']);
  const many = Array.from({ length: 15 }, (_, i) => ({ id: `p${i}`, deadline: at(1 + i) }));
  assert.equal(DD.deadlineCandidates(many, now).length, DD.MAX_DEADLINE_DOCS_PROGRAMS);
});

test('deadline docs: only known, required papers that are missing or past their window count', () => {
  const now = new Date('2026-11-16T03:00:00Z');
  const program = { id: 'p', title: '청년 월세', deadline: '2026-11-30T14:59:59Z', documents: [
    { name: '주민등록등본', detail: '최근 3개월 이내' },
    { name: '소득금액증명원', detail: null },
    { name: '가족관계증명서', required: false },
    { name: '임대차계약서 사본' },
  ] };
  assert.equal(DD.documentsToPrepare(program, [], now), 2, '등본 and 소득 are missing; the optional one and the unknown one do not count');
  assert.equal(DD.documentsToPrepare(program, [held('resident_register', '2026-10-01'), held('income_proof', '2026-11-01')], now), 0);
  assert.equal(DD.documentsToPrepare(program, [held('resident_register', '2026-06-01'), held('income_proof', '2026-11-01')], now), 1, 'an old 등본 is past 3개월');
  assert.equal(DD.documentsToPrepare(program, [{ ...held('resident_register', '2026-10-01'), fileUri: null }, held('income_proof', '2026-11-01')], now), 1, 'an entry without a file is not in hand');
});

test('deadline docs: 09:00 KST 7 and 3 days before, one reminder a day, none when everything is ready', () => {
  const now = new Date('2026-11-16T03:00:00Z');
  const p = (id, deadline, documents = [{ name: '주민등록등본' }]) => ({ id, title: `혜택 ${id}`, deadline, documents });
  const plan = DD.planDeadlineDocsReminders([p('a', '2026-11-30T14:59:59Z'), p('b', '2026-11-26T14:59:59Z'), p('c', '2026-11-18T14:59:59Z')], [], now);
  assert.deepEqual(plan.map(r => [r.fireAt.toISOString(), r.programId, r.title]), [
    ['2026-11-19T00:00:00.000Z', 'b', '서류 준비 D-7'],
    ['2026-11-23T00:00:00.000Z', 'b', '서류 준비'],
    ['2026-11-27T00:00:00.000Z', 'a', '서류 준비 D-3'],
  ], 'a D-7 and b D-3 share 11-23 (one combined reminder, opening the nearer one); c is under 3 days away');
  assert.equal(plan[0].body, '혜택 b 마감이 7일 남았어요. 아직 준비하지 않은 서류가 1개 있어요.');
  assert.equal(plan[1].body, '관심 혜택 2개의 마감이 다가와요. 아직 준비하지 않은 서류를 확인해 주세요.');
  assert.equal(plan[2].body, '혜택 a 마감이 3일 남았어요. 아직 준비하지 않은 서류가 1개 있어요.');
  assert.deepEqual(DD.planDeadlineDocsReminders([p('a', '2026-11-30T14:59:59Z')], [held('resident_register', '2026-11-10')], now), [], 'ready: no reminder');
  assert.ok(plan.every(r => !/주민|등본/.test(r.body)), 'paper names stay off the lock screen');
});

test('reminder sync: 서류 준비 alerts only for saved programmes whose deadline alert is on, cached, offline-safe', async () => {
  reset();
  notif.scheduled = []; notif.status = 'granted'; auth.user = { id: USER };
  R.deadlineCache.entry = null;
  const soon = new Date(Date.now() + 20 * 86_400_000).toISOString();
  apiState.prefs = { deadline: true }; apiState.fail = false; apiState.calls = 0;
  apiState.saved = [
    { id: 'on', title: '알림 켠 혜택', available: true, effective_deadline: soon },
    { id: 'off', title: '알림 끈 혜택', available: true, effective_deadline: soon },
    { id: 'closed', title: '마감된 혜택', available: false, effective_deadline: soon },
  ];
  apiState.alerts = { on: true, closed: true };
  apiState.programs = { on: { required_documents: [{ document_name: '주민등록등본', description: null, is_required: true }] }, off: { required_documents: [{ document_name: '주민등록등본', description: null, is_required: true }] } };
  await R.syncVaultReminders(USER);
  const deadline = notif.scheduled.filter(n => n.data.type === DD.DEADLINE_DOCS_TYPE);
  assert.deepEqual([...new Set(deadline.map(n => n.data.programId))], ['on']);
  assert.equal(deadline.length, 2, 'D-7 and D-3');
  const calls = apiState.calls;
  await R.syncVaultReminders(USER);
  assert.equal(apiState.calls, calls, 'a second sync within 6 hours reads nothing');
  assert.equal(notif.scheduled.filter(n => n.data.type === DD.DEADLINE_DOCS_TYPE).length, 2, 'and does not double up');
  // Offline: the planned ones stay until a list was read.
  R.deadlineCache.entry = null; apiState.fail = true;
  await R.syncVaultReminders(USER);
  assert.equal(notif.scheduled.filter(n => n.data.type === DD.DEADLINE_DOCS_TYPE).length, 2, 'an unread list cancels nothing');
  apiState.fail = false;
  await R.syncVaultReminders(USER);
  const planned = () => [...new Set(notif.scheduled.filter(n => n.data.type === DD.DEADLINE_DOCS_TYPE).map(n => n.data.programId))].sort();
  const change = async (...ids) => {
    apiState.read = [];
    for (const id of ids) R.replanReminders(USER, id);
    assert.deepEqual(apiState.read, [], 'waits for the last change');
    await new Promise(r => setTimeout(r, 80));
    return apiState.read;
  };
  R.deadlineCache.settleMs = 20;
  // Applied to or given up: the preparation is over, not only after the cache's 6 hours.
  // An older server does not say "done": its application list does.
  for (const [status, left] of [['applied', []], ['waiting', []], ['received', []], ['abandoned', []], ['applying', ['on']]]) {
    apiState.applications = [{ program_id: 'on', current_status: status }];
    await change('on');
    assert.deepEqual(planned(), left, status);
  }
  // The server's flag also counts an application hidden from the history.
  apiState.applications = [];
  apiState.saved = apiState.saved.map(p => ({ ...p, done: p.id === 'on' }));
  assert.deepEqual(await change('on'), ['getSaved']);
  assert.deepEqual(planned(), []);
  apiState.saved = apiState.saved.map(p => ({ ...p, done: false }));
  // Several quick taps: one read of the list and of the changed programme only.
  assert.deepEqual(await change('on', 'on', 'on'), ['getSaved', 'getAlertPreference on', 'getProgram on']);
  assert.deepEqual(planned(), ['on']);
  apiState.alerts.off = true;
  assert.deepEqual(await change('off'), ['getSaved', 'getAlertPreference off', 'getProgram off']);
  assert.deepEqual(planned().length > 0 && R.deadlineCache.entry.programs.map(p => p.id).sort(), ['off', 'on']);
  // A change that could not be read is read at the next sync.
  apiState.alerts.off = false; apiState.fail = true;
  await change('off');
  apiState.fail = false; apiState.read = [];
  await R.syncVaultReminders(USER);
  assert.deepEqual(apiState.read, ['getSaved', 'getAlertPreference off']);
  assert.deepEqual(planned(), ['on']);
  // Signed out while it waited: the account that left gets nothing scheduled.
  apiState.read = []; R.replanReminders(USER, 'on'); auth.user = null;
  await new Promise(r => setTimeout(r, 80));
  assert.deepEqual(apiState.read, []);
  auth.user = { id: USER };
  await R.syncVaultReminders(USER);
  // Ready now: the vault holds a fresh 등본, so the next sync drops the reminders.
  await V.addVaultEntry(USER, { type: 'resident_register', name: '등본', issuedAt: D.issuedAtIso(D.todayVaultDate()) });
  const list = JSON.parse(storage.get(V.vaultStorageKey(USER)));
  fs.mkdirSync(path.join(dir, 'docs/vault', USER), { recursive: true });
  fs.writeFileSync(path.join(dir, 'docs/vault', USER, 'doc_1_ready.pdf.enc'), 'x');
  list[0].fileUri = `file://${dir}/docs/vault/${USER}/doc_1_ready.pdf.enc`;
  storage.set(V.vaultStorageKey(USER), JSON.stringify(list));
  await R.syncVaultReminders(USER);
  assert.equal(notif.scheduled.filter(n => n.data.type === DD.DEADLINE_DOCS_TYPE).length, 0);
  // The 마감 알림 setting off: nothing; offline: the vault reminders still go in.
  R.deadlineCache.entry = null; storage.delete(V.vaultStorageKey(USER));
  apiState.prefs = { deadline: false };
  await R.syncVaultReminders(USER);
  assert.equal(notif.scheduled.filter(n => n.data.type === DD.DEADLINE_DOCS_TYPE).length, 0, 'setting off');
  R.deadlineCache.entry = null; apiState.prefs = { deadline: true }; apiState.fail = true;
  await V.addVaultEntry(USER, { type: 'income_proof', name: 'x', expiresAt: D.expiresAtIso('2099-01-31') });
  await R.syncVaultReminders(USER);
  assert.equal(notif.scheduled.filter(n => n.data.type === D.VAULT_REMINDER_TYPE).length, 2, 'offline: 유효기간 reminders are still scheduled');
  apiState.fail = false;
  await R.syncVaultReminders(null);
  assert.deepEqual(notif.scheduled, [], 'signed out: both kinds are cancelled');
  assert.equal(R.deadlineCache.entry, null, 'and the cache is dropped');
  auth.user = null;
});

test('scan to PDF: several images become one A4 PDF in page order; bad input is refused', async () => {
  const { imagesToPdf, MAX_SCAN_PAGES } = require('../lib/scanPdf.ts');
  const { PDFDocument } = require('pdf-lib');
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');
  const jpg = Buffer.from('/9j/4AAQSkZJRgABAQEASABIAAD/2wBDAAMCAgICAgMCAgIDAwMDBAYEBAQEBAgGBgUGCQgKCgkICQkKDA8MCgsOCwkJDRENDg8QEBEQCgwSExIQEw8QEBD/yQALCAABAAEBAREA/8wABgAQEAX/2gAIAQEAAD8A0s8g/9k=', 'base64');
  const dirScan = path.join(dir, 'scan'); fs.mkdirSync(dirScan, { recursive: true });
  const files = [['a.png', png], ['b.jpg', jpg], ['c.png', png]].map(([n, b]) => { fs.writeFileSync(path.join(dirScan, n), b); return `file://${dirScan}/${n}`; });
  const bytes = await imagesToPdf(files);
  assert.deepEqual([...bytes.slice(0, 5)], [...MAGIC.pdf.slice(0, 5)], '%PDF-');
  const doc = await PDFDocument.load(bytes);
  assert.equal(doc.getPageCount(), 3);
  assert.deepEqual(doc.getPage(0).getSize().width.toFixed(0), '595', 'A4');
  fs.writeFileSync(path.join(dirScan, 'x.gif'), 'GIF89a');
  await assert.rejects(imagesToPdf([`file://${dirScan}/x.gif`]), /Unsupported image/);
  await assert.rejects(imagesToPdf([]), /Page count/);
  await assert.rejects(imagesToPdf(Array(MAX_SCAN_PAGES + 1).fill(files[0])), /Page count/);
  const screen = read('app/document-vault.tsx');
  assert.match(screen, /const \{ imagesToPdf \} = await import\("@\/lib\/scanPdf"\);/, 'the list screen loads pdf-lib only when saving pages');
  assert.doesNotMatch(screen, /^import[^\n]*(scanPdf|pdf-lib)/m);
  assert.match(screen, /finally \{ bytes\.fill\(0\); \}/, 'the built PDF is zeroed after the encrypted save');
});

test('viewer: decrypts in the app, blocks capture while focused, deletes the temp copy on close', () => {
  const viewer = read('app/vault-viewer.tsx');
  assert.match(viewer, /ScreenCapture\.preventScreenCaptureAsync\("vault-viewer"\)/);
  assert.match(viewer, /ScreenCapture\.allowScreenCaptureAsync\("vault-viewer"\)/);
  assert.match(viewer, /enableAppSwitcherProtectionAsync/);
  assert.match(viewer, /const copy = temp\.current; temp\.current = null;\n\s*if \(copy\) void FileSystem\.deleteAsync\(copy, \{ idempotent: true \}\)/, 'temp copy removed on unmount');
  assert.match(viewer, /<PdfRenderer job=\{job\}/, 'PDFs go through the sandboxed renderer');
  assert.doesNotMatch(viewer, /fetch\(|api\.|console\./, 'nothing leaves the device from the viewer');
  const screen = read('app/document-vault.tsx');
  assert.match(screen, /const open=\(doc:StoredDocument\)=>router\.push\(\{pathname:"\/vault-viewer",params:\{id:doc\.id\}\}\);/, '확인 opens the viewer, not the share sheet');
  assert.doesNotMatch(screen, /Sharing\.shareAsync/);
  assert.match(read('app/_layout.tsx'), /<Stack\.Screen name="vault-viewer" options=\{\{ headerShown: false \}\} \/>/);
});

test('issuer links: one catalog, the official issuance page of each paper, matching the server', () => {
  const { DOCUMENT_CATALOG } = require('../lib/documentReadiness.ts');
  const url = type => DOCUMENT_CATALOG.find(e => e.type === type).issuer.url;
  assert.equal(url('resident_register'), 'https://www.gov.kr/mw/AA020InfoCappView.do?HighCtgCD=A01010001&CappBizCD=13100000015');
  assert.equal(url('family_relation'), 'https://efamily.scourt.go.kr/pt/PtFrrpApplrInfoInqW.do?menuFg=02');
  assert.equal(url('income_proof'), 'https://www.gov.kr/mw/AA020InfoCappView.do?CappBizCD=12100000021');
  assert.equal(url('health_insurance'), 'https://www.gov.kr/mw/AA020InfoCappView.do?CappBizCD=SG4CADM2017');
  assert.equal(url('disability_cert'), 'https://www.gov.kr/mw/AA020InfoCappView.do?CappBizCD=14600000273');
  for (const type of ['enrollment_cert', 'leave_cert', 'graduation_cert', 'bank_statement']) assert.equal(url(type), null, type);
  const { ISSUER_HOSTS } = require('../lib/documentIssuance.ts');
  for (const e of DOCUMENT_CATALOG) if (e.issuer.url) assert.ok(e.issuer.url.startsWith('https://') && ISSUER_HOSTS.includes(new URL(e.issuer.url).host), e.issuer.url);
  const server = fs.readFileSync(path.join(root, '../../crates/api/src/agent/documents.rs'), 'utf8');
  for (const type of ['resident_register', 'family_relation', 'income_proof', 'health_insurance']) {
    const u = url(type).replace('HighCtgCD=A01010001&', '');
    assert.ok(server.includes(u.replace('?', '?').split('?')[1].split('&').pop()), `server catalog has ${type}`);
  }
  const screen = read('app/document-vault.tsx');
  assert.doesNotMatch(screen, /issuerUrl/, 'the vault screen keeps no second list of links');
  assert.match(screen, /const entry = DOCUMENT_CATALOG\.find\(e => e\.type === type\);/);
});

test('date pickers: one DateSelect for 발급일·유효기간 and 생년월일; values read as values; errors announced; reminders in the app channel', () => {
  const birth = read('components/BirthDatePicker.tsx');
  assert.match(birth, /<DateSelect\r?\n\s*label="생년월일"/, 'the birth date picker renders DateSelect');
  assert.doesNotMatch(birth, /<Dropdown/, 'no second copy of the three dropdowns');
  const select = read('components/DateSelect.tsx');
  // The button name stays "<label> 연도 선택" (tools/design/check-ui.mjs finds it by that exact name); the choice is its value.
  assert.match(select, /accessibilityLabel=\{`\$\{label\} \$\{name\} 선택`\} accessibilityValue=\{\{ text: `\$\{current \? `\$\{current\}\$\{unit\}` : "선택 안 함"\}\$\{bad \? ", 확인 필요" : ""\}` \}\}/);
  assert.match(read('components/FigmaUI.tsx'), /accessibilityLabel=\{accessibilityLabel\} accessibilityValue=\{accessibilityValue\}/);
  assert.match(read('app/document-vault.tsx'), /AccessibilityInfo\.announceForAccessibility\(VAULT_DATE_MESSAGES\[dateProblem\]\);/);
  const n = read('lib/notifications.ts');
  assert.match(n, /await ensureAndroidChannel\(\);\r?\n\r?\n\s*const id = await Notifications\.scheduleNotificationAsync/);
  assert.match(n, /date: fireAt,\r?\n\s*channelId: ANDROID_CHANNEL_ID,/);
});
