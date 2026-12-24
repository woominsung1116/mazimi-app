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
class ApiRequestError extends Error { constructor(message, status) { super(message); this.status = status; } }
let os, secure, disk, auth, server, calls, told, opened;
/** The server's rule: a token moves to another account only with the secret its row holds. */
function fakeServer({ old = false } = {}) {
  const rows = new Map();
  return {
    rows, down: false,
    register(token, _platform, secret) {
      if (this.down) throw new Error('offline');
      const row = rows.get(token), user = auth.user.id;
      if (row && row.user !== user && (old || !row.secret || row.secret !== secret)) throw new ApiRequestError('taken', 409);
      rows.set(token, { user, secret: old ? null : secret ?? (row?.user === user ? row.secret : null) });
    },
    release({ token, user_id, device_secret }) {
      if (this.down) throw new Error('offline');
      if (old) throw Object.assign(new Error('no route'), { status: 404 });
      const row = rows.get(token);
      const released = row?.user === user_id && row.secret === device_secret;
      if (released) rows.delete(token);
      return { success: true, released };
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
  delete require.cache[require.resolve('../lib/popups.ts')];
  const N = require('../lib/notifications.ts'), P = require('../lib/pushNotice.ts'), U = require('../lib/popups.ts');
  U.popups.gapMs = 0;
  P.setPushNoticeHost({ ask: notice => told.push(notice), toast: text => told.push({ toast: text }) });
  return { N, P, U };
}
let account;
const called = (name, fn) => async (...args) => { calls.push(name); return fn(...args); };
const later = (ms = 20) => new Promise(r => setTimeout(r, ms));
const shims = {
  react: { useEffect: () => {}, useState: v => [v, () => {}] },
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
  './api': { ApiRequestError, api: {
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
  told[0].onConfirm(); await later();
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
  told[0].onCancel(); await later();
  await P.checkPushAtStart('user-a');
  assert.equal(told.length, 1);
  told[0].onConfirm(); await later();
  assert.equal(os.asked, 1);
  assert.equal(server.rows.size, 1);
});

test('told is what the person closed, for each account: a pop-up that was never drawn, or another account, does not count', async () => {
  const { P } = reset();
  P.setPushNoticeHost(null);
  await P.checkPushAtStart('user-a');
  P.setPushNoticeHost({ ask: notice => told.push(notice), toast: () => {} });
  await P.checkPushAtStart('user-a');
  assert.equal(told.length, 1, 'nothing was shown the first time');
  await P.checkPushAtStart('user-a');
  assert.equal(told.length, 2, 'the app was closed with the pop-up open');
  told[1].onCancel(); await later();
  await P.checkPushAtStart('user-a');
  assert.equal(told.length, 2);
  auth.user = { id: 'user-b' };
  await P.checkPushAtStart('user-b');
  assert.equal(told.length, 3, 'the second account on this phone');
  told[2].onConfirm(); await later();
  assert.equal(disk.has(P.TOLD_KEY), false, 'allowed: a later loss is told anew');
});

test('the notice waits until no other pop-up is up, and only for the account it is for', async () => {
  const { P, U } = reset(); U.popups.gapMs = 30;
  const close = U.popupOpened();
  await P.checkPushAtStart('user-a'); await later(60);
  assert.deepEqual(told, [], '이어 신청 is up');
  close(); close();
  assert.deepEqual(told, [], 'and is still fading out');
  await later(60);
  assert.equal(told.length, 1);
  // The other way round: one that opens by itself waits for the notice.
  let resumed = 0;
  const closeNotice = U.popupOpened();
  U.whenNoPopup(() => resumed++); await later(60);
  assert.equal(resumed, 0);
  closeNotice(); await later(60);
  assert.equal(resumed, 1);
  const closeOther = U.popupOpened(), giveUp = U.whenNoPopup(() => resumed++);
  giveUp(); closeOther(); await later(60);
  assert.equal(resumed, 1, 'given up');
  // Two that ask at the same moment do not both open.
  const order = [];
  U.whenNoPopup(() => order.push('a')); U.whenNoPopup(() => order.push('b'));
  assert.deepEqual(order, ['a']); await later(60);
  assert.deepEqual(order, ['a', 'b']);
  // Signed out, or allowed in the settings, while it waited.
  for (const change of [() => { auth.user = { id: 'user-b' }; }, async () => { os.status = 'granted'; await P.recheckPush(); }]) {
    auth.user = { id: 'user-a' }; os.status = 'undetermined'; told = []; disk.clear();
    const other = U.popupOpened();
    await P.checkPushAtStart('user-a'); await change(); other(); await later(60);
    assert.deepEqual(told, []);
  }
});

test('the survey on 탐색 does not open over a pop-up that came up while the server was asked', async () => {
  reset(); const U = require('../lib/popups.ts'); U.popups.gapMs = 20;
  let answer, opened = [], asked = 0;
  const jsx = require.extensions['.tsx'];
  require.extensions['.tsx'] = (module, filename) => module._compile(ts.transpileModule(fs.readFileSync(filename, 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true, jsx: ts.JsxEmit.ReactJSX } }).outputText, filename);
  const fakes = {
    react: { __esModule: true, default: {}, useEffect: run => { run(); }, useRef: current => ({ current }), useState: v => [v, next => { if (next) opened.push(next); }] },
    'react/jsx-runtime': {}, 'react-native': { StyleSheet: { create: x => x }, Platform: platform }, '@react-navigation/native': { useIsFocused: () => true },
    '@tanstack/react-query': { useQueryClient: () => ({}), useQuery: () => ({ isError: false, data: { survey: { id: 's1' } }, dataUpdatedAt: 0 }) },
    'react-native-safe-area-context': {}, '@/constants/theme': { fig: { color: {}, text: {} } }, '@/constants/categoryStyle': { CATEGORY_STYLE: { education: {}, employment: {} } },
    '@/lib/api': { api: { surveyAction: () => { asked++; return new Promise(r => { answer = r; }); } } }, '@/store/auth': { useAuthStore: Object.assign(pick => pick(auth), { getState: () => auth }) },
    '@/lib/survey': { availableSurvey: s => s }, '@/lib/popups': U, './Text': {}, './Tappable': {}, './Modal': {}, './FigmaUI': { figmaAssets: {} },
    '../assets/categories/policy.png': 0,
  };
  const before = { ...shims }; Object.assign(shims, fakes);
  const setTimer = global.setTimeout;
  try {
    const { useQuickSurvey } = require('../components/QuickSurvey.tsx');
    global.setTimeout = (run, ms) => ms === 900 ? setTimer(run, 60) : 0; // the quiet interval; not the end-of-day recheck
    useQuickSurvey('interest', true, true);
    global.setTimeout = setTimer;
    await later(100);
    assert.equal(asked, 1);
    const close = U.popupOpened(); // the push notice, while the server is slow
    answer(); await later(60);
    assert.deepEqual(opened, []);
    close(); await later(60);
    assert.deepEqual(opened.map(s => s.survey.id), ['s1']);
  } finally {
    global.setTimeout = setTimer; require.extensions['.tsx'] = jsx;
    for (const k of Object.keys(shims)) delete shims[k]; Object.assign(shims, before);
  }
});

test('every Modal is counted, and what opens by itself waits its turn', () => {
  const files = ['app', 'components'].flatMap(dir => fs.readdirSync(path.join(root, dir), { recursive: true }).map(f => path.join(dir, f)))
    .filter(f => f.endsWith('.tsx') && f !== path.join('components', 'Modal.tsx'));
  for (const file of files) {
    for (const [, names] of read(file).matchAll(/import \{([^}]*)\} from ["']react-native["']/g)) assert.doesNotMatch(names, /\bModal\b/, file);
  }
  assert.match(read('components/Modal.tsx'), /useEffect\(\(\) => up \? popupOpened\(\) : undefined, \[up\]\)/);
  assert.match(read('components/ResumeApplicationDialog.tsx'), /return whenNoPopup\(\(\) => \{ shownThisLaunch = true;/);
  assert.match(read('components/QuickSurvey.tsx'), /cancel = whenNoPopup\(/);
  assert.match(read('components/AiTrainingConsentDialog.tsx'), /usePopupTurn\(promptOnEntry\(/);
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
  await P.checkPushAfterTurningOn();
  assert.deepEqual(told, [{ toast: '푸시 알림은 마지미 앱으로 와요.' }], 'a toast, once');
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

test('a release that removed nothing is not done: asked again, but the screen is cleared once, and not for ever', async () => {
  const { N, P } = reset(); os.status = 'granted';
  await P.checkPushAtStart('user-a');
  server.rows.get(os.token).secret = null; // registered while an older server was live
  auth.user = null;
  const now = Date.now, day = 86_400_000, releases = () => calls.filter(c => c === 'release').length;
  await N.releasePushWhenSignedOut(); await N.releasePushWhenSignedOut();
  assert.equal(releases(), 1, 'not at every return');
  try {
    Date.now = () => now() + day;
    await N.releasePushWhenSignedOut(); await N.releasePushWhenSignedOut();
    assert.equal(releases(), 2, 'once a day');
    assert.equal(os.dismissed, 1, 'not the next notifications too');
    Date.now = () => now() + 30 * day;
    await N.releasePushWhenSignedOut(); await N.releasePushWhenSignedOut();
  } finally { Date.now = now; }
  assert.equal(calls.filter(c => c === 'release').length, 2, 'the server gives it to the next account by now');
  assert.equal(secure.has('mazimi_push_owners'), false);
});

test('a release the server could not answer is repeated at the next return, not a day later', async () => {
  const { N, P } = reset(); os.status = 'granted';
  await P.checkPushAtStart('user-a');
  auth.user = null;
  const release = server.release;
  for (const status of [0, 429, 503]) {
    server.release = () => { throw new ApiRequestError('later', status); };
    await N.releasePushWhenSignedOut();
    assert.equal(server.rows.size, 1);
  }
  server.release = release;
  await N.releasePushWhenSignedOut();
  assert.equal(server.rows.size, 0);
});

test('a takeover ends the other account here: nothing of it is released later', async () => {
  const { N, P } = reset(); os.status = 'granted';
  await P.checkPushAtStart('user-a');
  auth.user = { id: 'user-b' };
  const release = server.release; server.release = () => { throw new Error('timeout'); };
  assert.equal(await N.pushReach(false), 'ready');
  server.release = release;
  assert.deepEqual(JSON.parse(secure.get('mazimi_push_owners')).map(o => o.userId), ['user-b']);
  const before = calls.filter(c => c === 'release').length;
  await N.pushReach(false);
  assert.equal(calls.filter(c => c === 'release').length, before);
});

test('an ordinary sign-out leaves nothing to release', async () => {
  const { N, P } = reset(); os.status = 'granted';
  await P.checkPushAtStart('user-a');
  server.rows.clear();
  await N.pushTokenUnregistered(os.token, 'user-a');
  auth.user = null;
  await N.releasePushWhenSignedOut();
  assert.equal(calls.includes('release'), false);
  assert.equal(os.dismissed, 1);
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
  assert.equal(await N.pushReach(false), 'refused');
  await P.checkPushAfterTurningOn();
  assert.deepEqual(told.map(n => n.confirm), ['확인'], 'no useless retry');
  assert.match(told[0].message, /^다른 계정에 등록된 기기예요\./);
  ({ N, P } = reset()); os.status = 'granted'; secure.broken = true;
  assert.equal(await N.pushReach(false), 'ready');
});

test('먼저 알려 주기 is offered only when the server sends it', () => {
  assert.match(read('app/agent-history.tsx'), /proactive\.data\?\.available === true \? proactive\.data\.settings : undefined/);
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

test('every place that turns an alert on uses the shared check', () => {
  for (const file of ['app/programs/[id].tsx', 'app/benefit-assistant.tsx', 'app/agent-history.tsx', 'app/(tabs)/profile.tsx', 'app/(tabs)/agent.tsx']) {
    assert.match(read(file), /void checkPushAfterTurningOn\(\)/, file);
  }
  assert.match(read('app/(tabs)/agent.tsx'), /api\.getAgentConversation\(openConversation\)/);
});

test('내 정보 변경 알림 is not offered: nothing sends it', () => {
  assert.doesNotMatch(read('app/(tabs)/profile.tsx'), /label: "내 정보 변경 알림"/);
});
