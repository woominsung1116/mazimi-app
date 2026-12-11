// 이어 신청 팝업 target: in progress, updated within 30 KST days, deadline not passed
// (the deadline day still counts; none = 상시 모집). Loads lib/resumeTarget.ts; no network.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const ts = require("typescript");

const root = path.resolve(__dirname, "..");
const loaded = new Map();
function load(relative) {
  const filename = path.resolve(root, relative);
  if (loaded.has(filename)) return loaded.get(filename).exports;
  const module = { exports: {} };
  loaded.set(filename, module);
  const source = ts.transpileModule(fs.readFileSync(filename, "utf8"), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const dependency = name => {
    if (name === "./deadline") return load("lib/deadline.ts");
    throw new Error(`Unmocked dependency ${name}`);
  };
  new Function("require", "module", "exports", source)(dependency, module, module.exports);
  return module.exports;
}

const { resumeTarget, RESUME_MAX_IDLE_DAYS } = load("lib/resumeTarget.ts");
const kst = (date, time = "12:00") => Date.parse(`${date}T${time}:00+09:00`);
const NOW = kst("2026-12-11", "10:00");
const IN_PROGRESS = new Set(["planning", "applying", "submission_unconfirmed"]);
const inProgress = item => IN_PROGRESS.has(item.display_status);
const app = (program_id, updated_at, extra = {}) => ({ program_id, program_title: program_id, display_status: "applying", updated_at, deadline: null, ...extra });
const pick = (items, dismissed = []) => resumeTarget(items, inProgress, dismissed, NOW)?.program_id;

test("30 days is a named constant", () => {
  assert.equal(RESUME_MAX_IDLE_DAYS, 30);
});

test("updated within 30 KST days shows, older does not", () => {
  // 2026-11-11 is 30 KST days before 2026-12-11.
  assert.equal(pick([app("a", "2026-11-11T00:30:00+09:00")]), "a", "30 days ago still shows");
  assert.equal(pick([app("a", "2026-11-10T23:30:00+09:00")]), undefined, "31 days ago is left out");
  // 2026-11-10T15:30Z is 2026-11-11 00:30 KST: the KST day decides, not the UTC one.
  assert.equal(pick([app("a", "2026-11-10T15:30:00Z")]), "a");
  assert.equal(pick([app("old", "2026-10-01T12:00:00+09:00"), app("recent", "2026-12-01T12:00:00+09:00")]), "recent");
});

test("deadline before, on the day and passed (KST)", () => {
  const updated = "2026-12-05T12:00:00+09:00";
  assert.equal(pick([app("a", updated, { deadline: "2026-12-12" })]), "a", "before the deadline");
  assert.equal(pick([app("a", updated, { deadline: "2026-12-11" })]), "a", "the deadline day still counts");
  assert.equal(resumeTarget([app("a", updated, { deadline: "2026-12-11" })], inProgress, [], kst("2026-12-11", "23:59"))?.program_id, "a", "until 24:00 KST");
  assert.equal(pick([app("a", updated, { deadline: "2026-12-10" })]), undefined, "passed deadline is left out");
  // 2026-12-10T16:00Z is already 2026-12-11 01:00 KST: the 12-10 deadline has passed.
  assert.equal(resumeTarget([app("a", updated, { deadline: "2026-12-10" })], inProgress, [], Date.parse("2026-12-10T16:00:00Z"))?.program_id, undefined);
  assert.equal(pick([app("passed", "2026-12-10T12:00:00+09:00", { deadline: "2026-12-01" }), app("open", updated, { deadline: "2026-12-20" })]), "open", "the next one takes its place");
});

test("no deadline (상시 모집): only the 30-day rule", () => {
  assert.equal(pick([app("a", "2026-11-20T12:00:00+09:00")]), "a");
  assert.equal(pick([app("a", "2026-11-20T12:00:00+09:00", { deadline: undefined })]), "a", "older servers omit the field");
  assert.equal(pick([app("a", "2026-10-20T12:00:00+09:00")]), undefined);
});

test("status, withheld and 다시 보지 않기 still apply", () => {
  const updated = "2026-12-05T12:00:00+09:00";
  assert.equal(pick([app("a", updated, { display_status: "applied" })]), undefined);
  assert.equal(pick([app("a", updated, { withheld: true })]), undefined);
  assert.equal(pick([app("a", updated)], ["a"]), undefined);
  assert.equal(pick([]), undefined);
});
