// AI 비서 대화 학습 동의 (policy decision 2026-12-09 §3): the choices the popup and the
// settings screen send, when the popup shows, and the popup's fixed copy and button order.
// The server decides `ask` (deferral, version); its tests are crates/api ai_training_consent.
// No network.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const ts = require("typescript");

const root = path.resolve(__dirname, "..");
const read = rel => fs.readFileSync(path.join(root, rel), "utf8");
const lib = (() => {
  const source = ts.transpileModule(read("lib/aiTrainingConsent.ts"), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const module = { exports: {} };
  new Function("require", "module", "exports", source)(() => { throw new Error("no dependencies"); }, module, module.exports);
  return module.exports;
})();

test("popup choices: allow grants, later and close defer, deny denies; all on this build's text version", () => {
  const v = lib.AI_TRAINING_CONSENT_VERSION;
  assert.deepEqual(lib.popupDecision("allow"), { status: "granted", version: v, source: "popup" });
  assert.deepEqual(lib.popupDecision("later"), { status: "deferred", version: v, source: "popup" });
  assert.deepEqual(lib.popupDecision("close"), { status: "deferred", version: v, source: "popup" });
  assert.deepEqual(lib.popupDecision("deny"), { status: "denied", version: v, source: "popup" });
});

test("settings: 허용하기 grants; 허용하지 않기 withdraws a grant and denies anything else", () => {
  const v = lib.AI_TRAINING_CONSENT_VERSION;
  assert.deepEqual(lib.settingsDecision(true), { status: "granted", version: v, source: "settings" });
  assert.deepEqual(lib.settingsDecision(false), { status: "withdrawn", version: v, source: "settings" });
  assert.deepEqual(lib.settingsDecision(false, "granted"), { status: "withdrawn", version: v, source: "settings" });
  for (const current of [null, "deferred", "denied", "withdrawn"]) {
    assert.deepEqual(lib.settingsDecision(false, current), { status: "denied", version: v, source: "settings" }, String(current));
    assert.deepEqual(lib.settingsDecision(true, current), { status: "granted", version: v, source: "settings" }, String(current));
  }
  assert.equal(lib.settingsStatusLabel("granted"), "허용");
  assert.equal(lib.settingsStatusLabel("denied"), "허용 안 함");
  assert.equal(lib.settingsStatusLabel("withdrawn"), "허용 안 함");
  assert.equal(lib.settingsStatusLabel("deferred"), "미결정");
  assert.equal(lib.settingsStatusLabel(null), "미결정");
});

test("the popup shows on entry only: server asks, no turn yet, not already answered on this entry", () => {
  assert.equal(lib.promptOnEntry({ ask: true }, false, false), true);
  assert.equal(lib.promptOnEntry({ ask: false }, false, false), false, "server says no");
  assert.equal(lib.promptOnEntry(undefined, false, false), false, "state not loaded (or failed): no popup");
  assert.equal(lib.promptOnEntry({ ask: true }, true, false), false, "never mid-conversation");
  assert.equal(lib.promptOnEntry({ ask: true }, false, true), false, "answered or closed on this entry");
});

test("popup copy and button order are the policy's", () => {
  const dialog = read("components/AiTrainingConsentDialog.tsx");
  for (const text of [
    "더 똑똑해지는 마지미 비서",
    // The wording drawn in 21 AI 학습 동의 팝업 (owner decision 2026-12-10), in its two lines.
    "더 정확한 혜택 추천을 위해 대화 내용을{\"\\n\"}AI 학습 및 서비스 개선에 활용해도 될까요?",
    "개인정보 활용 상세 안내",
  ]) assert.ok(dialog.includes(text), text);
  assert.doesNotMatch(dialog, /동의하지 않아도|accessibilityLabel="닫기" hitSlop/, "no reassurance line and no close button (21)");
  const order = ["허용하기", "나중에 결정하기", "허용하지 않기"].map(label => dialog.indexOf(`>${label}<`));
  assert.ok(order.every(i => i > 0) && order[0] < order[1] && order[1] < order[2], `button order ${order}`);
  assert.match(dialog, /router\.push\("\/ai-training-consent"\)/, "the link opens the detail screen");
  assert.ok(fs.existsSync(path.join(root, "app/ai-training-consent.tsx")), "detail screen exists");
  // The deny button is a full 44pt target.
  assert.match(dialog, /deny: \{ minHeight: 44/);
});

test("the assistant asks on entry, the settings screen changes it", () => {
  assert.match(read("app/(tabs)/agent.tsx"), /useAiTrainingConsentPrompt\(userId, entries\.length > 0\)/);
  const settings = read("app/ai-training-settings.tsx");
  // 18 AI 학습 동의 설정: both buttons save at once, with the stored status (a grant is withdrawn).
  assert.match(settings, /save\.mutate\(settingsDecision\(allow, data\.status\)\)/);
  assert.match(settings, /onPress=\{\(\) => choose\(true\)\}[\s\S]*>허용하기<[\s\S]*onPress=\{\(\) => choose\(false\)\}[\s\S]*>허용하지 않기</);
  // Before the training starts the server neither asks nor records: the buttons stay off.
  assert.match(settings, /const disabled = !data\?\.available \|\| save\.isPending;/);
  assert.match(settings, /router\.push\("\/ai-training-consent"\)/, "the detail link");
  assert.match(read("app/_layout.tsx"), /<Stack\.Screen name="ai-training-settings"/);
});
