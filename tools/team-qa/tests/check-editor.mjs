// Exercise a sample change on the local editor. Never send a PR or call an AI.
import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { resolve, join } from "node:path";
import { chromium } from "playwright";
import { randomBytes } from "node:crypto";

const out = resolve(process.argv[4] || ".state/check-editor");
const entry = pathToFileURL(resolve(process.argv[2] || ".state/editor-start.html")).href;
const invite = (await readFile(process.argv[3] || ".state/team-link.txt", "utf8")).trim();
const { origin, hash } = new URL(invite);
await mkdir(out, { recursive: true });
const client = randomBytes(18).toString("base64url");
const state = await (
  await fetch(origin + "/api/state", {
    headers: { Authorization: "Bearer " + hash.slice(1), "X-Mazimi-Client": client },
  })
).json();
const run = state.runs.find((r) => r.status === "passed" && r.count === 11 && r.width === 390);
assert(run, "Run the full 390px suite first.");
const browser = await chromium.launch();
let stage = "editor";
const errors = [];
try {
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 995 }, locale: "ko-KR" });
  await ctx.route("**/publish", (r) => {
    errors.push("unexpected submission");
    return r.abort();
  });
  const page = await ctx.newPage();
  page.setDefaultTimeout(25000);
  page.on("pageerror", (e) => errors.push(e.name));
  await page.goto(entry);
  await page.waitForURL("http://127.0.0.1:8791/**");
  await page.locator("#session").waitFor();
  assert(!page.url().includes("#"));
  assert((await page.locator("#repo").innerText()).includes("연결됨"));
  if (process.argv[5] === "dashboard") {
    const board = await ctx.newPage();
    await board.goto(invite);
    await board.locator("#board").waitFor();
    if (await board.locator("#history").isVisible()) await board.locator("#history").selectOption(run.id);
    await board.locator('[data-node="detail-002"]').click();
    assert.match(await board.locator("#hint").innerText(), /조건에 따른 대안/);
    assert((await board.locator("#frame").getAttribute("src")).endsWith("/detail/002.png"));
    await board.locator("#edit").click();
    await board.locator("#idea").fill("조건에 맞는 혜택을 더 볼까요?로 바꿔 줘");
    await board.screenshot({ path: join(out, "request.png") });
    await board.setViewportSize({ width: 320, height: 690 });
    assert(
      !(await board.evaluate(
        () =>
          document.body.scrollWidth > innerWidth ||
          document.querySelector("#modify").scrollWidth > document.querySelector("#modify").clientWidth,
      )),
    );
    const pending = ctx.waitForEvent("page");
    await board.locator("#continue").click();
    const next = await pending;
    await next.locator("#session").waitFor();
    assert((await next.locator("#instruction").inputValue()).includes("볼까요"));
    assert(!next.url().includes("#"));
    await next.close();
  }
  await page.goto("about:blank");
  await page.goto("http://127.0.0.1:8791/#run=" + run.id + "&key=detail&frame=002");
  await page.locator("#session").waitFor();
  stage = "prepare";
  await page.locator("#provider").selectOption("direct");
  await page.locator("#old").fill("내 조건에 맞는 다른 혜택을 찾고 있나요?");
  await page.locator("#replacement").fill("조건에 맞는 혜택을 더 볼까요?");
  await page.screenshot({ path: join(out, "before.png"), fullPage: true });
  await page.locator("#submit").click();
  await page.locator("#review:not([hidden]),#problem:not([hidden])").first().waitFor();
  if (await page.locator("#problem").isVisible()) throw Error(await page.locator("#problem").textContent());
  assert.match(await page.locator(".add").textContent(), /볼까요/);
  assert(!(await page.locator("#send").isVisible()));
  console.log("GitHub, selection and scoped change OK");
  stage = "verify";
  await page.locator("#test").click();
  await page.locator("#report:not([hidden]),#problem:not([hidden])").first().waitFor({ timeout: 900_000 });
  if (await page.locator("#problem").isVisible()) throw Error(await page.locator("#problem").textContent());
  const report = await page.locator("#report").innerText();
  console.log("check", report);
  assert.match(report, /^재검사 완료(?: · 피그마에 보냈어요\.)?$/);
  await page.waitForFunction(() => document.querySelector("#after").naturalWidth === 390);
  assert(
    await page.evaluate(
      () => document.querySelector("#before").src !== document.querySelector("#after").src,
    ),
  );
  await page.screenshot({ path: join(out, "compared.png"), fullPage: true });
  await page.locator("#send").click();
  await page.locator("#confirm").waitFor();
  assert.match(await page.locator("#confirmBody").textContent(), /공개 저장소/);
  await page.screenshot({ path: join(out, "confirm.png"), fullPage: true });
  await page.locator("#decline").click();
  for (const width of [320, 375, 390, 430, 680, 820, 1280]) {
    await page.setViewportSize({ width, height: 900 });
    assert(!(await page.evaluate(() => document.body.scrollWidth > innerWidth)), "overflow " + width);
    if (width === 390) await page.screenshot({ path: join(out, "mobile.png"), fullPage: true });
  }
  await page.locator("#again").click();
  assert(!(await page.locator("#send").isVisible()));
  assert.deepEqual(errors, []);
  console.log("before/after, viewport, review/cancel OK. No publication.");
} catch (e) {
  console.error(
    stage,
    e.name,
    e.message
      .replace(/#[^ ]+/g, "#…")
      .replace(/data:\S+/g, "…")
      .slice(0, 170),
  );
  process.exitCode = 1;
} finally {
  await browser.close();
}
