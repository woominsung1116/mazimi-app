import test from "node:test";
import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer } from "node:net";
import { readFileSync, writeFileSync } from "node:fs";
import { applyChanges, replaceText, generate, snippets } from "../editor/changes.mjs";
import { Problem, publish, repo } from "../editor/repository.mjs";
import { createEditor, personalLogin } from "../editor/service.mjs";
import { commandEnv } from "../editor/repository.mjs";
import { authState, statusReader } from "../editor/cli.mjs";
import { verify } from "../editor/verify.mjs";
import { scope } from "../editor/scope.mjs";
import { cases } from "../catalog.mjs";
const key = "detail",
  path = "components/ConditionOptions.tsx";
const before = "조건에 맞는 혜택",
  after = "다른 혜택";
const content = { [path]: "<View>\n<Text>조건에 맞는 혜택</Text>\n</View>" };
const proposal = { summary: "조건 안내 문구를 수정했어요.", edits: [{ path, before, after }] };
const base = { commit: "a".repeat(40), tree: "b".repeat(40), mobile: "c".repeat(40) };
const fakeInfo = { full_name: repo, default_branch: "main", private: false, permissions: { push: true } };
function draft() {
  return {
    id: "sample",
    proof: "reviewed",
    status: "passed",
    key,
    base,
    nn: "002",
    width: 390,
    steps: 6,
    ...applyChanges(key, content, proposal),
  };
}
test("화면별 파일만 바꾸고 중복, 경로 변경, 외부 연결 코드, 민감한 값은 거부", () => {
  assert.deepEqual(Object.keys(scope).sort(), Object.keys(cases).sort());
  assert(draft().files[0].content.includes(after));
  assert.equal(content[path], "<View>\n<Text>조건에 맞는 혜택</Text>\n</View>");
  assert.equal(draft().changes[0].line, 2);
  for (const delta of [
    { path: "../.env" },
    { path: "store/auth.ts" },
    { path: "components/BrandFavorite.tsx" },
    { before: "일치하지 않음" },
    { before: "View" },
    { after: "fetch('x')" },
    { after: "x".repeat(60) },
    { after: "process.env.DATABASE_URL" },
    { after: "https://example.org" },
    { after: "a".repeat(3300) },
    { after: before },
    { after: "javascript:alert(1)" },
  ]) {
    assert.throws(
      () => applyChanges(key, content, { ...proposal, edits: [{ ...proposal.edits[0], ...delta }] }),
      Problem,
    );
  }
  assert.throws(
    () => applyChanges(key, content, { ...proposal, edits: [...proposal.edits, ...proposal.edits] }),
    Problem,
  );
  assert.throws(() => replaceText(content, before, "<View/>"), Problem);
  assert.throws(() => replaceText(content, before, "#112233"), Problem);
  assert.equal(replaceText(content, before, after).edits[0].path, path);
  assert.throws(() => replaceText({ ...content, other: before }, before, after), Problem);
  const source = snippets({ [path]: "before\npassword=example\n" + content[path] }, "조건");
  assert(!JSON.stringify(source).includes("password"));
});
test("개인 CLI는 임시 폴더에서 수정안만 반환하고 초대 링크와 임의 명령을 보내지 않는다", async () => {
  for (const provider of ["codex", "claude"]) {
    let called = 0;
    const output = await generate(
      { key, content, phrase: "조건 문구를 짧게", provider },
      async (program, args, options) => {
        called++;
        assert.equal(program, provider);
        assert(!args.join(" ").includes("조건 문구를 짧게"));
        assert(options.input.includes("조건 문구를 짧게"));
        assert(!options.input.includes("sslip.io"));
        if (provider === "codex") {
          assert(
            args.includes("read-only") &&
              args.includes("--ignore-user-config") &&
              args.includes("--no-subagents"),
          );
          assert(!args.includes("--dangerously-bypass-approvals-and-sandbox"));
          const schema = JSON.parse(readFileSync(args[args.indexOf("--output-schema") + 1]));
          assert.equal(schema.additionalProperties, false);
          writeFileSync(args[args.indexOf("--output-last-message") + 1], JSON.stringify(proposal));
          return "";
        }
        assert.equal(args[args.indexOf("--tools") + 1], "");
        assert(args.includes("--strict-mcp-config"));
        return JSON.stringify({ structured_output: proposal });
      },
    );
    assert.equal(called, 1);
    assert.deepEqual(output, proposal);
  }
  for (const [provider, phrase] of [
    ["sh", "확인"],
    ["codex", "https://example.org/#private"],
    ["codex", "-".repeat(43)],
  ]) {
    await assert.rejects(
      generate({ key, content, provider, phrase }, () => assert.fail()),
      Problem,
    );
  }
});
test("검사 환경에는 네트워크, 로컬 디스크, 토큰이나 프롬프트를 연결하지 않는다", async () => {
  const server = async (cmd, args, { input }) => {
    assert.equal(cmd, "docker");
    if (args[0] === "info") return "1";
    if (args[0] === "image") return "found";
    assert.equal(args[0], "run");
    assert.equal(args[args.indexOf("--network") + 1], "none");
    assert.equal(args[args.indexOf("--user") + 1], "node");
    assert(!args.some((s) => /^(-v|-e|--env|--privileged|--mount|--volume)$/.test(s)));
    assert.deepEqual(Object.keys(JSON.parse(input)).sort(), ["files", "key", "nn", "tree", "width"]);
    return JSON.stringify({ image: "iVBORw0KGgo=", frame: "002", steps: 6, status: "passed" });
  };
  assert.equal((await verify(draft(), undefined, server)).steps, 6);
});
function fake(rollback = false) {
  const calls = [];
  const api = async (url, body) => {
    calls.push([url, body]);
    if (url === "") return fakeInfo;
    if (url === "branches/main")
      return {
        name: "main",
        commit: { sha: rollback ? "5".repeat(40) : base.commit, commit: { tree: { sha: base.tree } } },
      };
    if (url === "git/trees") return { sha: "d".repeat(40) };
    if (url === "git/commits") return { sha: "e".repeat(40) };
    if (url === "git/refs") return { ref: body.ref, object: { sha: body.sha } };
    if (url.startsWith("pulls?")) return [];
    if (url === "pulls") return { number: 47 };
    assert.fail();
  };
  return { api, calls };
}
test("검사를 통과한 파일로 새 브랜치와 검토용 PR 한 건만 만들고 main은 그대로 둔다", async () => {
  const { api, calls } = fake(),
    d = draft();
  const url = await publish(d, d.proof, api);
  assert.equal(url, "https://github.com/" + repo + "/pull/47");
  assert.equal(await publish(d, d.proof, api), url);
  const writes = calls.filter(([, body]) => body !== undefined);
  assert.deepEqual(
    writes.map(([url]) => url),
    ["git/trees", "git/commits", "git/refs", "pulls"],
  );
  const payload = writes[0][1];
  assert.equal(payload.base_tree, base.tree);
  assert.equal(payload.tree.length, 1);
  assert.equal(payload.tree[0].path, "apps/mobile/" + path);
  assert(payload.tree[0].content.includes(after));
  assert.deepEqual(writes[1][1].parents, [base.commit]);
  assert.match(writes[2][1].ref, /^refs\/heads\/qa\/detail-[0-9a-f]{12}$/);
  assert.equal(writes[3][1].draft, true);
  assert.equal(writes[3][1].head, d.branch);
  assert.equal(writes[3][1].base, "main");
  assert(!JSON.stringify(writes).includes("reviewed"));
});
test("검사 실패, 오래된 승인, 기준 버전 변경 또는 읽기 전용 권한이면 GitHub 쓰기를 막는다", async () => {
  const { api, calls } = fake(true);
  await assert.rejects(publish({ ...draft(), status: "failed" }, "reviewed", api), Problem);
  await assert.rejects(publish(draft(), "old", api), Problem);
  await assert.rejects(publish(draft(), "reviewed", api), /main/);
  await assert.rejects(
    publish(draft(), "reviewed", async (path) => {
      assert.equal(path, "");
      return { ...fakeInfo, permissions: { push: false } };
    }),
    /쓰기/,
  );
  assert(calls.every(([, body]) => !body));
});

