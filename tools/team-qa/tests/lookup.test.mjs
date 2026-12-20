import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setImmediate as next } from "node:timers/promises";
import { buildRun, ids, lookupText, requestPlan } from "../catalog.mjs";
import { guestDevice, publicRead, resultInfo } from "../lookup.mjs";
import { RunQueue } from "../queue.mjs";

const query = "토익 응시료 싸게 하는 법 찾아줘";
const base = "http://127.0.0.1:8080";
const path = "/api/v1/programs";
const search = (q) => new URL(path + "?" + new URLSearchParams({
  q, sort: "deadline", per_page: "20", page: "1",
}), base);

test("검색 문장을 그대로 유지하고 명시적인 화면 검사와 구분한다", () => {
  for (const q of [query, "토익", "부산 금정구 혜택", "YBM  TOEIC 할인?", "청년 월세", "학자금".normalize("NFD")]) {
    assert.deepEqual(requestPlan(q), { query: q });
  }
  assert.deepEqual(requestPlan("마지미 전체 테스트해줘"), { selected: ids });
  assert.deepEqual(requestPlan("검색할 때 필터 숨겨지는지 봐줘"), { selected: ["search"] });
  assert.deepEqual(requestPlan("부산 금정구 혜택만 잘 뜨는지 봐 줘"), { selected: ["local"] });
  assert.deepEqual(requestPlan("실제 신청해줘"), {});
  assert.equal(lookupText(" " + query + " "), query);
  assert.equal(lookupText("한".repeat(80)), "한".repeat(80));
  assert.throws(() => buildRun({ selected: ["lookup"], width: 390 }));
  assert.throws(() => buildRun({ query, selected: ["local"], width: 390 }));
  for (const bad of [
    undefined, false, "", " ", "실제 신청해줘", "메일 hello@example.org", "전화 010-1234-5678",
    "비 밀 번 호", "test.COM", "https://example.org", "<script>", "주민 번호",
    "키 a9".repeat(45), "개인키", "토익\u202Eng", "토익\n신청", "가".repeat(81),
  ]) assert.equal(lookupText(bad), null);
});

test("검색 응답은 운영 앱이 보낸 첫 페이지 한 건으로 판정한다", () => {
  assert.equal(publicRead(search(query), query), "primary");
  assert.equal(publicRead(search("토익"), query), null);
  assert.equal(publicRead(new URL(path + "?q=토익&per_page=16&page=1", base), query), "related");
  assert.equal(publicRead(new URL(path + "?per_page=1", base), query), "catalogue");
  for (const url of [
    new URL(path + "?per_page=800", base), new URL("/api/v1/auth/me", base),
    new URL("/api/v1/programs?per_page=20&user=1", base),
    new URL(path + "?per_page=20&q=토익&q=토익&page=1", base),
    new URL("https://example.org" + path + "?per_page=1"),
    new URL("http://user@127.0.0.1:8080" + path + "?per_page=1"),
  ]) assert.equal(publicRead(url, query), null);
  const zero = { total: 0, items: [], per_page: 20, page: 1 };
  assert.equal(resultInfo(zero).total, 0);
  const row = { title: "(청년) 시험", title_display: "시험" };
  assert.equal(resultInfo({ ...zero, total: 1, items: [row] }).title, "시험");
  for (const bad of [null, {}, { ...zero, total: 9 }, { ...zero, items: [row] }, { ...zero, total: -1 }])
    assert.throws(() => resultInfo(bad));
});

test("사용자 계정과 쓰기 요청은 차단하고 연결 실패를 0건으로 처리하지 않는다", async () => {
  let intercept;
  const ctx = {
    on() {}, routeWebSocket() {},
    route(_, fn) { intercept = fn; },
  };
  const seen = [];
  const state = await guestDevice({ newContext: async () => ctx }, "http://127.0.0.1:3210", 390, query,
    async (p) => { seen.push(p); throw new Error("offline"); });
  const tryRequest = (method, url, headers = {}) => intercept({
    request: () => ({ method: () => method, url: () => url.toString(), headers: () => headers }),
    abort: () => "blocked", fulfill: async (data) => data.status,
  });
  for (const method of ["POST", "PATCH", "PUT", "DELETE"])
    assert.equal(await tryRequest(method, search(query)), "blocked");
  assert.equal(await tryRequest("GET", search(query), { authorization: "never-forward" }), "blocked");
  assert.equal(await tryRequest("GET", "https://example.org/"), "blocked");
  assert.equal(seen.length, 0);
  await tryRequest("GET", search(query));
  assert.deepEqual(seen, [search(query).pathname + search(query).search]);
  assert.deepEqual(state.search, { failed: true });
});

test("실제 검색은 다시 실행해도 예시 검사로 전환되지 않고 다른 팀원에게 0건이 보인다", async (t) => {
  const root = mkdtempSync(join(tmpdir(), "mazimi-lookup-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const options = { root, revision: "qa", runner: async (r) => {
    r.status = r.jobs[0].status = r.retryOf ? "passed" : "failed";
    r.hits = 0;
  } };
  const queue = new RunQueue(options);
  const first = queue.start({ owner: "a", width: 320, query });
  await next();
  assert.equal(queue.detail(first.id, "b").hits, undefined);
  const repeat = queue.start({ owner: "a", previous: queue.get(first.id) });
  await next();
  const detail = new RunQueue(options).detail(repeat.id, "b");
  assert.equal(detail.query, query);
  assert.equal(detail.width, 320);
  assert.equal(detail.mine, false);
  assert.equal(detail.hits, 0);
  assert.deepEqual(detail.jobs.map((j) => j.key), ["lookup"]);
});
