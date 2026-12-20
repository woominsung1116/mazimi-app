// Optional, local-only stdio adapter. No AI provider tokens enter this tool.
import { execFileSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { readFileSync, mkdirSync, lstatSync, renameSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createInterface } from "node:readline/promises";
import { Writable } from "node:stream";
import { cases, lookupText, widths } from "./catalog.mjs";
import { teamOrigin } from "./access.mjs";

const here = fileURLToPath(import.meta.url);
const folder = join(homedir(), ".config", "mazimi-team-qa");
const file = join(folder, "client.json");
const sizes = Object.keys(cases);
const uuid = /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;
const local = /^http:\/\/127\.0\.0\.1:\d{1,5}$/;
const protocols = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const object = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
class ClientError extends Error {}
function requireValid(ok, message = "검사 항목과 실행 번호를 확인해 주세요.") {
  if (!ok) throw new ClientError(message);
}
function validate({ origin, code, id }) {
  requireValid(teamOrigin(origin) || local.test(origin), "마지미 팀 테스트 주소를 확인해 주세요.");
  requireValid(
    typeof code === "string" &&
      /^[\w-]{43}$/.test(code) &&
      typeof id === "string" &&
      /^[\w-]{24}$/.test(id),
    "초대 링크 전체를 다시 등록해 주세요.",
  );
  return { origin, code, id };
}
export function config() {
  try {
    const info = lstatSync(file);
    requireValid(info.isFile() && (process.platform === "win32" || !(info.mode & 0o077)));
    return validate(JSON.parse(readFileSync(file, "utf8")));
  } catch {
    throw new ClientError("먼저 개인 컴퓨터에서 node mcp.mjs --connect 로 연결해 주세요.");
  }
}
export async function request(client, path, body) {
  const { origin, code, id } = client;
  const res = await fetch(origin + path, {
    method: body ? "POST" : "GET",
    headers: {
      Authorization: "Bearer " + code,
      Origin: origin,
      "X-Mazimi-Client": id,
      "Content-Type": "application/json",
    },
    redirect: "error",
    cache: "no-store",
    signal: AbortSignal.timeout(10000),
    body: body ? JSON.stringify(body) : undefined,
  });
  const errors = {
    401: "팀 초대 링크를 다시 등록해 주세요.",
    403: "팀 초대 링크를 확인해 주세요.",
    404: "보관 중인 검사 번호를 알려 주세요.",
    409: "진행 중인 검사와 실패 항목을 확인해 주세요.",
    429: "앞선 검사가 끝나면 다시 시도해 주세요.",
  };
  requireValid(res.ok, errors[res.status] || "테스트 페이지에서 검사 상태를 확인해 주세요.");
  if (path.startsWith("/screens/")) {
    requireValid(res.headers.get("content-type") === "image/png");
    const png = Buffer.from(await res.arrayBuffer());
    requireValid(png.length < 2500000 && png.subarray(0, 8).toString("hex") === "89504e470d0a1a0a");
    return png.toString("base64");
  }
  return res.json();
}
export async function connect() {
  const terminal = !!process.stdin.isTTY;
  if (terminal)
    process.stderr.write("개인 초대 링크를 붙여넣고 Enter를 누르세요. 입력은 표시되지 않습니다.\n");
  const input = createInterface({
    input: process.stdin,
    terminal,
    output: new Writable({
      write(chunk, enc, done) {
        done();
      },
    }),
  });
  let raw;
  try {
    if (terminal) raw = await input.question("");
    else
      for await (const line of input) {
        raw = line;
        break;
      }
  } finally {
    input.close();
  }
  requireValid(typeof raw === "string" && raw.length <= 256, "초대 링크 전체를 한 줄로 입력해 주세요.");
  let url;
  try {
    url = new URL(raw.trim());
  } catch {
    throw new ClientError("초대 링크를 확인해 주세요.");
  }
  requireValid(raw.trim() === url.origin + "/" + url.hash, "팀에서 받은 초대 링크 전체를 입력해 주세요.");
  const client = validate({
    origin: url.origin,
    code: url.hash.slice(1),
    id: randomBytes(18).toString("base64url"),
  });
  await request(client, "/api/state");
  mkdirSync(folder, { recursive: true, mode: 0o700 });
  const root = lstatSync(folder);
  requireValid(
    root.isDirectory() && (process.platform === "win32" || !(root.mode & 0o077)),
    "개인 설정 폴더의 읽기 권한을 확인해 주세요.",
  );
  const tmp = file + "." + client.id;
  writeFileSync(tmp, JSON.stringify(client), { mode: 0o600, flag: "wx" });
  renameSync(tmp, file);
  console.log("마지미 팀 테스트에 연결했어요.");
}
function install(name) {
  config();
  const args = ["mazimi", "--", process.execPath, here];
  if (name === "codex") execFileSync("codex", ["mcp", "add", ...args], { stdio: "inherit" });
  else if (name === "claude")
    execFileSync("claude", ["mcp", "add", "--scope", "user", "--transport", "stdio", ...args], {
      stdio: "inherit",
    });
  else throw new ClientError("codex 또는 claude 중 하나를 선택해 주세요.");
}

const schema = (properties = {}, required = []) => ({
  type: "object",
  properties,
  required,
  additionalProperties: false,
});
const idSchema = { type: "string", pattern: uuid.source };
const catalog = Object.fromEntries(sizes.map((id) => [id, cases[id].label]));
const definitions = [
  {
    name: "list_checks",
    description: "마지미에서 실행할 수 있는 검사 이름과 ID를 확인합니다.",
    inputSchema: schema(),
  },
  {
    name: "run_checks",
    description: "마지미 모바일 웹에서 선택한 항목만 예시 데이터로 검사합니다. 홈은 자동으로 확인합니다.",
    inputSchema: schema(
      {
        items: {
          type: "array",
          minItems: 1,
          maxItems: sizes.length,
          uniqueItems: true,
          items: { type: "string", enum: sizes },
        },
        width: { type: "integer", enum: widths, default: 390 },
      },
      ["items"],
    ),
  },
  {
    name: "search_app",
    description: "마지미 모바일 웹에서 공개 혜택을 실제 검색합니다. 검색어와 화면이 팀에 공유됩니다. 개인정보를 보내지 마세요.",
    inputSchema: schema({
      query: { type: "string", minLength: 1, maxLength: 80 },
      width: { type: "integer", enum: widths, default: 390 },
    }, ["query"]),
  },
  {
    name: "check_results",
    description: "ID로 진행과 실패 이유를 조회합니다. 생략하면 최근 3건을 요약합니다.",
    inputSchema: schema({ id: idSchema }),
  },
  {
    name: "retry_failed",
    description: "실패한 검사와 그로 인해 보류된 검사만 다시 시도합니다.",
    inputSchema: schema({ id: idSchema }, ["id"]),
  },
];
function summary(run) {
  const { id, status, title, width, checked, total, passed, count, nfailed } = run;
  return {
    id,
    status,
    title,
    width,
    checked,
    total,
    passed,
    count,
    nfailed,
    ...(Number.isSafeInteger(run.hits) ? { hits: run.hits } : {}),
    issues: run.jobs
      ?.filter((j) => ["failed", "blocked"].includes(j.status))
      .map(({ key, status, at, reason }) => ({ key, status, at, reason })),
  };
}
async function call({ name, arguments: args = {} }) {
  const def = definitions.find((d) => d.name === name);
  requireValid(
    def &&
      object(args) &&
      Object.keys(args).every((k) => Object.hasOwn(def.inputSchema.properties, k)) &&
      def.inputSchema.required.every((k) => Object.hasOwn(args, k)),
  );
  const { id, items, width = 390 } = args;
  if (id !== undefined) requireValid(typeof id === "string" && uuid.test(id));
  if (name === "list_checks") return catalog;
  if (name === "search_app") {
    const query = lookupText(args.query);
    requireValid(query && widths.includes(width), "개인정보나 링크를 빼고 80자 안으로 적어 주세요.");
    return summary(await request(config(), "/api/runs", { query, width }));
  }
  if (name === "run_checks") {
    requireValid(
      Array.isArray(items) &&
        items.length &&
        items.length <= sizes.length &&
        items.every((i) => sizes.includes(i)) &&
        new Set(items).size === items.length &&
        widths.includes(width),
    );
    return summary(await request(config(), "/api/runs", { selected: items, width }));
  }
  if (name === "retry_failed") return summary(await request(config(), "/api/runs/" + id + "/retry", {}));
  if (id) return summary(await request(config(), "/api/runs/" + id));
  const snapshot = await request(config(), "/api/state");
  return snapshot.runs.slice(0, 3).map(summary);
}
const failure = (e) => (e instanceof ClientError ? e.message : "마지미 연결과 설치 상태를 확인해 주세요.");
export async function dispatch(message) {
  const response = (data) => ({ jsonrpc: "2.0", id: message?.id ?? null, ...data });
  const reject = (code, message) => response({ error: { code, message } });
  if (!object(message) || message.jsonrpc !== "2.0" || typeof message.method !== "string")
    return reject(-32600, "Invalid Request");
  if (message.id === undefined) return;
  const { method, params = {} } = message;
  if (!["string", "number"].includes(typeof message.id) || !object(params))
    return reject(-32602, "Invalid params");
  if (method === "initialize")
    return response({
      result: {
        protocolVersion: protocols.includes(params.protocolVersion) ? params.protocolVersion : protocols[0],
        capabilities: { tools: {} },
        serverInfo: { name: "mazimi", version: "1.0.0" },
      },
    });
  if (method === "ping") return response({ result: {} });
  if (method === "tools/list") return response({ result: { tools: definitions } });
  if (method !== "tools/call") return reject(-32601, "Method not found");
  if (!definitions.some((d) => d.name === params.name)) return reject(-32602, "Unknown tool");
  try {
    const report = await call(params);
    return response({ result: { content: [{ type: "text", text: JSON.stringify(report) }] } });
  } catch (e) {
    return response({ result: { isError: true, content: [{ type: "text", text: failure(e) }] } });
  }
}
async function main() {
  if (process.argv[2] === "--connect") return connect();
  if (process.argv[2] === "--install") return install(process.argv[3]);
  if (process.argv[2])
    throw new ClientError(
      "node mcp.mjs --connect 또는 --install codex, --install claude 중 하나로 실행하세요.",
    );
  const pipe = createInterface({ input: process.stdin, crlfDelay: Infinity });
  for await (const line of pipe) {
    let answer;
    try {
      answer = await dispatch(JSON.parse(line));
    } catch {
      answer = { jsonrpc: "2.0", id: null, error: { code: -32700, message: "Parse error" } };
    }
    if (answer) process.stdout.write(JSON.stringify(answer) + "\n");
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  main().catch((e) => {
    console.error(failure(e));
    process.exitCode = 1;
  });
}
