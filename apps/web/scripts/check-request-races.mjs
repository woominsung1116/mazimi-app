// Local Next build + isolated HTTP fixtures. Never calls a production API.
// Uses the existing tools/design Playwright installation; run npm run build first.
import assert from "node:assert/strict";
import net from "node:net";
import path from "node:path";
import { spawn } from "node:child_process";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
const web = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const designRequire = createRequire(path.resolve(web, "../../tools/design/package.json"));
const { chromium } = designRequire("playwright");
const freePort = net.createServer();
await new Promise(resolve => freePort.listen(0, "127.0.0.1", resolve));
const port = freePort.address().port;
await new Promise(resolve => freePort.close(resolve));
const server = spawn(process.execPath, [path.join(web, "node_modules/next/dist/bin/next"), "start", "--hostname", "127.0.0.1", "--port", String(port)], { cwd: web, stdio: "ignore" });
const base = `http://127.0.0.1:${port}`;
let browser;
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
const deferred = () => { let resolve; const promise = new Promise(done => { resolve = done; }); return { promise, resolve }; };
const failures = [], results = [];
try {
  let ready = false;
  for (let attempt = 0; attempt < 100; attempt++) {
    if (server.exitCode !== null) throw new Error("Local Next server exited before startup");
    try { if ((await fetch(base)).ok) { ready = true; break; } } catch { /* Server is still starting. */ }
    await delay(100);
  }
  assert(ready, "Local Next server should start");
  browser = await chromium.launch({ headless: true, ...(process.env.MAZIMI_CHROMIUM ? { executablePath: process.env.MAZIMI_CHROMIUM } : {}) });
  const context = await browser.newContext({ serviceWorkers: "block" });
  context.on("page", page => page.on("pageerror", error => failures.push(error.message)));
  // The admin guard asks /bff/api/v1/auth/me; `session` is the fixture account.
  // Signed out until the admin section (the header probes it on every page).
  let session = "signed-out";
  await context.route("**/auth/refresh", route => route.fulfill({ status: 401 }));
  const busanRequested = deferred(), busanResponse = deferred(), busanCompleted = deferred();
  const adminRequested = deferred(), adminResponse = deferred(), adminCompleted = deferred();
  let failProgramList = false, failAdmin = true;
  // The search "paging" has 45 rows; its second page fails once.
  const pagesAsked = [];
  // POST /recommend/preview is a read. The held 수영구 request fails once released.
  const previewBodies = [], suyeongRequested = deferred(), suyeongResponse = deferred();
  async function previewRoute(route, headers) {
    const body = route.request().postDataJSON(); previewBodies.push(body);
    const city = body.city_code ?? null;
    if (city === "26500") { suyeongRequested.resolve(); await suyeongResponse.promise; return route.fulfill({ status: 503, headers, contentType: "application/json", body: JSON.stringify({ error: "Temporary fixture outage" }) }); }
    const item = { program_id: `preview-${city ?? "all"}`, program_type: "scholarship", title: `미리보기 ${city ?? "전체"}`, match_score: 80, reasons: [], missing_checks: [], official_url: null, benefit_amount_monthly: null, benefit_amount_semester: null };
    return route.fulfill({ status: 200, headers, contentType: "application/json", body: JSON.stringify({ total_available: 1, items: [item] }) });
  }
  await context.route("**/api/v1/**", async route => {
    const request = route.request(), url = new URL(request.url());
    const headers = { "access-control-allow-origin": "*", "access-control-allow-headers": "content-type,authorization", "access-control-allow-methods": "GET,OPTIONS" };
    if (request.method() === "OPTIONS") return route.fulfill({ status: 204, headers });
    if (url.pathname.endsWith("/recommend/preview")) return previewRoute(route, headers);
    if (request.method() !== "GET") { failures.push("Unexpected mutation intercepted"); return route.fulfill({ status: 405, headers }); }
    const reply = (body, status = 200) => route.fulfill({ status, headers, contentType: "application/json", body: JSON.stringify(body) });
    if (url.pathname.endsWith("/alerts")) return reply({ total: 0, items: [] });
    // Onboarding prefills a signed-in member's saved nickname.
    if (url.pathname.endsWith("/profile")) return reply({ user_id: "fixture-user", profile: { user_id: "fixture-user", nickname: "저장된닉네임" } });
    if (url.pathname.endsWith("/programs") && url.searchParams.get("q") === "paging") {
      const number = Number(url.searchParams.get("page")); pagesAsked.push(number);
      if (number === 2 && pagesAsked.filter(asked => asked === 2).length === 1) return reply({ error: "Temporary fixture outage" }, 503);
      // Row 20 moved to the second page between the two requests.
      const first = number === 1 ? 1 : (number - 1) * 20, last = Math.min(number * 20, 45);
      const items = Array.from({ length: last - first + 1 }, (_, i) => ({ id: `row-${first + i}`, title: `쪽 fixture ${first + i}.`, program_type: "scholarship", regions: [], provider_name: "가짜 제공처", deadline_at: null }));
      return reply({ total: 45, has_next: number < 3, items });
    }
    if (url.pathname.endsWith("/programs")) {
      const region = url.searchParams.get("region");
      const name = region === "busan" ? "부산 응답 fixture" : region === "daegu" ? "대구 응답 fixture" : "전체 응답 fixture";
      if (region === "busan") { busanRequested.resolve(); await busanResponse.promise; }
      try { await reply(failProgramList ? { error: "Temporary fixture outage" } : { total: 1, items: [{ id: "fixture-program", title: name, program_type: "scholarship", regions: region ? [region] : [], provider_name: "가짜 제공처", deadline_at: null, benefit_amount_monthly: 10000 }] }, failProgramList ? 503 : 200); }
      catch (error) { if (region !== "busan") throw error; /* A superseded fetch is deliberately aborted. */ }
      finally { if (region === "busan") busanCompleted.resolve(); }
      return;
    }
    if (url.pathname.endsWith("/auth/me")) {
      if (session === "old-admin") {
        adminRequested.resolve(); await adminResponse.promise;
        try { await reply({ role: "admin" }); } catch { /* The previous credential's fetch was aborted. */ }
        finally { adminCompleted.resolve(); }
        return;
      }
      if (session === "signed-out") return reply({ error: "Session expired" }, 401);
      return reply(failAdmin && session === "outage" ? { error: "Temporary fixture outage" } : { role: "user" }, failAdmin && session === "outage" ? 503 : 200);
    }
    failures.push(`Unexpected API path ${url.pathname}`);
    return reply({ error: "Unexpected fixture path" }, 404);
  });
  const page = await context.newPage(); page.setDefaultTimeout(15000);
  await page.goto(base + "/programs"); await page.getByText("전체 응답 fixture", { exact: true }).waitFor();
  await page.getByRole("button", { name: "부산", exact: true }).click(); await busanRequested.promise;
  assert.equal(await page.getByText("전체 응답 fixture", { exact: true }).count(), 0, "previous filter must not remain visible while loading");
  await page.getByRole("button", { name: "대구", exact: true }).click(); await page.getByText("대구 응답 fixture", { exact: true }).waitFor();
  busanResponse.resolve(); await busanCompleted.promise; await page.waitForTimeout(100);
  assert.equal(await page.getByText("대구 응답 fixture", { exact: true }).count(), 1);
  assert.equal(await page.getByText("부산 응답 fixture", { exact: true }).count(), 0);
  results.push("Late Busan response cannot replace the newer Daegu filter result; previous results hide while loading.");
  failProgramList = true; await page.getByRole("button", { name: "전체 지역", exact: true }).click(); await page.getByRole("alert").filter({ hasText: "불러오지 못했어요" }).waitFor();
  assert.equal(await page.getByText("등록된 프로그램이 없어요", { exact: true }).count(), 0);
  failProgramList = false; await page.getByRole("button", { name: "다시 시도", exact: true }).click(); await page.getByText("전체 응답 fixture", { exact: true }).waitFor();
  results.push("Program API outage renders an error, and retry succeeds without claiming there are no programs.");
  await page.getByRole("searchbox").fill("paging"); await page.getByRole("button", { name: "검색", exact: true }).click();
  await page.getByText("쪽 fixture 1.", { exact: true }).waitFor();
  assert.deepEqual([...new Set(pagesAsked)], [1], "the next page waits for the reader");
  const rows = page.getByText(/^쪽 fixture/);
  await rows.last().scrollIntoViewIfNeeded(); await page.getByRole("alert").filter({ hasText: "불러오지 못했어요" }).waitFor();
  assert.equal(await rows.count(), 20, "a failed next page keeps the shown rows");
  await page.getByRole("button", { name: "다시 시도", exact: true }).click(); await page.getByText("쪽 fixture 40.", { exact: true }).waitFor();
  await rows.last().scrollIntoViewIfNeeded(); await page.getByText("쪽 fixture 45.", { exact: true }).waitFor();
  assert.equal(await rows.count(), 45, "every row once");
  assert.equal(await page.locator(".animate-spin").count(), 0, "the last page ends the list");
  results.push("The programme list reads further pages on scroll; a failed page keeps the list and is retried.");
  session = "old-admin"; await page.goto(base + "/admin"); await adminRequested.promise;
  // Another tab signs in as someone else or out; returning focus re-checks.
  const changeSession = async next => { session = next; await page.evaluate(() => window.dispatchEvent(new Event("focus"))); };
  await changeSession("current-member"); await page.getByRole("heading", { name: "접근 권한 없음", exact: true }).waitFor();
  adminResponse.resolve(); await adminCompleted.promise; await page.waitForTimeout(100);
  assert.equal(await page.getByRole("heading", { name: "접근 권한 없음", exact: true }).count(), 1);
  assert.equal(await page.getByRole("link", { name: "데이터 동기화", exact: true }).count(), 0);
  await changeSession("signed-out"); await page.getByRole("heading", { name: "마지미 관리자", exact: true }).waitFor();
  results.push("Late admin response cannot authorize a different member; signing out elsewhere closes the admin guard on focus.");
  await changeSession("outage"); await page.getByRole("heading", { name: "권한을 확인하지 못했어요", exact: true }).waitFor();
  failAdmin = false; await page.getByRole("button", { name: "다시 시도", exact: true }).click(); await page.getByRole("heading", { name: "접근 권한 없음", exact: true }).waitFor();
  results.push("Admin authorization outage fails closed and can be retried without confusing a 503 with logout.");
  await page.goto(base + "/onboarding");
  await page.locator("#nickname").fill("마지미");
  await page.waitForTimeout(300);
  assert.equal(await page.locator("#nickname").inputValue(), "마지미", "a late saved nickname never replaces what was typed");
  await page.getByRole("button", { name: "부산 선택", exact: true }).click(); await page.locator("select").selectOption("2000");
  await page.getByRole("button", { name: "다음 단계로 이동", exact: true }).click(); await page.waitForURL("**/onboarding/step2");
  await page.getByRole("button", { name: "재학", exact: true }).click(); await page.getByRole("button", { name: "맞춤 추천 보기", exact: true }).click();
  await page.getByText("미리보기 전체", { exact: true }).waitFor();
  const district = page.getByRole("combobox", { name: "시·군·구 (선택)" }), summary = page.getByTestId("preview-summary");
  assert.equal(await summary.getAttribute("aria-live"), "polite");
  const hint = await district.getAttribute("aria-describedby");
  assert.match(await page.locator(`[id="${hint}"]`).innerText(), /시·군·구 단위 혜택/);
  await district.selectOption("26500"); await suyeongRequested.promise;
  await page.getByRole("status").filter({ hasText: "불러오고 있어요" }).waitFor();
  assert.match(await summary.innerText(), /^부산 \/ 재학/, "the label names the district the shown list was fetched with");
  const stale = page.getByRole("alert").filter({ hasText: "이전 결과" });
  suyeongResponse.resolve(); await stale.waitFor();
  assert.equal(await district.inputValue(), "26500", "a failed refetch keeps the user's choice");
  assert.equal(await page.getByText("미리보기 전체", { exact: true }).count(), 1, "the previous list stays while the error shows");
  await district.selectOption("26410"); await page.getByText("미리보기 26410", { exact: true }).waitFor();
  assert.match(await summary.innerText(), /^부산 금정구 \/ 재학/);
  assert.equal(await stale.count(), 0, "a new choice clears the error");
  assert.deepEqual(previewBodies.map(b => b.city_code ?? null), [null, "26500", "26410"]);
  results.push("Preview district change shows loading, labels the fetched district, and keeps the choice when a refetch fails.");
  // The coverage screen distinguishes records read from those published.
  // Only the local page fixture handles the request. No provider is contacted.
  let submitted = 0;
  await page.route(base + "/bff/api/v1/auth/me", route => route.fulfill({ json: { role: "admin" } }));
  await page.route(base + "/bff/api/v1/admin/sync", route => {
    if (route.request().method() === "POST") {
      submitted++;
      return route.fulfill({ json: { queued: 3, message: "동기화를 요청했어요." } });
    }
    const rows = [
      { name: "daily:scholarship", seen: 1944, kept: 1944, current: 10, dataset_date: "20261110" },
      { name: "daily:national_welfare", seen: 461, kept: 461, complete: false, duplicate_ids: 1 },
      { name: "daily:local_welfare", seen: 4841, kept: 1273 },
    ];
    return route.fulfill({ json: {
      sources: rows.map(row => submitted ? { name: row.name, status: "requested", can_request: false }
        : { ...row, status: "success", can_request: true }),
    } });
  });
  await page.setViewportSize({ width: 320, height: 740 });
  await page.goto(base + "/admin/sync");
  await page.getByText("자료 기준일 2026.11.10").waitFor();
  await page.getByText("공개 10건", { exact: true }).waitFor();
  await page.getByText("원본 번호가 1건 겹쳐요.").waitFor();
  await page.getByText("수집하지 않은 자료가 3,568건 있어요.").waitFor();
  assert.equal(await page.getByText("확인 필요", { exact: true }).count(), 2);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  await page.getByRole("button", { name: "지금 동기화" }).click();
  const busy = page.getByRole("button", { name: "동기화 중" });
  await busy.waitFor();
  assert.equal(await busy.isDisabled(), true);
  assert.equal(submitted, 1);
  assert.equal(await page.getByText("대기 중", { exact: true }).count(), 3);
  assert.equal(await page.getByText(/원본 1,944|자료 기준일|공개 10건/).count(), 0);
  results.push("Admin coverage flags skipped and duplicate IDs. A new queued attempt has no stale counters.");
  const delayed = deferred(), release = deferred(), sent = [];
  await page.route(base + "/bff/api/v1/admin/programs?*", async route => {
    const request = route.request();
    assert.equal(request.method(), "GET");
    const p = new URL(request.url()).searchParams;
    sent.push(Object.fromEntries(p));
    const q = p.get("q"), offset = Number(p.get("offset"));
    if (q === "이전") { delayed.resolve(); await release.promise; }
    const item = {
      id: String(offset + 1), title: q || (offset ? "다음 페이지" : "복지로 장학금"),
      program_type: "scholarship", source_type: "local_welfare",
      is_active: true, provider_name: "부산광역시", regions: ["busan"],
      lifecycle: p.get("lifecycle") === "archived" ? "archived" : "published",
    };
    try {
      const empty = q === "종료공고" && p.get("lifecycle") === "working";
      await route.fulfill({ json: { offset, limit: 25, total: empty ? 0 : q ? 1 : 4001, items: empty ? [] : [item] } });
    } catch (error) {
      if (q !== "이전") throw error;
    }
  });
  await page.getByRole("link", { name: "복지로 · 지자체" }).click();
  await page.getByText("복지로 장학금", { exact: true }).waitFor();
  assert.equal(sent.at(-1).source_type, "local_welfare");
  assert.equal(sent.at(-1).compact, "true");
  await page.getByRole("button", { name: "다음", exact: true }).click();
  await page.getByText("다음 페이지", { exact: true }).waitFor();
  assert.equal(sent.at(-1).offset, "25");
  assert.equal(sent.at(-1).lifecycle, undefined); // source links show the entire catalogue
  await page.getByLabel("게시 상태").selectOption("archived");
  await page.getByText("복지로 장학금", { exact: true }).waitFor();
  assert.equal(sent.at(-1).offset, "0");
  assert.equal(sent.at(-1).lifecycle, "archived");
  assert.equal(await page.locator("li").getByText("마감·보관", { exact: true }).count(), 1);
  const query = page.getByRole("searchbox", { name: "프로그램 검색" });
  await query.fill("이전"); await delayed.promise;
  await query.fill("기관 %");
  await page.getByText("기관 %", { exact: true }).waitFor();
  release.resolve();
  await query.pressSequentially("abc");
  assert.equal(await query.inputValue(), "기관 %abc");
  await page.getByText("기관 %abc", { exact: true }).waitFor();
  assert.equal(sent.at(-1).q, "기관 %abc");
  await page.evaluate(() => history.replaceState(null, "", "?q=부산&source=local_welfare"));
  await page.getByText("부산", { exact: true }).waitFor();
  assert.equal(await query.inputValue(), "부산");
  assert.equal(sent.at(-1).lifecycle, "working");
  await query.fill("종료공고");
  await page.getByRole("button", { name: "보관 자료까지 검색" }).click();
  await page.getByText("종료공고", { exact: true }).waitFor();
  assert.equal(sent.at(-1).lifecycle, undefined);
  await page.evaluate(() => history.replaceState(null, "", "?q=이전링크&active=false"));
  await page.getByText("이전링크", { exact: true }).waitFor();
  assert.equal(sent.at(-1).is_active, "false");
  await page.getByLabel("게시 상태").selectOption("working");
  await page.getByText("이전링크", { exact: true }).waitFor();
  assert.equal(sent.at(-1).is_active, undefined);
  assert.equal(sent.at(-1).lifecycle, "working");
  assert.equal(await page.getByText("이전", { exact: true }).count(), 0);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  results.push("Agency links, filters, pagination and Korean searches operate on the full admin catalogue. Old results cannot replace new ones.");
  const pendingDetail = deferred(), letDetailRespond = deferred(), confirm = deferred();
  const touched = [];
  let completed = false;
  const blocked = { id: "hold", status: "change_review", title: "대학생 수강료 할인", program_ids: ["active-hold"], domain: "brand.example", review_at: "2026-12-19T10:00:00Z" };
  const recent = { id: "new", status: "review", title: "토익 강의 무료 이용", program_ids: [], domain: "youth.example", review_at: "2026-12-20T09:00:00Z" };
  // The sources page also asks for approvals that expire within 30 days.
  await page.route(base + "/bff/api/v1/admin/benefit-source-domains?*", route => route.fulfill({ json: { items: [] } }));
  await page.route(base + "/bff/api/v1/admin/source-review-queue?*", route => {
    const p = new URL(route.request().url()).searchParams;
    const key = p.get("status"), index = Number(p.get("page"));
    assert.equal(p.get("per_page"), "30");
    const counts = { all: completed ? 1 : 31, review: 1, change_review: completed ? 0 : 30, verification_due: 0, unreachable_review: 0 };
    const items = counts[key] === 0 ? [] : [key === "review" || index === 2 || completed ? recent : blocked];
    return route.fulfill({ json: { items, counts, total: counts[key], per_page: 30, page: index, has_next: index === 1 && counts[key] > 30 } });
  });
  await page.route(base + "/bff/api/v1/admin/benefit-candidates/*", async route => {
    const id = new URL(route.request().url()).pathname.split("/").pop();
    touched.push(id);
    if (id === "hold" && touched.length === 1) { pendingDetail.resolve(); await letDetailRespond.promise; }
    const row = id === "hold" ? blocked : recent;
    const detail = {
      ...row, page_title: row.title, url: "https://" + row.domain, organization_name: "공식 제공처",
      status: id === "hold" ? "approved" : "review", monitored_programs: id === "hold" ? [
        { program_id: "active-hold", title: "대학생 수강료 할인", verification_state: "change_detected" },
        { program_id: "retired", title: "종료된 다른 혜택", verification_state: "retired" },
      ] : [],
    };
    try { await route.fulfill({ json: detail }); } catch (e) { if (id !== "hold") throw e; }
  });
  await page.route(base + "/bff/api/v1/admin/programs/active-hold/source-verification", route => {
    assert.equal(route.request().method(), "PUT");
    assert.deepEqual(route.request().postDataJSON(), { candidate_id: "hold", resolution: "confirmed_unchanged", note: "공식 공고 대조" });
    completed = true;
    confirm.resolve();
    return route.fulfill({ json: { is_active: true, candidate_status: "approved" } });
  });
  await page.goto(base + "/admin/sources");
  await pendingDetail.promise;
  await page.getByRole("button", { name: "전체 31", exact: true }).waitFor();
  await page.getByRole("button", { name: "다음", exact: true }).click();
  await page.getByText("신규 혜택 검수", { exact: true }).waitFor();
  letDetailRespond.resolve();
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  assert.equal(await page.getByRole("checkbox", { name: /검수 완료 즉시 게시/ }).isChecked(), false);
  await page.getByRole("button", { name: "접속 실패 0" }).click();
  await page.getByText("검토할 출처가 없습니다.").waitFor();
  assert.equal(await page.getByText("신규 혜택 검수").count(), 0);
  await page.getByRole("button", { name: "내용 변경 30" }).click();
  await page.getByText("검토 근거 메모", { exact: true }).waitFor();
  assert.equal(await page.getByText("종료된 다른 혜택").count(), 0);
  await page.getByPlaceholder(/공식 페이지에서 확인한 내용/).fill("공식 공고 대조");
  await page.getByRole("button", { name: "변경 없음 확인", exact: true }).click();
  await confirm.promise;
  await page.getByText("검토할 출처가 없습니다.").waitFor();
  assert.deepEqual(touched, ["hold", "new", "hold"]);
  results.push("Only the selected review is shown. Paging, empty filters and independent review of an already-approved source all work.");
  // The edit form: the stored region shows, only changed fields are sent
  // with the values on screen, and a conflict names both values.
  const PROGRAM = "aaaaaaaa-1111-4111-8111-111111111111";
  let row = {
    id: PROGRAM, program_type: "policy", title: "처음 제목", summary: null, provider_name: null,
    official_url: "http://www.gov.kr/old", program_status: "active", application_start_at: null,
    application_end_at: "2026-12-31T14:59:59Z", benefit_amount_monthly: 200000, benefit_amount_semester: null,
    benefit_amount_once: null, min_age: 19, max_age: 34, regions: ["busan"], deadline_at: null,
    is_active: false, retired_at: "2026-12-20T00:00:00.123456Z", retirement_reason: "duplicate",
    corrections: [], changes: [], created_at: "2026-12-01T00:00:00Z", updated_at: "2026-12-01T00:00:00Z",
  };
  const puts = [], posts = [];
  let answer = null;
  await page.route(base + `/bff/api/v1/admin/programs/${PROGRAM}`, route => {
    if (route.request().method() === "PUT") {
      const { base: seen, note, ...fields } = route.request().postDataJSON();
      puts.push({ seen, note, fields });
      if (answer) { const refused = answer; answer = null; return route.fulfill(refused); }
      row = { ...row, ...fields };
    }
    return route.fulfill({ json: row });
  });
  await page.route(base + `/bff/api/v1/admin/programs/${PROGRAM}/**`, route => {
    const url = new URL(route.request().url());
    if (route.request().method() !== "POST") return route.fulfill({ status: 503, json: { error: "not part of this check" } });
    posts.push([url.pathname.split(PROGRAM)[1], route.request().postDataJSON()]);
    if (answer) { const refused = answer; answer = null; return route.fulfill(refused); }
    if (url.pathname.endsWith("/publish")) row = { ...row, is_active: true, retired_at: null, retirement_reason: null };
    else row = { ...row, max_age: 45, corrections: [] };
    return route.fulfill({ json: row });
  });
  await page.goto(`${base}/admin/programs/${PROGRAM}`);
  const region = name => page.getByRole("group", { name: "지역" }).getByRole("button", { name, exact: true });
  await region("부산").waitFor();
  assert.equal(await region("부산").getAttribute("aria-pressed"), "true", "the stored region is on");
  assert.equal(await region("서울").getAttribute("aria-pressed"), "false");
  const saveButton = page.getByRole("button", { name: "저장", exact: true });
  await saveButton.click(); await page.getByText("바뀐 내용이 없어요.").waitFor();
  assert.equal(puts.length, 0);
  await region("부산").click();
  assert.equal(await region("확인 필요").getAttribute("aria-pressed"), "true", "without a region it is not known, not nationwide");
  await page.getByLabel("최대 나이").fill(""); await page.getByLabel("신청 종료일").fill("");
  await page.getByLabel("월 지원금").fill(""); await page.getByLabel("수정 이유").fill("공고 확인");
  await saveButton.click(); await page.getByText("저장했어요.").waitFor();
  assert.deepEqual(puts.pop(), {
    seen: { benefit_amount_monthly: 200000, max_age: 34, application_end_at: "2026-12-31T14:59:59Z", regions: ["busan"] },
    note: "공고 확인", fields: { benefit_amount_monthly: null, max_age: null, application_end_at: null, regions: ["unknown"] },
  });
  assert.equal(await region("부산").getAttribute("aria-pressed"), "false", "a removed region stays removed");
  await page.getByLabel("제목").fill("내 제목");
  answer = { status: 409, json: { error: "그사이 다른 곳에서 값이 바뀌었어요.", conflicts: [{ field: "title", seen: "처음 제목", current: "동료 제목" }] } };
  await saveButton.click(); await page.getByText("제목: 처음 제목 → 동료 제목").waitFor();
  assert.equal(await page.getByLabel("제목").inputValue(), "내 제목", "what was typed is kept");
  puts.length = 0;
  await saveButton.click(); await page.getByText("저장했어요.").waitFor();
  assert.deepEqual(puts[0].seen, { title: "동료 제목" }, "saving again decides against the newer value");
  await page.getByLabel("공식 URL").fill("https://localhost/x");
  answer = { status: 400, json: { error: "https://로 시작하는 공개 주소만 쓸 수 있어요.", field: "official_url" } };
  await saveButton.click(); await page.getByText("빨간 글이 있는 칸을 고쳐 주세요.").waitFor();
  assert.equal(await page.getByLabel("공식 URL").getAttribute("aria-invalid"), "true");
  await page.getByText("https://로 시작하는 공개 주소만 쓸 수 있어요.").waitFor();
  // Publishing states what it wants and what it saw; a refusal links the published twin.
  const publishButton = page.getByRole("button", { name: "활성화", exact: true });
  answer = { status: 409, json: { error: "같은 혜택이 이미 공개돼 있어요.", duplicate_of: { id: "twin", title: "공개된 혜택" } } };
  await publishButton.click(); assert.equal(await page.getByRole("link", { name: "공개된 혜택" }).getAttribute("href"), "/admin/programs/twin");
  await publishButton.click(); await page.getByText("활성화했어요.").waitFor();
  assert.deepEqual(posts.at(-1), ["/publish", { is_active: true, seen_retired_at: "2026-12-20T00:00:00.123456Z" }]);
  row = { ...row, max_age: null, corrections: [{ field: "max_age", value: null, source_value: 34, source_now: 45, source_changed_at: "2026-12-24T00:00:00Z", corrected_by: "a@example.org", corrected_at: "2026-12-23T00:00:00Z", note: null }],
    changes: [{ id: 1, changed_at: "2026-12-23T00:00:00Z", changed_by: "a@example.org", action: "edit", field: "max_age", old_value: 34, new_value: null, note: "공고 확인" }] };
  await page.reload();
  await page.getByText("원본이 바뀌었어요. 원본: 34세 → 45세").waitFor();
  await page.getByText("변경 기록").click(); await page.getByText("수정 · 최대 나이: 34세 → 없음").waitFor();
  await page.getByRole("button", { name: "원본 값 쓰기" }).click(); await page.getByText("원본 값으로 바꿨어요.").waitFor();
  assert.deepEqual(posts.at(-1), ["/corrections/max_age", { action: "use_source", source_value: 45 }]);
  assert.equal(await page.getByLabel("최대 나이").inputValue(), "45");
  row = { ...row, corrections: [{ ...row.corrections[0], field: "application_end_at", value: "2026-12-31T14:59:59Z", source_value: "2026-12-19T14:59:59Z", source_now: "2027-12-19T14:59:59Z", source_changed_at: "2026-12-24T00:00:00Z", set_aside: true, corrected_by: "operator", corrected_at: "2026-12-23T00:00:00Z", note: null }] };
  await page.reload();
  await page.getByText(/원본이 바뀌어 맞지 않아요. 지금은 원본 값을 써요./).waitFor();
  await page.getByRole("button", { name: "수정한 값 쓰기" }).click(); await page.getByText("수정한 값을 써요.", { exact: true }).waitFor();
  assert.deepEqual(posts.at(-1), ["/corrections/application_end_at", { action: "keep", source_value: "2027-12-19T14:59:59Z" }]);
  results.push("The edit form shows and removes stored regions, empties fields, names conflicts and refusals, and settles a correction.");
  // Registering sends what was filled in; the server's reason shows at its field.
  const created = [];
  await page.route(base + "/bff/api/v1/admin/programs", route => {
    created.push(route.request().postDataJSON());
    return route.fulfill({ status: 400, json: { error: "꺾쇠(< >)는 쓸 수 없어요.", field: "title" } });
  });
  await page.goto(base + "/admin/programs/new");
  await page.getByLabel("제목").fill("<새 혜택>"); await page.getByRole("button", { name: "등록", exact: true }).click();
  await page.getByText("꺾쇠(< >)는 쓸 수 없어요.").waitFor();
  assert.deepEqual(created, [{ program_type: "scholarship", title: "<새 혜택>", is_active: false }]);
  results.push("Registering sends no empty field and shows the server's reason.");
  // One failed part of the operations page is named; the others show.
  let eventsFail = true;
  await page.route(base + "/bff/api/v1/admin/operational-events?*", route => eventsFail
    ? route.fulfill({ status: 503, json: { error: "outage" } }) : route.fulfill({ json: { items: [], total: 0 } }));
  await page.route(base + "/bff/api/v1/admin/data-quality*", route => route.fulfill({ json: { items: [], total: 0 } }));
  const none = { total: 0, items: [] };
  await page.route(base + "/bff/api/v1/admin/program-maintenance*", route => route.fulfill({ json: { expired: none, expiring: none, duplicates: none, source_reviews: none, daily_jobs: [] } }));
  await page.goto(base + "/admin/operations");
  await page.getByText("운영 이벤트: 불러오지 못했어요.").waitFor();
  await page.getByText("검토할 데이터 품질 이슈가 없습니다.").waitFor();
  assert.equal(await page.getByText("처리할 운영 이벤트가 없습니다.").count(), 0, "a failure is not nothing to handle");
  eventsFail = false; await page.getByRole("button", { name: "다시 시도" }).click();
  await page.getByText("처리할 운영 이벤트가 없습니다.").waitFor();
  results.push("The operations page names the part that failed and never calls it empty.");
  assert.deepEqual(failures, []);
  console.log(JSON.stringify({ checked_at: new Date().toISOString(), scope: "Next apps/web only; isolated HTTP fixtures; no production writes", results, errors: failures }, null, 2));
} finally {
  await browser?.close(); server.kill("SIGTERM");
}
