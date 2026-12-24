// Findings of the mobile audit of 2026-12-24. Loads the shipped modules or reads the screens; no network.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const ts = require("typescript");

const read = file => fs.readFileSync(path.resolve(__dirname, "..", file), "utf8");
/** A module without runtime imports, or with `mocks` for them. */
function load(file, mocks = {}) {
  const module = { exports: {} };
  const source = ts.transpileModule(read(file), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true } }).outputText;
  new Function("require", "module", "exports", source)(name => { if (name in mocks) return mocks[name]; throw new Error(`Unmocked dependency ${name}`); }, module, module.exports);
  return module.exports;
}

test("a double tap on 다음 moves one step (M4)", () => {
  const { createStepLock } = load("lib/stepLock.ts");
  // The first screen: the second tap still lands on it, before the next one is mounted.
  const first = createStepLock(0);
  assert.equal(first(5000), true);
  assert.equal(first(5150), false, "the same screen does not push twice");
  // The next screen, mounted by the first tap: its button is under the finger.
  const second = createStepLock(5100);
  assert.equal(second(5250), false, "a tap meant for the screen before");
  assert.equal(second(5700), true, "a tap once the screen has come in");
  // Coming back, or a save that failed: the button works again.
  assert.equal(first(8000), true);
  const frame = read("components/OnboardingFrame.tsx");
  assert.match(frame, /onPress=\{disabled \? onBlocked : \(\) => step\(next\)\}/);
  assert.match(frame, /onPress=\{\(\) => step\(onSkip\)\}/);
});

test("no sheet is wrapped in its own pressable backdrop (M5)", () => {
  // A Pressable is one accessibility element: what it wraps cannot be reached with VoiceOver.
  const files = ["app", "components"].flatMap(dir => fs.readdirSync(path.resolve(__dirname, "..", dir), { recursive: true }).filter(f => f.endsWith(".tsx")).map(f => `${dir}/${f}`));
  assert.ok(files.length > 60);
  for (const file of files) {
    const source = ts.createSourceFile(file, read(file), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    const visit = node => {
      if (ts.isJsxElement(node) && /^(Pressable|Tappable|TouchableOpacity)$/.test(node.openingElement.tagName.getText()) && !/accessible=\{false\}/.test(node.openingElement.getText()))
        assert.doesNotMatch(node.getText(), /<(TextInput|DateSelect|ScrollView)\b/, `${file}: ${node.openingElement.getText().slice(0, 80)}`);
      ts.forEachChild(node, visit);
    };
    visit(source);
  }
});
