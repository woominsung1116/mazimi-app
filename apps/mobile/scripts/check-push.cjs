// Push on this phone: an alert that is on versus a phone that can receive it,
// which account the phone's token belongs to, and where a tapped push leads.
// Runs the shipped lib/notifications.ts, lib/pushNotice.ts and lib/pushTarget.ts
// with a fake OS, key store and server. Nothing is sent anywhere.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const Module = require('node:module');
const nodeCrypto = require('node:crypto');
const ts = require('typescript');
const root = path.resolve(__dirname, '..');
const read = file => fs.readFileSync(path.join(root, file), 'utf8');
require.extensions['.ts'] = (module, filename) => module._compile(ts.transpileModule(fs.readFileSync(filename, 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true } }).outputText, filename);

const platform = { OS: 'ios' };
let os, secure, disk, auth, server, calls, told, opened;
/** The server's rule: a token moves to another account only with the secret its row holds. */
function fakeServer({ old = false } = {}) {
  const rows = new Map();
  return {
    rows, down: false,
    register(token, _platform, secret) {
      if (this.down) throw new Error('offline');
      const row = rows.get(token), user = auth.user.id;
      if (row && row.user !== user && (old || !row.secret || row.secret !== secret)) throw Object.assign(new Error('taken'), { status: 409 });
      rows.set(token, { user, secret: old ? null : secret ?? (row?.user === user ? row.secret : null) });
    },
    release({ token, user_id, device_secret }) {
      if (this.down) throw new Error('offline');
      if (old) throw Object.assign(new Error('no route'), { status: 404 });
      const row = rows.get(token);
      if (row && row.user === user_id && row.secret === device_secret) rows.delete(token);
    },
  };
}
function reset(options) {
  platform.OS = 'ios';
  os = { status: 'undetermined', canAskAgain: true, answer: 'granted', asked: 0, dismissed: 0, token: 'ExponentPushToken[phone]', device: true };
  secure = new Map(); disk = new Map(); auth = { user: { id: 'user-a' }, isLoading: false, sessionError: false };
  server = fakeServer(options); calls = []; told = []; opened = 0;
  account = { deadline: true, alerts_on: true, push: true, available: false, proactive: false };
  delete require.cache[require.resolve('../lib/notifications.ts')];
  delete require.cache[require.resolve('../lib/pushNotice.ts')];
  const N = require('../lib/notifications.ts'), P = require('../lib/pushNotice.ts');
  P.setPushNoticeHost(notice => told.push(notice));
  return { N, P };
}
let account;
const called = (name, fn) => async (...args) => { calls.push(name); return fn(...args); };
const shims = {
  'react-native': { Platform: platform, Linking: { openSettings: async () => { opened++; } } },
  'expo-device': { get isDevice() { return os.device; } },
  'expo-crypto': { getRandomBytes: n => new Uint8Array(nodeCrypto.randomBytes(n)) },
  'expo-secure-store': {
    WHEN_UNLOCKED_THIS_DEVICE_ONLY: 6,
    getItemAsync: async k => { if (secure.broken) throw new Error('locked'); return secure.get(k) ?? null; },
    setItemAsync: async (k, v, o) => { if (secure.broken) throw new Error('locked'); assert.equal(o?.keychainAccessible, 6, 'never copied to another phone by a backup'); secure.set(k, v); },
    deleteItemAsync: async k => { secure.delete(k); },
  },
  'expo-notifications': {
    AndroidImportance: { HIGH: 4 }, SchedulableTriggerInputTypes: { DATE: 'date' },
    setNotificationHandler: () => {}, setNotificationChannelAsync: async () => { calls.push('channel'); },
    getPermissionsAsync: async () => ({ status: os.status, canAskAgain: os.canAskAgain }),
    requestPermissionsAsync: async () => { if (os.status === 'undetermined') { os.asked++; os.status = os.answer; os.canAskAgain = os.answer === 'granted'; } return { status: os.status, canAskAgain: os.canAskAgain }; },
    getExpoPushTokenAsync: async () => ({ data: os.token }),
    dismissAllNotificationsAsync: async () => { os.dismissed++; },
  },
  '@react-native-async-storage/async-storage': { __esModule: true, default: { getItem: async k => disk.get(k) ?? null, setItem: async (k, v) => { disk.set(k, v); }, removeItem: async k => { disk.delete(k); } } },
  '@/store/auth': { useAuthStore: { getState: () => auth } },
  './notify': { notify: title => told.push({ title }) },
  './api': { api: {
    registerPushToken: called('register', (...a) => server.register(...a)),
    releasePushToken: called('release', a => server.release(a)),
    getNotificationPreferences: called('preferences', () => ({ deadline: account.deadline, alerts_on: account.alerts_on, channels: { push: account.push } })),
    getAgentProactive: called('proactive', () => ({ available: account.available, settings: { weekly_briefing: account.proactive } })),
  } },
};
const load = Module._load;
Module._load = function (request, ...rest) { return shims[request] ?? load.call(this, request, ...rest); };
console.warn = () => {};

