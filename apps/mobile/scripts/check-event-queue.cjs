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

test("before collection starts nothing is queued or sent (review round 2, L-b)", async () => {
  const queued = []; const sent = [];
  const auth = { getState: () => ({ user: { id: "m-1" }, token: "t", isLoading: false }), subscribe: () => () => {} };
  const module = { exports: {} };
  const source = ts.transpileModule(read("lib/analytics.ts"), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const deps = {
    "@react-native-async-storage/async-storage": { default: {} },
    "expo-crypto": { randomUUID: () => "id" },
    "react-native": { AppState: { addEventListener() {} } },
    "../constants/legal": { behaviorEventsStarted: () => false },
    "../store/auth": { useAuthStore: auth },
    "./apiBaseUrl": { API_BASE_URL: "" },
    "./eventQueue": { ...Q, enqueue: async (_s, e) => { queued.push(e); }, flush: async () => { sent.push(1); } },
  };
  new Function("require", "module", "exports", source)(name => deps[name], module, module.exports);
  module.exports.trackEvent("app_open");
  await module.exports.flushEvents();
  assert.deepEqual(queued, []);
  assert.deepEqual(sent, []);
  // The app's start is the server's.
  const legal = read("constants/legal.ts");
  const core = fs.readFileSync(path.join(root, "../../crates/core/src/privacy_policy.rs"), "utf8");
  assert.equal(/BEHAVIOR_EVENTS_FROM = "([^"]+)"/.exec(legal)?.[1], /BEHAVIOR_EVENTS_FROM: &str = "([^"]+)"/.exec(core)?.[1]);
  const L = loadLegal();
  const start = Date.parse(`${L.BEHAVIOR_EVENTS_FROM}T00:00:00+09:00`);
  assert.equal(L.behaviorEventsStarted(new Date(start - 1000)), false);
  assert.equal(L.behaviorEventsStarted(new Date(start)), true);
});

test("the operator's details show only filled rows, never a placeholder (owner values 2026-12-09)", () => {
  const L = loadLegal();
  assert.equal(L.OPERATOR.name, "마지미팀");
  assert.equal(L.OPERATOR.representative, "이정서");
  assert.equal(L.OPERATOR.privacyOfficer, "박태정");
  assert.equal(L.OPERATOR.email, "mazimizimi@gmail.com");
  assert.deepEqual(L.legalRows([["전화번호", ""], ["이메일", " a@b.c "], ["주소", "  "]]), [["이메일", "a@b.c"]]);
  for (const file of ["constants/legal.ts", "app/terms.tsx", "app/privacy-policy.tsx"]) {
    const text = read(file);
    assert.doesNotMatch(text, /준비 중|legalValue/, `${file}: no pending placeholder`);
  }
  for (const file of ["app/terms.tsx", "app/privacy-policy.tsx"]) assert.doesNotMatch(read(file), /<ContactRow label="[^"]+" value=\{[^}]*OPERATOR/, `${file}: every operator row goes through legalRows`);
});

function loadLegal() {
  const module = { exports: {} };
  const source = ts.transpileModule(read("constants/legal.ts"), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  new Function("require", "module", "exports", source)(() => ({}), module, module.exports);
  return module.exports;
}

test("a search is counted once it settles, never per typed prefix", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const tracked = [];
  const auth = { getState: () => ({ user: null, token: null, isLoading: false }), subscribe: () => () => {} };
  const module = { exports: {} };
  const source = ts.transpileModule(read("lib/analytics.ts"), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const deps = {
    "../constants/legal": { behaviorEventsStarted: () => true },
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

test("the privacy policy states the assistant periods and 시행일 the server applies", () => {
  const policy = read("app/privacy-policy.tsx");
  const detail = read("app/ai-training-consent.tsx");
  const legal = read("constants/legal.ts");
  const core = fs.readFileSync(path.join(root, "../../crates/core/src/privacy_policy.rs"), "utf8");
  const constant = name => new RegExp(`${name}: [^=]+= "?([^";]+)"?;`).exec(core)?.[1];
  const effective = constant("EFFECTIVE_DATE");
  assert.match(effective, /^\d{4}-\d{2}-\d{2}$/);
  assert.equal(/effective: "([^"]+)"/.exec(legal)?.[1], effective, "the app's 시행일 is the server's");
  assert.match(policy, /시행일: \{effective\}/);
  // The events start never moves with a later policy version: the last migration that defines
  // record_behavior_event holds the same instant, and the app's start is the server's.
  const events = constant("BEHAVIOR_EVENTS_FROM");
  const migrations = path.join(root, "../../infra/migrations");
  const definition = fs.readdirSync(migrations).filter(f => f.endsWith(".sql")).sort().reverse()
    .map(f => fs.readFileSync(path.join(migrations, f), "utf8")).find(sql => sql.includes("FUNCTION record_behavior_event("));
  const instant = new Date(Date.parse(`${events}T00:00:00+09:00`)).toISOString().replace("T", " ").replace(".000Z", "+00");
  assert.ok(definition.includes(`'${instant}'::timestamptz`), `the triggers start at ${instant}`);
  assert.equal(/BEHAVIOR_EVENTS_FROM = "([^"]+)"/.exec(legal)?.[1], events);
  const L = loadLegal();
  assert.equal(L.PRIVACY_POLICY.announced <= L.PRIVACY_POLICY.effective, true);
  assert.match(policy, /개정 이력: \{dottedDate\(PRIVACY_POLICY\.effective\)\}\(\{dottedDate\(PRIVACY_POLICY\.announced\)\} 공고\)/);
  // 제16조: notice no later than the 시행일, important changes with a before-and-after table
  // (개인정보 보호법 시행령 제31조, 표준 개인정보 보호지침 제21조); no fixed notice period.
  const article16 = policy.slice(policy.indexOf('<Section title="제16조 처리방침의 변경">'), policy.indexOf("</Section>", policy.indexOf('<Section title="제16조 처리방침의 변경">')));
  assert.match(article16, /이 방침을 바꾸면 시행 전 또는 시행과 동시에 앱 공지로 알리고, 이용자 권리에 중요한 변경은 변경 전후를 비교한 표로 따로 알립니다\./);
  assert.doesNotMatch(article16, /\d+일 전/);
  // One conversation period for every conversation, however long ago it started.
  const months = Number(constant("ASSISTANT_CONVERSATION_RETENTION_MONTHS"));
  assert.match(policy, new RegExp(`"AI 비서 대화 기록: 마지막 활동 후 ${months}개월\\. 기록 화면에서 언제든 바로 삭제할 수 있습니다\\."`));
  for (const dir of ["app", "components", "lib"]) {
    for (const file of fs.readdirSync(path.join(root, dir), { recursive: true }).filter(f => /\.tsx?$/.test(f))) {
      assert.doesNotMatch(read(path.join(dir, file)), /전에 시작한 대화/, `${dir}/${file}: a second conversation period`);
    }
  }
  const files = Number(constant("TRAINING_FILE_RETENTION_MONTHS"));
  assert.match(policy, new RegExp(`AI 비서 학습 자료 파일\\(제9조\\): 만든 날부터 ${files}개월`));
  for (const text of [policy, detail]) assert.match(text, new RegExp(`만든 날부터 ${files}개월이 지난 파일은 \\$\\{TRAINING_FILE_REMOVAL\\} 삭제합니다`));
  // Consented chats serve model training only (review round 2, M6).
  assert.match(policy, /AI 비서 대화 학습에 동의한 회원의, 동의한 뒤의 대화만, AI 비서 모델 학습과 답변 품질 점검, 오류 분석에만 씁니다/);
  assert.match(policy, /동의하지 않은 회원의 대화는 학습, 평가, 오류 분석 등 어떤 자료로도 내보내지 않으며/);
  // 2026 작성지침 생성형 AI 부록: inputs and their period, training and its opt-out, reporting an answer.
  assert.match(policy, /최대 300자를 대화 기록으로 저장하고, 제3조의 기간 동안 보관합니다/);
  // Before the training starts the server neither asks nor records (review delta MEDIUM): the setting follows it.
  assert.match(read("app/ai-training-settings.tsx"), /const disabled = !data\?\.available \|\| save\.isPending;/);
  assert.match(policy, /AI 비서의 답변이 틀리거나 부적절하면 제14조의 연락처로 알려 주세요/);
  // Behaviour events rest on 정당한 이익 with its balancing statement (legal review 2026-12-09).
  assert.match(policy, /근거: 개인정보 보호법 제15조 제1항 제6호\./);
  // The statute's own tests (제15조 제1항 제6호), word for word (review round 3).
  const basis = policy.slice(policy.indexOf("근거: 개인정보 보호법 제15조 제1항 제6호."), policy.indexOf("</Para>", policy.indexOf("근거: 개인정보 보호법 제15조 제1항 제6호."))).replace(/\s+/g, " ");
  assert.match(basis, /상당한 관련이 있고 합리적인 범위를 초과하지 아니하며/);
  assert.match(basis, /명백하게 정보주체의 권리보다 우선하는 경우/);
  // One wording for where the training consent is changed (마지미 UI 검토안 18: 마이페이지 > 계정 관리).
  assert.match(read("lib/aiTrainingConsent.ts"), /AI_TRAINING_SETTING_PLACE = `마이페이지 > 계정 관리의 \$\{AI_TRAINING_SETTING\}`/);
  for (const file of ["app/privacy-policy.tsx", "app/ai-training-consent.tsx", "components/AiTrainingConsentDialog.tsx", "app/terms.tsx"]) {
    const text = read(file);
    assert.doesNotMatch(text, /(?:마이페이지(?:의|에서)|설정의)[^"`]{0,10}(?:AI 비서 학습|언제든 변경)/, `${file} names an old place`);
  }
  assert.doesNotMatch(policy, /제15조 제3항/, "no use of every member's conversations without the consent");
  // Training files: only what scripts/agent-usage-export.sh guarantees (review round 2, M2), one wording.
  const consentLib = read("lib/aiTrainingConsent.ts");
  assert.match(consentLib, /TRAINING_FILE_PLACE = "학습에 쓰는 운영자 기기의 정해진 작업 폴더"/);
  assert.match(consentLib, /TRAINING_FILE_REMOVAL = "다음 학습에 쓰기 전에";/);
  const script = fs.readFileSync(path.join(root, "../../scripts/agent-usage-export.sh"), "utf8");
  assert.match(script, /train-prep\\\|\\\|1\) require_filevault; prune; echo "\$DIR" ;;/, "train-prep checks FileVault, prunes, then names the folder");
  for (const text of [policy, detail, consentLib]) assert.doesNotMatch(text, /학습 자료[^"`]*(?:매일|하루 한 번|켜져 있는 날)|TRAINING_FILE_REMOVAL = "[^"]*매일/, "the optional daily prune is not a promise");
  assert.match(policy, /그 회원의 기록을 \$\{TRAINING_FILE_REMOVAL\} 파일에서 지우고/);
  assert.match(policy, /\$\{TRAINING_FILE_PLACE\}에만 보관하고, 운영 서버에 남기거나 다른 곳에 복사하지 않습니다/);
  assert.match(detail, /\$\{TRAINING_FILE_PLACE\}에만 보관하고 다른 곳에 복사하지 않으며/);
  assert.match(detail, /학습 자료 파일에서도 \$\{TRAINING_FILE_REMOVAL\} 지웁니다/);
  for (const text of [policy, detail]) assert.doesNotMatch(text, /다음 날까지|운영 서버에만 보관|운영 서버\(제6조의 Oracle\)의 정해진 폴더/);
  // The masking list is the detail screen's (assistant_provider::redact_question), word for word (review M4).
  const masked = /"요청 문장\(최대 300자\): 저장할 때 ([^"]+)을 가립니다\."/.exec(detail)?.[1];
  assert.ok(masked?.includes("인증번호 뒤의 값"), masked);
  assert.match(policy, new RegExp(`"요청 문장: ${masked.replace(/[()]/g, "\\$&")}을 가린 뒤 최대 300자`));
  assert.match(policy, new RegExp(`요청 문장과 답변에서 ${masked.replace(/[()]/g, "\\$&")}을 가리고`));
});