test("로컬에서 별도 연결된 브라우저만 수정할 수 있고 검토 전송에는 새 확인이 필요하다", async (t) => {
  const reserve = createServer();
  reserve.listen(0, "127.0.0.1");
  await once(reserve, "listening");
  const port = reserve.address().port;
  await new Promise((done) => reserve.close(done));
  let submits = 0;
  const editor = createEditor({
    client: { origin: "https://example.com" },
    port,
    capture: async () => ({ key, nn: "002", width: 390 }),
    inspect: async () => ({ write: true }),
    load: async () => ({ base, content }),
    probe: async () => "signed_out",
    recheck: async () => ({ status: "passed", steps: 6 }),
    submit: async (d) => {
      submits++;
      assert.equal(d.changes[0].after, after);
      return "review";
    },
  });
  editor.server.listen(port, "127.0.0.1");
  await once(editor.server, "listening");
  t.after(() => {
    editor.close();
    editor.server.closeAllConnections();
  });
  const origin = editor.origin,
    token = new URL(editor.link).hash.split("=")[1];
  const post = (path, body = {}, override = {}) =>
    fetch(origin + path, {
      method: "POST",
      headers: {
        Origin: origin,
        "Content-Type": "application/json",
        "X-Mazimi-Editor": token,
        ...override,
      },
      body: JSON.stringify(body),
    });
  const root = await fetch(origin + "/");
  assert.equal(root.status, 200);
  assert(!(await root.text()).includes(token));
  assert.equal((await post("/open", {}, { "X-Mazimi-Editor": "shared-team-link" })).status, 403);
  assert.equal((await post("/open", {}, { Origin: "https://example.com" })).status, 403);
  assert.equal((await post("/open", {}, { "content-type": "text/plain" })).status, 403);
  assert.equal((await post("/open", { foo: "x".repeat(6000) })).status, 413);
  const { nonce } = await (await post("/open")).json();
  for (const name of ["codex", "claude", "other"]) {
    const result = await post("/propose", { nonce, provider: name, phrase: "제목 변경" });
    assert.equal(result.status, 400);
    if (name !== "other") assert.match((await result.json()).error, /CLI/);
  }
  const data = { nonce, provider: "direct", before, after };
  const { id: draftId } = await (await post("/propose", data)).json();
  const d = { nonce, draft: draftId };
  assert.equal((await post("/publish", { ...d, confirm: true })).status, 400);
  const { proof } = await (await post("/check", d)).json();
  assert(proof);
  assert.equal((await post("/publish", { ...d, proof })).status, 400);
  const changed = await (await post("/propose", data)).json();
  assert.equal((await post("/publish", { ...d, proof, confirm: true })).status, 400);
  assert.equal(submits, 0);
  const latest = { nonce, draft: changed.id };
  const verified = await (await post("/check", latest)).json();
  assert.equal((await post("/publish", { ...latest, proof: verified.proof, confirm: true })).status, 200);
  assert.equal(submits, 1);
  await post("/open");
  assert.equal((await post("/check", latest)).status, 400);
});

