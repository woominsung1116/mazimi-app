import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, statSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { once } from "node:events";
import { createService } from "../server.mjs";
import { randomSecret } from "../access.mjs";

const cli = fileURLToPath(new URL("../mcp.mjs", import.meta.url));
async function service(t) {
  const root = mkdtempSync(join(tmpdir(), "mazimi-api-"));
  const reserve = createServer();
  reserve.listen(0, "127.0.0.1");
  await once(reserve, "listening");
  const port = reserve.address().port;
  await new Promise((resolve) => reserve.close(resolve));
  const origin = "http://127.0.0.1:" + port;
  const runner = async (run) => {
    run.jobs.forEach((j) => {
      j.status = !run.retryOf && j.key === "local" ? "failed" : "passed";
    });
    run.status = run.jobs.some((j) => j.status === "failed") ? "failed" : "passed";
  };
  const s = createService({ origin, root, secret: randomSecret(), revision: "test", runner });
  s.server.listen(port, "127.0.0.1");
  await once(s.server, "listening");
  t.after(() => {
    s.stop();
    s.server.closeAllConnections();
    rmSync(root, { recursive: true, force: true });
  });
  const get = (path, headers = {}) => fetch(origin + path, { headers });
  const post = (path, data, headers = {}) =>
    fetch(origin + path, {
      method: "POST",
      headers: { Origin: origin, "Content-Type": "application/json", ...headers },
      body: JSON.stringify(data),
    });
  return { origin, root, link: s.link, code: new URL(s.link).hash.slice(1), get, post };
}

