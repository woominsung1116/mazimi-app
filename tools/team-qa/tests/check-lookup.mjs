// Run manually on a local test board. Only public guest searches reach Mazimi.
import { chromium } from "playwright";
import { readFile, mkdir } from "node:fs/promises";
import { join } from "node:path";
import assert from "node:assert/strict";

const link = (await readFile(process.argv[2] || ".state/team-link.txt", "utf8")).trim();
assert.equal(new URL(link).hostname, "127.0.0.1");
const output = process.argv[3] || ".state/lookup";
await mkdir(output, { recursive: true });
const browser = await chromium.launch();
try {
  const open = async (width) => {
    const page = await browser.newPage({ viewport: { width, height: width > 600 ? 1000 : 844 }, locale: "ko-KR" });
    await page.goto(link);
    await page.locator("#board").waitFor();
    return page;
  };
  const a = await open(1360), b = await open(390);
  const phrase = "토익 준비 어떻게 싸게 하지?";
  await a.locator("#phrase").fill(phrase);
  assert.match(await a.locator("#scope").innerText(), /공유/);
  assert.equal(await a.locator("#start").innerText(), "검색");
  const submitted = a.waitForResponse((r) => r.url().endsWith("/api/runs") && r.request().method() === "POST");
  await a.locator("#phrase").press("Enter");
  const r = await submitted;
  assert.equal(r.status(), 202);
  const run = await r.json();
  assert.equal(run.query, phrase);
  assert.equal(run.count, 1);
  await b.waitForFunction(id => document.querySelector("#history").value === id, run.id);
  assert(!(await b.locator("#cancel").isVisible()));
  for (const [suffix, p] of [["desktop", a], ["mobile", b]]) {
    await p.waitForFunction(() => /검색 결과 [\d,]+건/.test(document.getElementById("hits").textContent),
      null, { timeout: 85000 });
    await p.waitForFunction(() => {
      const nodes = Array.from(document.querySelectorAll(".mapCard img"));
      return nodes.length === 6 && nodes.every(i => i.naturalWidth > 0)
        && document.getElementById("frame").src.endsWith("/lookup/006.png");
    });
    assert((await p.locator("#searched").innerText()).includes(phrase));
    assert(!(await p.locator("#edit").isVisible()));
    assert(!(await p.locator("#checkIssue").isVisible()));
    assert(!(await p.evaluate(() => document.body.scrollWidth > innerWidth)));
    await p.screenshot({ path: join(output, suffix + "-lookup.png"), fullPage: true });
    console.log(suffix, await p.locator("#hits").innerText());
  }
  // Stop the repeat at the browser boundary. No second live lookup needed.
  let repeat;
  await a.route("**/api/runs", (route) => {
    repeat = route.request().postDataJSON();
    return route.fulfill({ status: 400, json: { error: "확인" } });
  });
  await a.locator("#repeat").click();
  await a.locator("#note").waitFor();
  assert.deepEqual(repeat, { query: phrase, width: 390 });
} finally {
  await browser.close();
}