test("개인 로그인은 허용된 출처의 일회성 요청과 이 PC의 연결이 모두 필요하다", async (t) => {
  const reserve = createServer();
  reserve.listen(0, "127.0.0.1");
  await once(reserve, "listening");
  const port = reserve.address().port;
  await new Promise((done) => reserve.close(done));
  const site = "https://mazimi-qa.tail874359.ts.net";
  const sessions = [],
    sent = [];
  let verifyAccount = true;
  let passed = false;
  const editor = createEditor({
    client: { origin: site },
    port,
    capture: async () => ({ key, nn: "002", width: 390 }),
    inspect: async () => ({ write: true }),
    probe: async (name) => verifyAccount && sessions.includes(name) ? "connected" : "signed_out",
    login: async (provider) => {
      sessions.push(provider);
    },
    load: async () => ({ base, content }),
    recheck: async () => ({ status: passed ? "passed" : "failed", image: "example", steps: 6 }),
    sync: async (selection, image) => {
      sent.push([selection.ticket, image]);
      return true;
    },
  });
  editor.server.listen(port, "127.0.0.1");
  await once(editor.server, "listening");
  t.after(() => {
    editor.close();
    editor.server.closeAllConnections();
  });
  const token = new URL(editor.link).hash.split("=")[1];
  const post = (path, body = {}, origin = editor.origin, credential = token) =>
    fetch(editor.origin + path, {
      method: "POST",
      headers: {
        Origin: origin,
        "Content-Type": "application/json",
        ...(credential ? { "X-Mazimi-Editor": credential } : {}),
      },
      body: JSON.stringify(body),
    });
  const intent = (provider) => post("/ai-intent/" + provider, {}, site, null).then((r) => r.json());
  assert.equal((await post("/ai-intent/codex", {}, "https://example.com", null)).status, 403);
  assert.equal((await post("/ai-intent/other", {}, site, null)).status, 403);
  const getState = () => post("/ai-status", {}, site, null).then(r => r.json());
  assert.equal((await post("/ai-status", {}, "https://example.com", null)).status, 403);
  assert.equal((await post("/ai-status", { body: ".".repeat(120) }, site, null)).status, 403);
  assert.equal((await fetch(editor.origin + "/ai-status", { headers: { Origin: site } })).status, 403);
  const preflight = await fetch(editor.origin + "/ai-status", { method: "OPTIONS", headers: { Origin: site } });
  assert.equal(preflight.headers.get("access-control-allow-origin"), site);
  assert.equal(preflight.headers.get("access-control-allow-credentials"), null);
  assert.equal(preflight.headers.get("cache-control"), "no-store");
  assert.deepEqual(await getState(), { codex: "signed_out", claude: "signed_out" });
  const a = await intent("codex");
  assert.match(a.intent, /^[\w-]{43}$/);
  assert.equal((await post("/ai-login", { ...a, provider: "codex" }, editor.origin, null)).status, 403);
  assert.equal((await post("/ai-login", { ...a, provider: "claude" })).status, 400);
  assert.deepEqual(sessions, []);
  for (const provider of ["codex", "claude"]) {
    const payload = { ...(await intent(provider)), provider };
    assert.equal((await post("/ai-login", payload)).status, 200);
    assert.equal((await post("/ai-login", payload)).status, 400);
  }
  assert.deepEqual(sessions, ["codex", "claude"]);
  assert.deepEqual(await getState(), { codex: "connected", claude: "connected" });
  verifyAccount = false;
  const unverified = { ...(await intent("codex")), provider: "codex" };
  assert.equal((await post("/ai-login", unverified)).status, 400);
  assert.equal((await post("/ai-login", unverified)).status, 400);
  assert.deepEqual(await getState(), { codex: "signed_out", claude: "signed_out" });
  const ticket = "z".repeat(43);
  const start = async (extra) => {
    const { nonce } = await (await post("/open", extra)).json();
    const { id } = await (await post("/propose", { nonce, provider: "direct", before, after })).json();
    return { nonce, draft: id };
  };
  const selected = await start({ ticket });
  const checked = async (data) => (await post("/check", data)).json();
  assert.equal((await checked(selected)).proof, null);
  assert.deepEqual(sent, []);
  passed = true;
  assert.equal((await checked(selected)).design, "queued");
  assert.deepEqual(sent, [[ticket, "example"]]);
  assert.equal((await checked(await start({}))).design, undefined);
  assert.equal(sent.length, 1);
});