test("초대가 없는 조회, 교차 출처, 임의 입력과 기록 원문 접근을 막는다", async (t) => {
  const { get, post, code } = await service(t);
  const page = await get("/");
  assert.equal(page.status, 200);
  assert.equal(page.headers.get("referrer-policy"), "no-referrer");
  assert.match(page.headers.get("content-security-policy"), /frame-ancestors 'none'/);
  assert(!(await page.text()).includes(code));
  assert.equal((await get("/api/state")).status, 401);
  assert.equal((await get("/screens/missing")).status, 401);
  assert.equal((await post("/session", { code: "invalid" })).status, 403);
  assert.equal((await post("/session", { code }, { Origin: "https://example.org" })).status, 403);
  assert.equal((await post("/session", { code }, { "Content-Type": "text/plain" })).status, 400);
  assert.equal((await post("/session", { code: "a".repeat(1537) })).status, 413);
  const login = await post("/session", { code });
  assert.equal(login.status, 200);
  const auth = { Cookie: login.headers.get("set-cookie").split(";")[0] };
  assert.equal((await get("/api/state", auth)).status, 200);
  assert.equal((await get("/api/state", { ...auth, Origin: "https://example.org" })).status, 403);
  for (const path of [
    "/server.mjs",
    "/mcp.mjs",
    "/runs/test/run.json",
    "/screens/123/start/001.xml",
    "/.state/key",
  ]) {
    assert.equal((await get(path, auth)).status, 404);
  }
  const runs = "/api/runs";
  for (const data of [
    { width: 91, selected: ["guest"] },
    { selected: ["random"] },
    { text: "실제신청" },
    { text: null },
    { text: "비서 로그인 https://example.org" },
  ]) {
    assert.equal((await post(runs, data, auth)).status, 400);
  }
  assert.equal(
    (await post(runs, { text: "설문" }, { ...auth, Origin: "https://example.org" })).status,
    403,
  );
  const state = await (await get("/api/state", auth)).json();
  const update = get("/api/state?after=" + state.cursor, auth);
  const response = await post(runs, { text: "부산 금정구랑 검색 확인해 줘" }, auth);
  assert.equal(response.status, 202);
  const { id } = await response.json();
  const next = await (await update).json();
  assert(next.cursor > state.cursor);
  const run = await (await get(runs + "/" + id, auth)).json();
  assert.equal(run.status, "failed");
  assert.equal(run.mine, true);
  assert.deepEqual(
    run.jobs.map((j) => j.key),
    ["start", "local", "search"],
  );
  const raw = JSON.stringify(run);
  for (const value of [code, "부산 금정구랑", "owner", "actor", "session", "action", "token", "secret"])
    assert(!raw.includes(value));
  const retry = await (await post(runs + "/" + id + "/retry", {}, auth)).json();
  assert.equal(retry.count, 1);
  assert.equal(retry.retryOf, id);
  const detail = await (await get(runs + "/" + retry.id, auth)).json();
  assert.equal(detail.status, "passed");
  assert.equal(detail.jobs[0].key, "local");
  assert.equal((await post(runs + "/" + retry.id + "/retry", {}, auth)).status, 409);
  for (let i = 0; i < 4; i++) await post(runs, { selected: [] }, auth);
  assert.equal((await post(runs, { text: "지역" }, auth)).status, 429);
});
function invoke(home, args, input) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [cli, ...args], {
      cwd: home,
      env: { HOME: home, USERPROFILE: home, PATH: process.env.PATH },
      timeout: 15000,
    });
    let stdout = "",
      stderr = "";
    child.on("error", reject);
    child.stdout.on("data", (part) => {
      stdout += part;
    });
    child.stderr.on("data", (part) => {
      stderr += part;
    });
    child.on("close", (status) => resolve({ stdout, stderr, status }));
    child.stdin.end(input);
  });
}
test("개인 AI 연결은 정해진 도구만 노출하고 별도 설정에 초대를 보관한다", async (t) => {
  const { link, code, root } = await service(t);
  const bad = await invoke(root, ["--connect"], link.replace(/127\.0\.0\.1/, "example.org") + "\n");
  assert.equal(bad.status, 1);
  assert(!bad.stderr.includes(code));
  const login = await invoke(root, ["--connect"], link + "\n");
  assert(!login.stdout.includes(code));
  assert.equal(login.status, 0);
  const file = join(root, ".config", "mazimi-team-qa", "client.json");
  if (process.platform !== "win32") assert.equal(statSync(file).mode & 0o777, 0o600);
  assert.equal(
    Object.keys(JSON.parse(readFileSync(file)))
      .sort()
      .join(","),
    "code,id,origin",
  );
  const message = (id, method, params) => JSON.stringify({ jsonrpc: "2.0", id, method, params });
  const call = (id, name, args) => message(id, "tools/call", { name, arguments: args });
  async function run(lines) {
    const { status, stdout, stderr } = await invoke(root, [], lines.join("\n") + "\n");
    assert.equal(status, 0);
    assert(!stdout.includes(code) && !stderr.includes(code));
    assert(!stdout.includes("screens/") && !stdout.includes("Bearer "));
    return stdout
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line));
  }
  const [init, pong, list, keys, invalid, arbitrary, invalid2, started] = await run([
    message(1, "initialize", { protocolVersion: "2025-06-18" }),
    message(undefined, "notifications/initialized"),
    message(2, "ping"),
    message(3, "tools/list"),
    call(4, "list_checks", {}),
    call(5, "run_checks", { items: ["home"], extra: "https://example.org" }),
    call(6, "exec", {}),
    call(7, "check_results", { id: "../" }),
    call(8, "run_checks", { items: ["local", "brand"], width: 430 }),
  ]);
  assert.equal(init.result.protocolVersion, "2025-06-18");
  assert.deepEqual(pong.result, {});
  assert.equal(list.result.tools.length, 4);
  const value = (m) => JSON.parse(m.result.content[0].text);
  assert.equal(value(keys).local, "부산 금정구 혜택");
  assert(invalid.result.isError && invalid2.result.isError);
  assert.equal(arbitrary.error.code, -32602);
  const { id, count, width } = value(started);
  assert.equal(count, 3);
  assert.equal(width, 430);
  const [detail, retry, recent] = await run([
    call(9, "check_results", { id }),
    call(10, "retry_failed", { id }),
    call(11, "check_results", {}),
  ]);
  assert.equal(value(detail).issues[0].key, "local");
  assert.equal(value(retry).count, 1);
  assert.equal(value(recent)[0].status, "passed");
});
