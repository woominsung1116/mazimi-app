// View an existing run only. Never issue a new run, model call or GitHub write.
import { chromium, firefox, webkit } from "playwright";
import { readFile, mkdir } from "node:fs/promises";
import { resolve, join } from "node:path";
import assert from "node:assert/strict";

const [source = ".state/team-link.txt", output = ".state/map", engine = "chromium"] = process.argv.slice(2);
const link = (await readFile(source, "utf8")).trim();
const origin = new URL(link).origin;
const dir = resolve(output);
await mkdir(dir, { recursive: true });
const browser = await { chromium, firefox, webkit }[engine].launch();
const errors = [];
let stage = "처음 열기";
const waitForFrames = async (page) => {
  await page.waitForFunction(
    () =>
      document.querySelectorAll(".mapCard img").length > 0 &&
      [...document.querySelectorAll(".mapCard img")].every((el) => el.naturalWidth > 0),
    null,
    { timeout: 40000 },
  );
  await page.evaluate(() =>
    Promise.all([...document.querySelectorAll(".mapCard img")].map((el) => el.decode())),
  );
};
const shot = async (page, suffix) => {
  await waitForFrames(page);
  await page.screenshot({
    path: join(dir, engine + "-" + suffix + ".png"),
    fullPage: true,
    animations: "disabled",
  });
};
async function open(width, height, touch = false) {
  const ctx = await browser.newContext({ viewport: { width, height }, locale: "ko-KR", hasTouch: touch });
  const page = await ctx.newPage();
  page.on("pageerror", (e) => errors.push(e.name));
  page.setDefaultTimeout(15000);
  await page.goto(link, { waitUntil: "domcontentloaded" });
  await page.locator("#board").waitFor();
  assert.equal(page.url(), origin + "/");
  assert(await page.locator("#share").isVisible());
  assert.equal(await page.evaluate(() => localStorage.length + sessionStorage.length), 0);
  const full = await page.evaluate(async () =>
    (await (await fetch("/api/state")).json()).runs.find(
      (r) => r.count === 11 && r.status === "passed" && r.width === 390,
    ),
  );
  assert(full, "먼저 기본 화면 전체 검사가 필요합니다.");
  if (await page.locator("#history").isVisible()) await page.locator("#history").selectOption(full.id);
  await page.waitForFunction(
    (id) =>
      document.querySelector("#history").value === id &&
      (document.querySelector("#frame").getAttribute("src") || "").includes(id) &&
      document.querySelectorAll(".edge.branch").length === 10,
    full.id,
  );
  await waitForFrames(page);
  assert.equal(await page.locator("#overview").isVisible(), false);
  assert.doesNotMatch(await page.locator("body").innerText(), /모두 통과/);
  assert.equal(await page.locator("#examples").isVisible(), false);
  const n = await page.locator(".mapCard").count();
  assert(n > 20 && n <= full.total);
  assert.equal(await page.locator("#world .mapCard[aria-pressed=true]").count(), 1);
  assert.equal(await page.locator("#screens [data-node^=survey-]").count(), 5);
  assert((await page.locator("#mapCount").innerText()).includes(full.checked + "단계"));
  return page;
}
async function checkView(p) {
  await p.waitForFunction(() => {
    const bounds = document.getElementById("mapWindow").getBoundingClientRect();
    return (
      bounds.width > 0 &&
      [...document.querySelectorAll(".mapCard")].every((b) => {
        const r = b.getBoundingClientRect();
        return (
          r.left >= bounds.left - 1 &&
          r.right <= bounds.right + 1 &&
          r.top >= bounds.top - 1 &&
          r.bottom <= bounds.bottom + 1
        );
      })
    );
  });
  assert(!(await p.evaluate(() => document.documentElement.scrollWidth > innerWidth)));
}
try {
  const p = await open(1440, 972);
  await checkView(p);
  await shot(p, "overview");
  stage = "빠른 검사와 설정";
  for (const [popup, child] of [
    ["#quick", "#examples button:first-child"],
    ["#options", "#size"],
  ]) {
    const summary = p.locator(popup + " > summary");
    await summary.click();
    assert(await p.locator(child).isVisible());
    await summary.focus();
    await p.keyboard.press("Escape");
    assert(!(await p.locator(child).isVisible()));
  }
  stage = "한 단계 선택과 수정 연결";
  await p.locator('[data-node="detail-002"]').click();
  assert((await p.locator("#frame").getAttribute("src")).endsWith("/detail/002.png"));
  await p.locator("#edit").click();
  const dest = new URL(await p.locator("#continue").getAttribute("href"));
  assert.equal(dest.origin, "http://127.0.0.1:8791");
  assert.equal(new URLSearchParams(dest.hash.slice(1)).get("frame"), "002");
  assert(!dest.hash.includes(new URL(link).hash.slice(1)));
  await p.locator("#dismiss").click();
  stage = "전체 및 항목별 이동";
  await p.locator("#route").selectOption("detail");
  await waitForFrames(p);
  assert.equal(await p.locator("#where").innerText(), "1 / 4");
  assert.equal(await p.locator(".edge.branch").count(), 0);
  await p.locator("#next").click();
  await p.locator("#prev").click();
  assert(await p.locator("#prev").isDisabled());
  await p.locator("#next").click();
  await shot(p, "detail");
  await p.locator("#next").click();
  await p.locator("#next").click();
  assert(await p.locator("#next").isDisabled());
  assert((await p.locator("#frame").getAttribute("src")).endsWith("/detail/004.png"));
  if ((await p.locator('[data-node="detail-004"]').count()) === 0) {
    assert.equal(await p.locator(".edge.return").count(), 1);
    assert.equal(await p.locator("#step option").count(), 4);
    await p.locator("#step").selectOption({ index: 1 });
    await p.waitForFunction(() =>
      document.querySelector("#frame").getAttribute("src").endsWith("/detail/002.png"),
    );
    assert((await p.locator("#frame").getAttribute("src")).endsWith("/detail/002.png"));
  }
  await p.locator("#fit").click();
  await checkView(p);
  assert.equal(await p.locator("#route").inputValue(), "");
  assert.equal(await p.locator(".edge.branch").count(), 10);
  stage = "확대, 이동, 원래 크기, 큰 화면";
  const matrix = () => p.locator("#world").evaluate((n) => n.style.transform);
  const before = await matrix();
  await p.locator("#bigger").click();
  const zoomed = await matrix();
  assert.notEqual(zoomed, before);
  const r = await p.locator("#mapWindow").boundingBox();
  await p.mouse.move(r.x + 38, r.y + 52);
  await p.mouse.down();
  await p.mouse.move(r.x + 94, r.y + 94, { steps: 6 });
  await p.mouse.up();
  assert.notEqual(await matrix(), zoomed);
  await p.locator("#fit").click();
  assert.equal(await matrix(), before);
  await p.locator("#fullMap").click();
  await p.locator("#wideMap[open]").waitFor();
  await checkView(p);
  await p.locator('[data-node="assistant-002"]').click();
  assert((await p.locator("#frame").getAttribute("src")).endsWith("/assistant/002.png"));
  await p.locator("#zoom").click();
  await p.locator("#enlarged[open]").waitFor();
  await p.locator("#shrink").click();
  await p.keyboard.press("Escape");
  await p.locator("#wideMap").waitFor({ state: "hidden" });
  await p.locator("#showList").click();
  await p.locator('.check[data-key="local"]').click();
  await p.locator("#showMap").click();
  await checkView(p);
  assert((await p.locator("#frame").getAttribute("src")).endsWith("/local/003.png"));
  stage = "작은 화면";
  const m = await open(390, 844, true);
  await checkView(m);
  await shot(m, "phone");
  await m.locator('[data-node="survey-003"]').tap();
  assert.equal(await m.locator("#route").inputValue(), "survey");
  assert.equal(await m.locator("#where").innerText(), "3 / 5");
  assert((await m.locator("#frame").getAttribute("src")).endsWith("/survey/003.png"));
  await shot(m, "selected");
  await m.locator("#fit").tap();
  for (const width of [320, 375, 430, 660, 740, 820, 1024, 1280]) {
    await m.setViewportSize({ width, height: 845 });
    await checkView(m);
    assert(await m.locator("#fit").isVisible());
    assert(
      await m.locator(".mapTools").evaluate((el) => el.scrollWidth <= el.clientWidth),
      "toolbar " + width,
    );
  }
  stage = "같은 탭에서 초대 다시 열기";
  const tab = await browser.newPage();
  await tab.goto(origin + "/team");
  await tab.locator("#entry").waitFor();
  await tab.goto(link);
  await tab.locator("#board").waitFor({ timeout: 15000 });
  assert(!tab.url().includes("#"));
  assert.deepEqual(errors, []);
  console.log(engine, "OK · 전체 보기, 화면 선택, 뒤로 이동, 확대, 편집 연결, 터치, 화면 폭 8종");
} catch (e) {
  console.error(
    engine,
    stage,
    e.name,
    e.message
      .split("\n")[0]
      .replace(/#[\w-]{25,}/g, "#…")
      .slice(0, 108),
  );
  process.exitCode = 1;
} finally {
  await browser.close();
}