test('a switch asks once, registers, and says nothing when the phone can receive', async () => {
  const { P } = reset();
  await P.checkPushAfterTurningOn();
  assert.equal(os.asked, 1);
  assert.equal(server.rows.get(os.token).user, 'user-a');
  assert.deepEqual(told, []);
});

test('a refusal shows the way to the settings, on each switch and never again by itself', async () => {
  const { P } = reset(); os.answer = 'denied';
  await P.checkPushAfterTurningOn();
  assert.deepEqual(told.map(n => n.confirm), ['설정 열기']);
  told[0].onConfirm();
  assert.equal(opened, 1);
  await P.checkPushAtStart('user-a'); await P.checkPushAtStart('user-a');
  assert.equal(told.length, 1, 'no start repeats it');
  await P.checkPushAfterTurningOn();
  assert.equal(told.length, 2);
  assert.equal(os.asked, 1);
  // Allowed in the settings: registered on return; a later refusal is told anew.
  os.status = 'granted';
  await P.recheckPush();
  assert.equal(server.rows.size, 1);
  os.status = 'denied'; os.canAskAgain = false;
  await P.checkPushAtStart('user-a');
  assert.equal(told.length, 3);
});

test('a reinstalled app or a new phone with an alert on is told once at start; the OS question waits for the tap', async () => {
  const { P } = reset();
  await P.checkPushAtStart('user-a');
  assert.equal(os.asked, 0);
  assert.deepEqual(told.map(n => n.confirm), ['허용하기']);
  await P.checkPushAtStart('user-a');
  assert.equal(told.length, 1);
  told[0].onConfirm();
  await new Promise(r => setTimeout(r, 20));
  assert.equal(os.asked, 1);
  assert.equal(server.rows.size, 1);
});

test('nothing on, or an older server that cannot say: no pop-up at start', async () => {
  for (const change of [{ alerts_on: false }, { alerts_on: undefined }, { deadline: false }, { push: false }, { alerts_on: false, proactive: true }]) {
    const { P } = reset(); Object.assign(account, change);
    await P.checkPushAtStart('user-a');
    assert.deepEqual(told, [], JSON.stringify(change));
  }
  const { P } = reset(); Object.assign(account, { alerts_on: false, available: true, proactive: true });
  await P.checkPushAtStart('user-a');
  assert.equal(told.length, 1, 'a 먼저 알려 주기 switch the server sends for');
});

test('allowed but not registered is not "ready": it says so after a switch and tries again on return', async () => {
  const { P } = reset(); os.status = 'granted'; server.down = true;
  await P.checkPushAfterTurningOn();
  assert.deepEqual(told.map(n => n.confirm), ['다시 시도']);
  server.down = false;
  await P.recheckPush();
  assert.equal(server.rows.size, 1);
  const before = calls.length;
  await P.recheckPush();
  assert.equal(calls.length, before, 'a ready phone is not registered at every return');
});

test('web and simulators register nothing', async () => {
  const { P } = reset(); platform.OS = 'web';
  await P.checkPushAfterTurningOn();
  assert.deepEqual(told.map(n => n.title), ['푸시 알림은 마지미 앱으로 와요.']);
  platform.OS = 'ios'; os.device = false;
  await P.checkPushAfterTurningOn(); await P.checkPushAtStart('user-a');
  assert.equal(told.length, 1); assert.deepEqual(calls, []);
});