test("개인 계정 로그인만 연결로 표시하고 인증 출력과 다른 결제 수단은 전달하지 않는다", async () => {
  assert.equal(authState("codex", 0, "", "Logged in using ChatGPT\n"), "connected");
  assert.equal(authState("codex", 0, "Logged in using an API key", ""), "other");
  assert.equal(authState("codex", 1, "", "Not logged in"), "signed_out");
  assert.equal(authState("codex", 1, "", "Logged in using ChatGPT"), "unknown");
  assert.equal(authState("codex", undefined, "Logged in using ChatGPT", ""), "unknown");
  assert.equal(authState("claude", "ENOENT", "", ""), "install");
  assert.equal(authState("claude", 1, '{"loggedIn":false}', ""), "signed_out");
  assert.equal(authState("claude", 0, '{"loggedIn":true,"authMethod":"claude.ai","email":"X"}', ""), "connected");
  assert.equal(authState("claude", 0, '{"loggedIn":true,"authMethod":"api_key"}', ""), "other");
  assert.equal(authState("claude", 0, "not json", ""), "unknown");
  const probes = [];
  const reader = statusReader(async (name) => {
    probes.push(name);
    if (name === "codex") return "unexpected account details";
    throw new Error("private output");
  });
  const results = await Promise.all([reader.read(), reader.read(), reader.read()]);
  assert.equal(probes.length, 2);
  for (const result of results) assert.deepEqual(result, { codex: "unknown", claude: "unknown" });
  reader.reset();
  await reader.read();
  assert.equal(probes.length, 4);
});

test("인증과 수정 모두 개인 CLI를 사용하고 다른 인증 환경 변수를 넘기지 않는다", async () => {
  const keys = ["OPENAI_API_KEY","OPENAI_BASE_URL","CODEX_API_KEY","ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN","CLAUDE_CODE_OAUTH_TOKEN","CLAUDE_CODE_USE_BEDROCK","GITHUB_TOKEN"];
  const saved = keys.map(key => process.env[key]);
  try {
    for (const name of keys) process.env[name] = "test-only";
    for (const provider of ["codex", "claude"]) {
      const env = commandEnv(provider);
      for (const key of keys) assert.equal(key in env, false);
      const login = await personalLogin(provider, undefined, async (command, args, options) => {
        assert.equal(command, provider);
        assert.deepEqual(args, provider === "codex" ? ["login"] : ["auth","login","--claudeai"]);
        assert.equal(options.interactiveLogin, true);
      });
      assert.deepEqual(login, { ok: true });
      await assert.rejects(personalLogin(provider, undefined, () => { throw new Error("private"); }),
        err => err instanceof Problem && !err.message.includes("private"));
    }
    await assert.rejects(personalLogin("other", undefined, () => assert.fail()), Problem);
  } finally {
    keys.forEach((key, index) => {
      if (saved[index] === undefined) delete process.env[key];
      else process.env[key] = saved[index];
    });
  }
});

test("팀 화면과 연결 창 어느 쪽도 일반 웹 로그인으로 보내지 않는다", () => {
  for (const path of ["../editor/public/app.js", "../public/app.js"]) {
    const body = readFileSync(new URL(path, import.meta.url), "utf8");
    assert.doesNotMatch(body, /chatgpt\.com\/auth|claude\.ai\/login/);
  }
});
