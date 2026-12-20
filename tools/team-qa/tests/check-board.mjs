// Two private browser contexts. The link is never printed or embedded in reports.
import { chromium } from "playwright";
import assert from "node:assert/strict";
import { readFile, mkdir } from "node:fs/promises";
import { resolve, join } from "node:path";

const link = (await readFile(process.argv[2] || ".state/team-link.txt", "utf8")).trim();
const origin = new URL(link).origin;
const output = resolve(process.argv[3] || ".state/screens");
await mkdir(output, { recursive: true });
const browser = await chromium.launch();
const errors = [];
let stage = "접속";
try {
  async function open(width, suffix) {
    const page = await browser.newPage({
      viewport: { width, height: width > 600 ? 1130 : 841 },
      locale: "ko-KR",
    });
    page.setDefaultTimeout(15000);
    page.on("pageerror", (e) => errors.push(e.name));
    await page.goto(origin + "/team");
    await page.locator("#entry").waitFor();
    await page.goto("about:blank");
    await page.goto(link);
    await page.locator("#board").waitFor();
    assert(!page.url().includes("#"));
    assert.equal(await page.evaluate(() => document.cookie), "");
    assert.equal(await page.locator("body").evaluate((b) => b.scrollWidth > innerWidth), false);
    await page.screenshot({ path: join(output, "board-in-" + suffix + ".png"), fullPage: true });
    return page;
  }
  const a = await open(1340, "desktop"),
    b = await open(390, "mobile");
  stage = "요청 형식";
  await a.locator("#phrase").fill("실제 신청해줘");
  await a.locator("#start").click();
  await a.locator("#note").waitFor();
  stage = "팀 요청";
  await a.locator("#phrase").fill("마지미 전체 테스트해줘");
  await a.locator("#start").click();
  await a.locator("#cancel").waitFor();
  const first = (await a.evaluate(() => fetch("/api/state").then((r) => r.json()))).runs.find(
    (r) => r.mine,
  );
  assert.equal(first.count, 11);
  await b.locator(".check.running").first().waitFor({ state: "attached" });
  assert(!(await b.locator("#cancel").isVisible()));
  const denied = await b.evaluate(
    async (id) =>
      (
        await fetch("/api/runs/" + id + "/stop", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: "{}",
        })
      ).status,
    first.id,
  );
  assert.equal(denied, 403);
  stage = "진행 화면";
  await b.locator("#frame").waitFor();
  await b.waitForFunction(() => document.querySelector("#frame").naturalWidth > 0);
  await a.waitForFunction(() => document.querySelectorAll(".check.passed").length >= 2, null, {
    timeout: 35000,
  });
  await b.locator("#flow .mapCard").first().waitFor();
  await b.locator("#showList").click();
  await b.locator("#checks .check.passed").first().click();
  await b.locator("#follow").waitFor();
  await b.locator("#showMap").click();
  await b.locator("#follow").click();
  await b.locator("#follow").waitFor({ state: "hidden" });
  await b.screenshot({ path: join(output, "mobile-live.png"), fullPage: true });
  await a.screenshot({ path: join(output, "desktop-live.png"), fullPage: true });
  console.log("team view, stop permission and live frames OK");
  stage = "검사 완료";
  await a.locator("#repeat").waitFor({ timeout: 200000 });
  await b.locator("#repeat").waitFor({ timeout: 12000 });
  console.log("completed", await a.locator("#where").innerText());
  for (const [key, page] of [
    ["desktop", a],
    ["mobile", b],
  ]) {
    await page.screenshot({ path: join(output, key + "-done.png"), fullPage: true });
    const jobs = await page.evaluate(() =>
      Array.from(document.querySelectorAll(".check.failed"), (b) => b.innerText),
    );
    if (jobs.length) console.log(jobs);
    assert.equal(jobs.length, 0);
    assert.equal(await page.locator(".check.passed").count(), 11);
    assert(!(await page.locator("#overview").isVisible()));
    assert.doesNotMatch(await page.locator("body").innerText(), /모두 통과/);
    assert.equal(await page.locator("#flow").isVisible(), true);
    assert.equal(await page.locator("#connections .edge.branch").count(), 10);
    await page.locator("#showList").click();
    assert.doesNotMatch(await page.locator("#checks").innerText(), /통과/);
    await page.getByRole("button", { name: /부산 금정구 혜택/ }).click();
    assert.match(await page.locator("#hint").innerText(), /부산 금정구/);
    const frame = page.locator("#frame");
    const old = await frame.getAttribute("src");
    await page.locator("#zoom").click();
    await page.locator("#enlarged").waitFor();
    assert.equal(await page.locator("#largeFrame").getAttribute("src"), new URL(old, origin).href);
    await page.waitForFunction(() => document.querySelector("#largeFrame").naturalWidth > 0);
    await page.screenshot({ path: join(output, key + "-zoom.png") });
    await page.locator("#shrink").click();
    assert(!(await page.locator("#enlarged").isVisible()));
    await page.locator("#prev").click();
    assert.notEqual(old, await frame.getAttribute("src"));
    for (const width of [320, 375, 390, 430, 680, 820, 1280]) {
      await page.setViewportSize({ width, height: 880 });
      assert.equal(
        await page.evaluate(() => document.documentElement.scrollWidth > innerWidth),
        false,
        "overflow " + width,
      );
    }
  }
  stage = "기록 접근";
  const path = await b.locator("#frame").getAttribute("src");
  assert(path.startsWith("/screens/"));
  const unauth = await fetch(origin + path);
  assert.equal(unauth.status, 401);
  assert.equal((await b.request.get(origin + path)).status(), 200);
  console.log("navigation and screenshot privacy OK");
  stage = "첫 화면을 받기 전과 실패 후";
  // Simulate these responses in a private tab without cancelling or altering a team run.
  const preview = await browser.newPage({ viewport: { width: 320, height: 720 }, locale: "ko-KR" });
  preview.on("pageerror", (e) => errors.push(e.name));
  const run = await (await a.request.get(origin + "/api/runs/" + first.id)).json();
  const job = { ...run.jobs[0], frames: [] };
  const initial = {
    ...run,
    jobs: [job],
    status: "queued",
    checked: 0,
    count: 1,
    total: job.total,
    passed: 0,
  };
  await preview.route("**/api/state*", async (route) => {
    // Leave the next state request pending until this test page navigates away.
    if (new URL(route.request().url()).search) return;
    await route.fulfill({ json: { runs: [initial], current: initial.id, cursor: "preflight" } });
  });
  await preview.route("**/api/runs/" + first.id, (route) => route.fulfill({ json: initial }));
  for (const status of ["queued", "failed"]) {
    initial.status = status;
    job.status = status === "queued" ? "waiting" : "failed";
    job.reason = status === "failed" ? "홈 화면이 열리지 않아요." : "";
    await preview.goto(origin + "/team");
    await preview.locator("#summary").waitFor();
    assert(!(await preview.locator("#results").isVisible()));
    assert.equal(await preview.locator("#repeat").isVisible(), status === "failed");
    if (status === "failed")
      assert.equal((await preview.locator("body").innerText()).split(job.reason).length, 2);
  }
  await preview.close();
  assert.deepEqual(errors, []);
} catch (e) {
  console.error(
    stage,
    e.name,
    String(e.message)
      .replace(/#[^ ]+/g, "#…")
      .slice(0, 160),
  );
  process.exitCode = 1;
} finally {
  await browser.close();
}