test('a sign-out the server never saw is finished later, and the next account gets its own alerts', async () => {
  const { N, P } = reset(); os.status = 'granted';
  await P.checkPushAtStart('user-a');
  auth.user = null; server.down = true;
  await N.releasePushWhenSignedOut();
  assert.equal(server.rows.get(os.token).user, 'user-a', 'offline: still registered');
  assert.equal(os.dismissed, 1, 'its delivered alerts leave the screen at once');
  server.down = false;
  await N.releasePushWhenSignedOut();
  assert.equal(server.rows.size, 0, 'nobody signed in: nobody is alerted here');
  const before = calls.length;
  await N.releasePushWhenSignedOut();
  assert.equal(calls.length, before, 'done once');
});

test('the next account takes the phone over at once when it signs in first', async () => {
  const { N, P } = reset(); os.status = 'granted';
  await P.checkPushAtStart('user-a');
  auth.user = { id: 'user-b' };
  assert.equal(await N.pushReach(false), 'ready');
  assert.equal(server.rows.get(os.token).user, 'user-b');
  // Back to A: the release of B is over before A registers.
  auth.user = null; const release = N.releasePushWhenSignedOut();
  auth.user = { id: 'user-a' }; const again = N.pushReach(false);
  await Promise.all([release, again]);
  assert.equal(server.rows.get(os.token).user, 'user-a');
});

test('a session that is only unconfirmed keeps its registration', async () => {
  for (const state of [{ isLoading: true }, { sessionError: true }]) {
    const { N, P } = reset(); os.status = 'granted';
    await P.checkPushAtStart('user-a');
    Object.assign(auth, { user: null }, state);
    await N.releasePushWhenSignedOut();
    assert.equal(server.rows.size, 1);
  }
});

test('an older server and a locked key store: registration works as before', async () => {
  let { N, P } = reset({ old: true }); os.status = 'granted';
  await P.checkPushAtStart('user-a');
  assert.equal(server.rows.size, 1);
  auth.user = { id: 'user-b' };
  assert.equal(await N.pushReach(false), 'unregistered', 'refused, and said so');
  ({ N, P } = reset()); os.status = 'granted'; secure.broken = true;
  assert.equal(await N.pushReach(false), 'ready');
});

test('a tapped push opens what it is about', () => {
  const { pushTarget } = require('../lib/pushTarget.ts');
  const id = '11111111-1111-4111-8111-111111111111';
  assert.equal(pushTarget({ type: 'program_deadline', programId: id }), `/programs/${id}`);
  assert.equal(pushTarget({ type: 'run_done', conversationId: id }), `/agent?conversationId=${id}`);
  assert.equal(pushTarget({ type: 'run_done', conversationId: '../x' }), '/agent');
  assert.equal(pushTarget({ type: 'weekly_briefing' }), '/agent');
  assert.equal(pushTarget({ type: 'change_impact' }), '/manage');
  assert.equal(pushTarget({ type: 'program_deadline', programId: 'x' }), null);
  assert.equal(pushTarget(undefined), null);
  // The kinds the worker sends.
  const worker = fs.readFileSync(path.join(root, '../../crates/worker/src/assistant_agent.rs'), 'utf8');
  for (const kind of ['run_done', 'weekly_briefing', 'change_impact']) assert.ok(worker.includes(`kind: "${kind}"`), kind);
});

test('every place that turns an alert on uses the shared check, and no switch is offered that sends nothing', () => {
  for (const file of ['app/programs/[id].tsx', 'app/benefit-assistant.tsx', 'app/agent-history.tsx', 'app/(tabs)/profile.tsx', 'app/(tabs)/agent.tsx']) {
    assert.match(read(file), /void checkPushAfterTurningOn\(\)/, file);
  }
  assert.doesNotMatch(read('app/(tabs)/profile.tsx'), /label: "내 정보 변경 알림"/);
  assert.match(read('app/agent-history.tsx'), /proactive\.data\?\.available === true \? proactive\.data\.settings : undefined/);
  assert.match(read('app/(tabs)/agent.tsx'), /api\.getAgentConversation\(openConversation\)/);
});
