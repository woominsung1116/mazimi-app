import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setImmediate as next } from "node:timers/promises";
import { accessFor, randomSecret } from "../access.mjs";
import { buildRun, cases, ids, interpret, plan, retrySelection, roles } from "../catalog.mjs";
import { RunQueue } from "../queue.mjs";
import { buildItems } from "../fixture.mjs";

const keys = (run) => run.jobs.map((job) => job.key);
const temp = (t) => {
  const root = mkdtempSync(join(tmpdir(), "mazimi-plan-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  return root;
};
const base = { selected: ["brand", "guest"], revision: "v1", width: 390, owner: "one" };
test("한국어 요청은 고정된 검사 ID로만 변환한다", () => {
  assert.deepEqual(interpret("마지미 전체 테스트해줘"), ids);
  assert.deepEqual(interpret("설문 응답이 한 번만 되는지 확인해 줘"), ["survey", "branch", "popup"]);
  assert.deepEqual(interpret("부산 금정구 혜택 검색할 때 필터가 숨는지"), ["local", "search"]);
  assert.deepEqual(interpret("한 문항 설문 배너 확인해줘".normalize("NFD")), ["survey"]);
  for (const input of [
    null,
    {},
    ["브랜드"],
    "",
    "검색해 https://example.com",
    "비서 실제신청해 줘",
    "설문" + "가".repeat(160),
    "회원탈퇴 시켜",
  ]) {
    assert.deepEqual(interpret(input), []);
  }
});
test("홈 의존성과 역할, 단계 수, 중복 및 순환을 점검한다", () => {
  const all = plan(ids);
  assert.equal(all.length, 11);
  assert.equal(
    all.reduce((n, j) => n + j.total, 0),
    40,
  );
  assert(all.every((j) => roles[j.owner]?.duty && j.total > 0));
  assert.deepEqual(
    plan(["brand", "brand", "start"]).map((j) => j.key),
    ["start", "brand"],
  );
  for (const value of [
    null,
    [],
    ["constructor"],
    ["__proto__"],
    ["start", "./other"],
    Array(12).fill("local"),
  ])
    assert.throws(() => plan(value));
  assert.throws(() => buildRun({ ...base, width: 991 }));
  cases.start.needs.push("search");
  try {
    assert.throws(() => plan(["search"]));
  } finally {
    cases.start.needs.pop();
  }
});
test("같은 앱과 화면에서 실패한 항목만 연속 재검사한다", () => {
  const first = buildRun({ ...base, id: "first" });
  first.status = "failed";
  first.jobs.forEach((job, i) => {
    job.status = i === 1 ? "failed" : "passed";
  });
  const retry = (previous, opts = {}) =>
    buildRun({ ...base, previous, selected: retrySelection(previous), ...opts });
  const second = retry(first);
  assert.deepEqual(keys(second), ["brand"]);
  second.jobs[0].status = second.status = "failed";
  assert.deepEqual(keys(retry(second)), ["brand"]);
  assert.deepEqual(keys(retry(first, { revision: "v2" })), ["start", "brand"]);
  assert.deepEqual(keys(retry(first, { width: 430 })), ["start", "brand"]);
  first.jobs.forEach((job, i) => {
    job.status = i === 0 ? "failed" : "blocked";
  });
  assert.deepEqual(keys(retry(first)), ["start", "brand", "guest"]);
});
test("며칠 뒤 새 요청에서도 예시 혜택의 마감일이 갱신된다", () => {
  const day = 86400_000;
  const early = buildItems(0),
    late = buildItems(50 * day);
  assert.equal(early.length, late.length);
  late.forEach((item, i) => {
    assert.equal(item.id, early[i].id);
    assert.equal(Date.parse(item.deadline_at), day * (50 + item.days));
    assert.equal(item.deadline_at, item.application_end_at);
  });
});
test("초대, 브라우저, CLI, 만료, 주소 변경, 키 교체를 구분한다", () => {
  const secret = randomSecret(),
    origin = "https://qa.example.org";
  const key = accessFor(secret, origin);
  const team = new URL(key.link).hash.slice(1);
  assert.throws(() => accessFor("a", origin));
  assert.throws(() => accessFor(secret, "http://qa.example.org"));
  assert(key.accept(team));
  assert(!key.accept(secret));
  assert(!key.accept("한".repeat(team.length)));
  const start = 1780000000000;
  const info = key.issue(start);
  for (const name of ["__Host-mazimiQA", "HttpOnly", "SameSite=Strict", "Secure"])
    assert(info.includes(name));
  const cookie = info.split(";")[0];
  assert(key.identify({ cookie }, start));
  assert(!key.identify({ cookie }, start + 7 * 86400000));
  assert(!key.identify({ cookie: cookie.slice(0, -1) + "." }, start));
  assert(!accessFor(randomSecret(), origin).identify({ cookie }, start));
  assert(!accessFor(secret, "https://qa2.example.org").accept(team));
  const headers = { authorization: "Bearer " + team };
  assert(!key.identify(headers));
  assert.equal(key.identify({ ...headers, "x-mazimi-client": "g".repeat(24) }), "cli-" + "g".repeat(24));
});
test("먼저 요청한 순서, 대기 한도, 다른 사람 중지 차단, 최근 결과 보관", async (t) => {
  const root = temp(t);
  const release = [],
    started = [];
  const runner = async (run, { signal }) => {
    run.status = "running";
    started.push(run.owner);
    await new Promise((resolve) => {
      signal.addEventListener("abort", resolve, { once: true });
      release.push(resolve);
    });
    run.status = "passed";
  };
  const q = new RunQueue({ root, revision: "v1", runner, limit: 2 });
  const start = (owner) => q.start({ owner, selected: ["search"] });
  const a = start("1");
  assert.throws(() => start("1"), { status: 409 });
  assert.throws(() => q.cancel(a.id, "2"), { status: 403 });
  const b = start("2");
  start("3");
  start("4");
  assert.throws(() => start("5"), { status: 429 });
  q.cancel(b.id, "2");
  q.cancel(a.id, "1");
  await next();
  assert.deepEqual(started, ["1", "3"]);
  assert.equal(q.get(a.id).status, "cancelled");
  assert.equal(q.get(b.id).status, "cancelled");
  release[1]();
  await next();
  release[2]();
  await next();
  assert.deepEqual(started, ["1", "3", "4"]);
  assert.throws(() => q.get(a.id), { status: 404 });
  assert.equal(q.list("x").runs.length, 2);
  q.close();
  assert.throws(() => start("6"), { status: 503 });
  const reopened = new RunQueue({ root, revision: "v2" });
  assert.equal(reopened.list("4").runs.length, 2);
  reopened.close();
});
test("재시작 시 미완료 작업은 중지하고 실패한 검사는 다시 실행한다", async (t) => {
  const root = temp(t);
  const failing = new RunQueue({
    root,
    revision: "v1",
    runner: async () => {
      throw new Error("internal");
    },
  });
  const run = failing.start(base);
  await next();
  const prior = failing.get(run.id);
  assert.equal(prior.status, "failed");
  assert(!JSON.stringify(failing.detail(run.id, "2")).includes("internal"));
  const retried = failing.start({ owner: "2", previous: prior });
  assert.equal(retried.retryOf, run.id);
  assert.equal(retried.count, 3);
  await next();
  failing.close();
  const stale = new RunQueue({ root, revision: "v2", runner: async () => new Promise(() => {}) });
  const other = stale.start(base);
  assert.equal(JSON.parse(readFileSync(join(stale.folder(other), "run.json"))).status, "queued");
  const nextQueue = new RunQueue({ root, revision: "v3" });
  assert.equal(nextQueue.get(other.id).status, "cancelled");
  stale.close();
  nextQueue.close();
});
