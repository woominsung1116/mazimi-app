// AI 비서 대화 학습 동의 (policy decision 2026-12-09 §3): the choices the popup and the
// settings toggle send, when the popup shows, and the popup's fixed copy and button order.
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

test("settings toggle: on grants, off withdraws", () => {
  const v = lib.AI_TRAINING_CONSENT_VERSION;
  assert.deepEqual(lib.settingsDecision(true), { status: "granted", version: v, source: "settings" });
  assert.deepEqual(lib.settingsDecision(false), { status: "withdrawn", version: v, source: "settings" });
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
    // Purpose narrowed to model training (legal review 2026-12-09); the place is 설정 (owner decision 2026-12-09).
    "더 정확한 혜택 추천을 위해 대화 내용을 AI 비서 모델 학습에 활용해도 될까요?",
    "동의하지 않아도 모든 기능을 이용할 수 있으며, {AI_TRAINING_SETTING_PLACE}에서 언제든 변경할 수 있어요.",
    "개인정보 활용 상세 안내",
  ]) assert.ok(dialog.includes(text), text);
  const order = ["허용하기", "나중에 결정하기", "허용하지 않기"].map(label => dialog.indexOf(`>${label}<`));
  assert.ok(order.every(i => i > 0) && order[0] < order[1] && order[1] < order[2], `button order ${order}`);
  assert.match(dialog, /router\.push\("\/ai-training-consent"\)/, "the link opens the detail screen");
  assert.ok(fs.existsSync(path.join(root, "app/ai-training-consent.tsx")), "detail screen exists");
  // The deny button is a full 44pt target.
  assert.match(dialog, /deny: \{ minHeight: 44/);
});

test("the assistant asks on entry, the settings row changes it", () => {
  assert.match(read("app/(tabs)/agent.tsx"), /useAiTrainingConsentPrompt\(userId, entries\.length > 0\)/);
  const profile = read("app/(tabs)/profile.tsx");
  // On opens the same popup; only 허용하기 grants. Off withdraws at once.
  assert.match(profile, /AI 비서 학습 데이터 활용[\s\S]*onValueChange=\{value => value \? setAskConsent\(true\) : saveConsent\.mutate\(settingsDecision\(false\)\)\}/);
  assert.match(profile, /<AiTrainingConsentDialog visible=\{askConsent && focused\} onChoose=\{choice => \{ setAskConsent\(false\); if \(choice === "allow"\) saveConsent\.mutate\(settingsDecision\(true\)\)/);
  assert.equal((profile.match(/settingsDecision\(true\)/g) || []).length, 1, "granting happens only from the popup");
});
