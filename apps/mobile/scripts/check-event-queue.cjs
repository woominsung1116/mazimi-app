// Behaviour events: the on-device queue (lib/eventQueue.ts) keeps event ids
// across retries, sends a member's events only under that member, drops what
// the server refuses or what is too old, and never loses an event queued
// during a send. Then a scan: every external link goes through
// lib/openExternalUrl.ts (one outbound_click), and no event carries free text.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const ts = require("typescript");

const root = path.join(__dirname, "..");
const read = (file) => fs.readFileSync(path.join(root, file), "utf8");
const Q = (() => {
  const module = { exports: {} };
  const source = ts.transpileModule(read("lib/eventQueue.ts"), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  new Function("require", "module", "exports", source)(() => { throw new Error("eventQueue.ts must stay dependency-free"); }, module, module.exports);
  return module.exports;
})();

function memory() {
  const map = new Map();
  return { map, getItem: async (k) => map.get(k) ?? null, setItem: async (k, v) => { map.set(k, v); } };
}
const NOW = Date.parse("2026-12-09T00:00:00Z");
let seq = 0;
const ev = (member, extra = {}) => ({ event_id: `e-${++seq}`, event_type: "app_open", occurred_at: new Date(NOW - 1000).toISOString(), member, ...extra });
const queued = async (storage) => JSON.parse((await storage.getItem(Q.STORAGE_KEY)) ?? "[]");

test("a failed send keeps the batch and the retry sends the same event ids", async () => {
  const storage = memory();
  await Q.enqueue(storage, ev("u-1"), NOW);
  await Q.enqueue(storage, ev(null), NOW);
  const sent = [];
  let status = 0;
  const send = async (events, audience) => { sent.push([audience, events.map(e => e.event_id)]); return status; };
  assert.equal(await Q.flush(storage, send, "u-1", NOW), 0);
  assert.equal((await queued(storage)).length, 2, "network failure keeps everything");
  for (const retryable of [401, 429, 500, 503]) {
    status = retryable;
    assert.equal(await Q.flush(storage, send, "u-1", NOW), 0, String(retryable));
  }
  status = 200;
  assert.equal(await Q.flush(storage, send, "u-1", NOW), 2);
  assert.deepEqual(await queued(storage), []);
  const ids = sent.filter(([a]) => a === "member").map(([, e]) => e.join());
  assert.equal(new Set(ids).size, 1, "every retry of the member batch carries the same ids");
  // The wire event has no member id.
  const wire = [];
  await Q.enqueue(storage, ev("u-1"), NOW);
  await Q.flush(storage, async (events) => { wire.push(...events); return 200; }, "u-1", NOW);
  assert.equal("member" in wire[0], false);
});

test("member events go only under that member; signed out, only non-member events go", async () => {
  const storage = memory();
  await Q.enqueue(storage, ev("u-1"), NOW);
  await Q.enqueue(storage, ev("u-2"), NOW);
  await Q.enqueue(storage, ev(null), NOW);
  const sent = [];
  const send = async (events, audience) => { sent.push([audience, events.length]); return 200; };
  assert.equal(await Q.flush(storage, send, null, NOW), 1);
  assert.deepEqual(sent, [["anonymous", 1]]);
  assert.equal(await Q.flush(storage, send, "u-2", NOW), 1);
  assert.deepEqual(sent.at(-1), ["member", 1]);
  assert.deepEqual((await queued(storage)).map(e => e.member), ["u-1"], "another account's events wait for that account");
});

test("a refused batch is dropped; old and excess events are dropped", async () => {
  const storage = memory();
  await Q.enqueue(storage, ev(null), NOW);
  for (const refused of [400, 413, 422]) assert.equal(Q.settled(refused), true);
  assert.equal(await Q.flush(storage, async () => 400, null, NOW), 1);
  assert.deepEqual(await queued(storage), []);

  await Q.enqueue(storage, ev(null, { occurred_at: new Date(NOW - Q.MAX_AGE_MS - 1).toISOString() }), NOW);
  await Q.enqueue(storage, ev(null), NOW);
  assert.equal((await queued(storage)).length, 1, "older than 7 days: gone");

  for (let i = 0; i < Q.MAX_EVENTS + 20; i++) await Q.enqueue(storage, ev(null), NOW);
  const kept = await queued(storage);
  assert.equal(kept.length, Q.MAX_EVENTS);
  assert.equal(kept.at(-1).event_id, `e-${seq}`, "the newest are kept");
});

test("batches hold at most 50 and stop at the first one to retry", async () => {
  const storage = memory();
  for (let i = 0; i < 120; i++) await Q.enqueue(storage, ev("u-1"), NOW);
  const sizes = [];
  let calls = 0;
  const send = async (events) => { sizes.push(events.length); return ++calls === 2 ? 503 : 200; };
  assert.equal(await Q.flush(storage, send, "u-1", NOW), 50);
  assert.deepEqual(sizes, [50, 50]);
  assert.equal((await queued(storage)).length, 70);
});

test("an event queued while a send is in flight is kept", async () => {
  const storage = memory();
  await Q.enqueue(storage, ev(null), NOW);
  let release;
  const gate = new Promise(r => { release = r; });
  const flushing = Q.flush(storage, async () => { await gate; return 200; }, null, NOW);
  const late = ev(null);
  const queuing = Q.enqueue(storage, late, NOW);
  release();
  await Promise.all([flushing, queuing]);
  assert.deepEqual((await queued(storage)).map(e => e.event_id), [late.event_id]);
});

test("storage is written only when the queue changes; sign-out purges that member", async () => {
  const storage = memory();
  let writes = 0;
  const setItem = storage.setItem;
  storage.setItem = async (k, v) => { writes++; await setItem(k, v); };
  await Q.enqueue(storage, ev("u-1"), NOW);
  await Q.enqueue(storage, ev("u-2"), NOW);
  await Q.enqueue(storage, ev(null), NOW);
  writes = 0;
  // Nothing old, nothing sent (all retry): no write at all.
  assert.equal(await Q.flush(storage, async () => 503, "u-1", NOW), 0);
  assert.equal(writes, 0);
  await Q.purgeMember(storage, "u-3");
  assert.equal(writes, 0, "purging a member with nothing queued writes nothing");
  await Q.purgeMember(storage, "u-1");
  assert.deepEqual((await queued(storage)).map(e => e.member), ["u-2", null]);
});

test("only a UUID is sent as a programme id", () => {
  assert.equal(Q.programId("3f2b8c1e-9a4d-4e2f-8b1a-2c3d4e5f6a7b"), "3f2b8c1e-9a4d-4e2f-8b1a-2c3d4e5f6a7b");
  for (const bad of ["p-1", "", null, undefined, "3f2b8c1e9a4d4e2f8b1a2c3d4e5f6a7b"]) assert.equal(Q.programId(bad), undefined, String(bad));
});

test("a search is counted once it settles, never per typed prefix", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const tracked = [];
  const auth = { getState: () => ({ user: null, token: null, isLoading: false }), subscribe: () => () => {} };
  const module = { exports: {} };
  const source = ts.transpileModule(read("lib/analytics.ts"), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const deps = {
    "@react-native-async-storage/async-storage": { default: {} },
    "expo-crypto": { randomUUID: () => `id-${tracked.length}` },
    "react-native": { AppState: { addEventListener() {} } },
    "../store/auth": { useAuthStore: auth },
    "./apiBaseUrl": { API_BASE_URL: "" },
    "./eventQueue": { ...Q, enqueue: async (_s, e) => { tracked.push([e.event_type, e.attrs?.category]); } },
  };
  new Function("require", "module", "exports", source)(name => deps[name], module, module.exports);
  const A = module.exports;
  const result = (category) => ({ event: "search", input: { source: "explore", attrs: { category, result_bucket: "1-5" } } });
  // Typing: each debounced prefix loads within 2 s of the last.
  for (const q of ["ㅊ", "청", "청년"]) { A.noteSearch(q, null); A.noteSearch(q, result("housing")); t.mock.timers.tick(1_000); }
  assert.deepEqual(tracked, []);
  t.mock.timers.tick(1_000);
  assert.deepEqual(tracked, [["search", "housing"]], "only the query that rested");
  // The same search again (a refetch) is not counted twice.
  A.noteSearch("청년", result("housing"));
  t.mock.timers.tick(5_000);
  assert.equal(tracked.length, 1);
  // Submitted: counted as soon as its results are in.
  A.submitSearch("월세");
  A.noteSearch("월세", null);
  A.noteSearch("월세", result("living"));
  assert.deepEqual(tracked.at(-1), ["search", "living"]);
  // Leaving the screen sends the last loaded search; a query still loading is dropped.
  A.noteSearch("장학", result("education"));
  A.noteSearch("장학금", null);
  A.leaveSearch();
  assert.equal(tracked.length, 2);
  A.noteSearch("장학금", result("education"));
  A.leaveSearch();
  assert.deepEqual(tracked.at(-1), ["search", "education"]);
});

test("search attributes are buckets and tokens, never text", () => {
  assert.deepEqual([0, 1, 5, 6, 20, 21, 900].map(Q.resultBucket), ["0", "1-5", "1-5", "6-20", "6-20", "21+", "21+"]);
  assert.equal(Q.token("housing"), "housing");
  for (const text of ["청년 월세", "Rent", "a b", "", null, undefined, "x".repeat(41)]) assert.equal(Q.token(text), undefined, String(text));
  const explore = read("app/(tabs)/explore.tsx");
  const call = explore.slice(explore.indexOf("const attrs = { category"), explore.indexOf("};", explore.indexOf("const attrs = { category")));
  assert.doesNotMatch(call, /\bq:|query[,}]|search[,}]/, "the typed search text is not an attribute");
});

