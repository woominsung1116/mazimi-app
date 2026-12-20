import { lookup } from "node:dns";
import { get } from "node:https";
import { lookupText } from "./catalog.mjs";
import { CheckError, requireThat } from "./scenarios.mjs";

const apiOrigin = "http://127.0.0.1:8080";
const hostname = "mazimi.168.138.36.235.sslip.io";
const programs = "/api/v1/programs";
const permitted = new Map([
  ["sort", ["deadline"]],
  ["page", ["1"]],
  ["per_page", ["1", "10", "14", "16", "20"]],
  ["status", ["open"]],
  ["closing_within", ["7"]],
]);

// Only public reads from the clean, guest mobile-web export. The URL, session
// and headers of the person who requested the check never reach production.
export function publicRead(url, query) {
  if (url.origin !== apiOrigin || url.username || url.password || url.hash) return null;
  if (url.pathname === "/api/v1/auth/providers" && !url.search) return "providers";
  if (url.pathname !== programs || !url.search) return null;
  const params = url.searchParams;
  if (new Set(params.keys()).size !== params.size) return null;
  for (const [k, v] of params) {
    if (k === "q" ? !v || lookupText(v) !== v : !permitted.get(k)?.includes(v)) return null;
  }
  if (!params.has("per_page")) return null;
  if (!params.has("q")) return "catalogue";
  // The app also requests nearby topics (16 rows); never count those as hits.
  if (params.get("per_page") === "16") return "related";
  if (params.get("q") !== query || params.get("page") !== "1" || params.get("per_page") !== "20")
    return null;
  return "primary";
}

export function resultInfo(json) {
  const total = json?.total;
  const items = json?.items;
  if (!Number.isSafeInteger(total) || total < 0 || !Array.isArray(items) ||
      json.page !== 1 || json.per_page !== 20 || (total === 0) !== (items.length === 0) ||
      items.length > Math.min(total, 20)) throw new Error("catalogue format");
  const first = items[0];
  const title = first?.title_display?.trim() || first?.title;
  if (total && (typeof title !== "string" || !title.trim())) throw new Error("catalogue item");
  return { total, title };
}

function fetchPublic(path, signal) {
  return new Promise((resolve, reject) => {
    const req = get({
      hostname, servername: hostname, path, agent: false, rejectUnauthorized: true,
      signal: AbortSignal.any([signal, AbortSignal.timeout(16000)]),
      headers: { accept: "application/json" },
      // The private Docker network has no Internet route. Resolve our own
      // reverse proxy locally while verifying the public host's TLS certificate.
      ...(process.env.QA_INTERNAL_CADDY === "1"
        ? { lookup: (_host, opts, cb) => lookup("mazimi-caddy-1", opts, cb) }
        : {}),
    }, (res) => {
      if (res.statusCode !== 200 || !/^application\/json\b/i.test(res.headers["content-type"] || "")) {
        res.destroy();
        reject(new Error("public response"));
        return;
      }
      const chunks = [];
      let bytes = 0;
      res.on("error", reject);
      res.on("data", (chunk) => {
        bytes += chunk.length;
        if (bytes > 2_000_000) res.destroy(new Error("response size"));
        else chunks.push(chunk);
      });
      res.on("end", () => {
        try { resolve(JSON.parse(Buffer.concat(chunks).toString("utf8"))); }
        catch (e) { reject(e); }
      });
    });
    req.on("error", reject);
  });
}