test("every external link opens through lib/openExternalUrl.ts", () => {
  const files = [];
  const walk = (dir) => { for (const name of fs.readdirSync(path.join(root, dir))) { const rel = path.join(dir, name); if (fs.statSync(path.join(root, rel)).isDirectory()) walk(rel); else if (/\.tsx?$/.test(name)) files.push(rel); } };
  for (const dir of ["app", "components", "lib"]) walk(dir);
  const direct = files.filter(f => f !== path.join("lib", "openExternalUrl.ts")).flatMap(f => {
    const lines = read(f).split("\n");
    return lines.filter(line => /Linking\.openURL\(|window\.open\(\s*[a-z]/i.test(line) && !/window\.open\('about:blank'/.test(line)).map(() => f);
  });
  // The KOSAF link opens in the in-app browser (counted first); the system browser is its fallback.
  assert.deepEqual(direct, [path.join("components", "ConditionFields.tsx")]);
  assert.match(read("components/ConditionFields.tsx"), /countOutboundClick\(\{ source: 'other', linkKind: 'other' \}\); void WebBrowser\.openBrowserAsync/);
});

test("every filter code the app sends is on the server's list (else it is counted as other)", () => {
  const fields = read("constants/fields.ts");
  const tabs = (name) => [...fields.slice(fields.indexOf(`export const ${name}`), fields.indexOf("] as const", fields.indexOf(`export const ${name}`))).matchAll(/value: "([a-z_]+)"/g)].map(m => m[1]);
  const rust = (file) => fs.readFileSync(path.join(root, "../../crates/core/src", file), "utf8");
  const codes = (source, name) => {
    const start = source.indexOf(`pub const ${name}`);
    return [...source.slice(start, source.indexOf("];", start)).matchAll(/\("([a-z_]+)",|"([a-z_]+)"/g)].map(m => m[1] ?? m[2]);
  };
  const categories = rust("categories.rs");
  const providers = tabs("PROVIDER_TABS"), fieldCodes = tabs("FIELD_TABS");
  assert.ok(providers.length >= 3 && fieldCodes.length >= 6, "the app's tab lists were read");
  for (const code of providers) assert.ok(codes(categories, "PROVIDERS").includes(code), `provider ${code}`);
  for (const code of fieldCodes) assert.ok(codes(categories, "FIELDS").includes(code), `field ${code}`);
  const kinds = /"([a-z_]+)"(?: \| "([a-z_]+)")*/.exec(read("lib/notifications.ts").match(/\/\*\* ("[a-z_]+"(?: \| "[a-z_]+")*) \*\/\n\s*type: string;/)[1])[0].match(/[a-z_]+/g);
  assert.deepEqual(kinds.filter(k => !codes(rust("behavior.rs"), "NOTIFICATION_KINDS").includes(k)), [], "notification kinds");
  // The explore screen sends "campus" for the campus tab; the server folds it in by name.
  assert.match(rust("behavior.rs"), /\.chain\(\["campus"\]\)/);
});

test("the privacy policy states the periods the code keeps", () => {
  const policy = read("app/privacy-policy.tsx");
  const worker = fs.readFileSync(path.join(root, "../../crates/worker/src/privacy_retention.rs"), "utf8");
  const months = Number(/BEHAVIOR_EVENT_RETENTION_MONTHS: i32 = (\d+);/.exec(worker)?.[1]);
  assert.match(policy, new RegExp(`앱 이용 기록: 기록 후 ${months}개월이 지나면 삭제하고, 회원 탈퇴 시 바로 삭제합니다`));
  assert.match(policy, new RegExp(`앱 이용 기록\\(제2조\\)은 서버로 보내기 전까지 기기나 브라우저 저장소에 최대 ${Q.MAX_AGE_MS / 86_400_000}일 보관하며, 로그아웃하거나 탈퇴하면`));
  // The admin view's rounding is what the policy describes.
  const events = fs.readFileSync(path.join(root, "../../crates/api/src/routes/events.rs"), "utf8");
  assert.match(events, /json!\("<5"\)/);
  assert.match(events, /\(n \+ SMALL_CELL \/ 2\) \/ SMALL_CELL \* SMALL_CELL/);
  assert.match(policy, /1~4는 '5 미만'으로 가리고 그 밖의 숫자는 5 단위로 반올림해 보여 줍니다/);
  assert.match(policy, /대응표를 운영자 서버에 함께 두므로 운영자는 기록이 어느 회원 것인지 알 수 있으며, 회원 탈퇴 시 기록과 대응표를 함께 삭제합니다/);
  assert.match(policy, /검색어 원문, AI 비서 대화 내용, 소득과 서류 내용은 넣지 않습니다/);
  assert.doesNotMatch(policy, /광고 식별자와 행동 분석 도구는/, "the old no-analytics sentence is gone");
});