export async function guestDevice(browser, base, width, query, transport = fetchPublic) {
  if (!query || lookupText(query) !== query) throw new CheckError("검색어를 확인해 주세요.");
  const ctx = await browser.newContext({
    viewport: { width, height: 844 }, deviceScaleFactor: 1, serviceWorkers: "block",
    locale: "ko-KR", timezoneId: "Asia/Seoul",
  });
  const requests = new AbortController();
  const state = { ctx, errors: [], search: null, pending: new Set() };
  ctx.on("close", () => requests.abort());
  ctx.on("weberror", () => state.errors.push("page"));
  const headers = {
    "access-control-allow-origin": base, "access-control-allow-headers": "content-type",
    "access-control-allow-methods": "GET", "cache-control": "no-store",
  };
  let budget = 18;
  await ctx.routeWebSocket(/.*/, (socket) => socket.close());
  await ctx.route("**/*", async (route) => {
    const req = route.request(), url = new URL(req.url()), method = req.method();
    if (url.origin === base && ["GET", "HEAD"].includes(method)) return route.continue();
    const kind = publicRead(url, query);
    if (!kind || req.headers().authorization || !["GET", "OPTIONS"].includes(method))
      return route.abort("blockedbyclient");
    if (method === "OPTIONS") return route.fulfill({ status: 204, headers });
    if (--budget < 0) return route.abort("blockedbyclient");
    const pending = (async () => {
      let json, info;
      try {
        json = await transport(url.pathname + url.search, requests.signal);
        if (kind === "primary") info = resultInfo(json);
      } catch {
        // A failed read has no result. Preserve a visible failure, never substitute sample rows.
        if (kind === "primary") state.search = { failed: true };
        return route.fulfill({ status: 502, headers, json: {} }).catch(() => {});
      }
      if (info) state.search = info;
      await route.fulfill({ status: 200, headers, json }).catch(() => {});
    })();
    state.pending.add(pending);
    try { await pending; } finally { state.pending.delete(pending); }
  });
  return state;
}

export async function searchGuest({ base, page, state, run, check }) {
  const byName = (label) => page.getByLabel(label, { exact: true }).filter({ visible: true }).last();
  const text = (label) => page.getByText(label, { exact: true }).filter({ visible: true }).last();
  const see = (el) => el.waitFor({ state: "visible", timeout: 16500 });
  // Category detection triggers the list query after its first response. Let
  // dependent reads settle too, so the map captures cards instead of placeholders.
  const settle = async (ms) => {
    const until = Date.now() + ms;
    do {
      await page.waitForTimeout(160);
      if (!state.pending.size) break;
    } while (Date.now() < until);
  };
  const browse = "로그인 없이 둘러보기";
  await check("launchApp", async () => {
    await page.goto(base + "/login", { waitUntil: "domcontentloaded" });
    await see(text(browse));
    await page.evaluate(() => document.fonts.ready);
    await settle(3500);
  });
  await check("tapOn", async () => {
    await text(browse).click();
    await see(text("마감 임박 혜택"));
    await see(text("탐색"));
    await settle(8500);
  }, browse);
  await check("tapOn", async () => {
    await text("탐색").click();
    await see(byName("혜택 검색 열기"));
    await see(byName("대상 필터"));
    await settle(8500);
  }, "탐색");
  const input = byName("혜택 검색");
  await check("tapOn", async () => {
    await byName("혜택 검색 열기").click();
    await see(input);
  }, "혜택 검색 열기");
  await check("inputText", async () => {
    await input.fill(run.query);
    requireThat(await input.inputValue() === run.query, "입력한 검색어가 바뀌었어요.");
  });
  await check("inspect", async () => {
    await input.press("Enter");
    const deadline = Date.now() + 21000;
    while (!state.search && Date.now() < deadline) await page.waitForTimeout(100);
    requireThat(state.search, "입력한 문장을 그대로 보낸 검색 요청을 확인하지 못했어요.");
    requireThat(!state.search.failed, "마지미 서버에서 검색 결과를 받지 못했어요.");
    const { total, title } = state.search;
    try {
      await see(text(total + "건"));
      await see(text(total ? title : "검색 결과가 없어요"));
    } catch {
      throw new CheckError("서버 응답과 앱에 표시된 결과가 달라요.");
    }
    requireThat(await input.inputValue() === run.query, "결과 화면의 검색어가 바뀌었어요.");
    requireThat(!(await byName("대상 필터").isVisible()), "검색 중에 필터가 보여요.");
    await settle(4200);
    run.hits = total;
  });
}
