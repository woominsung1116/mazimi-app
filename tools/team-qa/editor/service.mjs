import http from "node:http";
import { randomBytes, timingSafeEqual } from "node:crypto";
import { readFile } from "node:fs/promises";
import { config, request } from "../mcp.mjs";
import { cases, widths } from "../catalog.mjs";
import { checkout, connection, publish, check, Problem, task } from "./repository.mjs";
import { replaceText, generate, applyChanges } from "./changes.mjs";
import { verify } from "./verify.mjs";
import { scope } from "./scope.mjs";
import { cliStatus, statusReader } from "./cli.mjs";
import { teamOrigin } from "../access.mjs";

export async function personalLogin(provider, signal, run = task) {
  check(provider === "codex" || provider === "claude");
  try {
    // Credentials and callbacks stay in the official CLI on this computer.
    // Neither the board nor this page receives the OAuth URL or any token.
    await run(provider, provider === "codex" ? ["login"] : ["auth", "login", "--claudeai"], {
      signal,
      timeout: 240000,
      max: 16384,
      interactiveLogin: true,
    });
    return { ok: true };
  } catch {
    throw new Problem("로그인을 마치지 못했어요. 이 PC에 해당 CLI가 설치됐는지 확인한 뒤 다시 시도해 주세요.");
  }
}

const random = () => randomBytes(32).toString("base64url");
const runPattern = /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;
const known = (value) => typeof value === "string" && Object.hasOwn(scope, value);
const dataImage = (data) => "data:image/png;base64," + data;
const assets = {
  "/": ["./public/index.html", "text/html; charset=utf-8"],
  "/style.css": ["./public/style.css", "text/css"],
  "/app.js": ["./public/app.js", "text/javascript"],
  "/mazimi.png": ["../public/mazimi.png", "image/png"],
};
const at = (id) => "/api/runs/" + id;
async function selection(client, data) {
  try {
    let { id, key, nn } = data;
    if (!id) {
      const { runs } = await request(client, "/api/state");
      id = runs.find((r) => r.checked > 0 && ["failed", "passed"].includes(r.status))?.id;
      check(id, "먼저 팀 테스트를 한 번 실행해 주세요.");
    }
    check(typeof id === "string" && runPattern.test(id));
    const run = await request(client, at(id));
    check(run.id === id && widths.includes(run.width));
    const jobs = run.jobs.filter((j) => known(j.key) && j.frames?.length);
    const job = key
      ? jobs.find((j) => j.key === key)
      : jobs.find((j) => j.status === "failed") || jobs.at(-1);
    check(job, "선택한 화면이 남아 있지 않아요. 검사 결과에서 다시 열어 주세요.");
    key = job.key;
    const frame = nn ? job.frames.find((f) => f.nn === nn) : job.frames.at(-1);
    check(
      frame &&
        typeof frame.nn === "string" &&
        /^\d{3}$/.test(frame.nn) &&
        cases[key].steps[Number(frame.nn) - 1],
    );
    nn = frame.nn;
    const png = await request(client, "/screens/" + id + "/" + key + "/" + nn + ".png");
    return {
      id,
      key,
      nn,
      width: run.width,
      label: cases[key].label,
      step: cases[key].steps[Number(nn) - 1],
      before: dataImage(png),
      revision: run.revision,
    };
  } catch (e) {
    if (e instanceof Problem) throw e;
    throw new Problem("검사 기록을 열 수 없어요. 초대 링크와 보관 중인 결과를 확인해 주세요.");
  }
}

async function sendDesign({ ticket, id, key, nn }, image, signal) {
  const res = await fetch("https://mazimi-qa.tail874359.ts.net/figma/preview", {
    method: "POST",
    headers: { "content-type": "application/json" },
    credentials: "omit",
    redirect: "error",
    signal: AbortSignal.any([signal, AbortSignal.timeout(12000)]),
    body: JSON.stringify({ ticket, run: id, key, nn, image }),
  });
  return res.ok && (await res.json()).queued === true;
}
export function createEditor({
  client = config(),
  port = 8791,
  provider = generate,
  inspect = connection,
  load = checkout,
  capture = selection,
  recheck = verify,
  submit = publish,
  probe = cliStatus,
  login = personalLogin,
  sync = sendDesign,
} = {}) {
  let draft,
    active,
    selected,
    sequence = 0;
  const token = random();
  const intents = new Map();
  const origin = "http://127.0.0.1:" + port;
  const reader = statusReader(probe);
  const connected = async (name, signal) => {
    check(name === "codex" || name === "claude");
    return (await probe(name, signal)) === "connected";
  };
  async function action(path, data) {
    if (path === "/stop") {
      check(
        active && active.job !== "/publish" && data.request === active.request,
        "중지할 작업이 없어요.",
      );
      active.controller.abort();
      return { stopped: true };
    }
    check(!active, "이미 작업 중이에요. 완료 후 다시 시도해 주세요.");
    const controller = new AbortController();
    const signal = controller.signal;
    const requestId = ++sequence;
    active = { job: path, controller, request: data.request };
    try {
      if (path === "/ai-login") {
        const intent = intents.get(data.intent);
        intents.delete(data.intent);
        check(
          intent && intent.provider === data.provider && Date.now() < intent.expires,
          "로그인 요청이 만료됐어요. 팀 테스트에서 다시 선택해 주세요.",
        );
        await login(intent.provider, signal);
        reader.reset();
        check(
          await connected(intent.provider, signal),
          "CLI 로그인을 확인하지 못했어요. 이 PC의 계정으로 다시 로그인해 주세요.",
        );
        return { ok: true };
      }
      if (path === "/open") {
        const [screen, remote, codex, claude] = await Promise.all([
          capture(client, data),
          inspect().catch(() => null),
          connected("codex", signal),
          connected("claude", signal),
        ]);
        const nonce = random();
        const ticket =
          typeof data.ticket === "string" && /^[\w-]{43}$/.test(data.ticket) ? data.ticket : null;
        selected = { ...screen, nonce, ticket };
        draft = null;
        return { screen, nonce, connection: remote, tools: { codex, claude }, team: client.origin };
      }
      check(
        selected && selected.nonce === data.nonce,
        "다른 탭에서 새 화면을 열었어요. 여기에서 다시 시작해 주세요.",
      );
      if (path === "/propose") {
        draft = null;
        const { key, step, width, nn } = selected;
        if (data.provider !== "direct") {
          check(
            await connected(data.provider, signal),
            "팀 테스트의 내 AI에서 이 PC의 CLI로 로그인해 주세요.",
          );
        }
        const { base, content } = await load(key);
        signal.throwIfAborted();
        const proposal =
          data.provider === "direct"
            ? replaceText(content, data.before, data.after)
            : await provider({ key, phrase: data.phrase, content, provider: data.provider, step, signal });
        signal.throwIfAborted();
        const updated = applyChanges(key, content, proposal);
        draft = { key, width, nn, ...updated, base, id: random(), status: "ready" };
        return {
          id: draft.id,
          title: updated.summary,
          changes: updated.changes,
          revision: base.commit.slice(0, 8),
        };
      }
      check(draft && draft.id === data.draft, "수정안을 다시 만들어 주세요.");
      if (path === "/check") {
        check(!draft.pushed && !draft.pull);
        draft.status = "checking";
        draft.proof = null;
        const result = await recheck(draft, signal);
        signal.throwIfAborted();
        draft.status = result.status;
        draft.steps = result.steps;
        let design;
        if (result.status === "passed") {
          draft.proof = random();
          if (selected.ticket && result.image) {
            const sent = await sync(selected, result.image, signal).catch(() => false);
            design = sent ? "queued" : "unavailable";
          }
        }
        return {
          design,
          status: result.status,
          after: result.image ? dataImage(result.image) : null,
          proof: draft.proof,
          steps: result.steps,
          at: result.at,
          reason: result.reason,
        };
      }
      if (path === "/publish") {
        check(
          data.confirm === true && draft.status === "passed" && data.proof && data.proof === draft.proof,
          "검사를 통과한 변경을 확인한 뒤 올려 주세요.",
        );
        return { url: await submit(draft, data.proof) };
      }
      throw new Problem("지원하지 않는 요청이에요.");
    } catch (e) {
      if (signal.aborted) throw new Problem("요청을 중지했어요.");
      throw e;
    } finally {
      if (sequence === requestId) active = null;
    }
  }
  const server = http.createServer(
    { maxHeaderSize: 8192, requestTimeout: 8000, headersTimeout: 8000 },
    async (req, res) => {
      res.setHeader("Cache-Control", "no-store");
      res.setHeader("Referrer-Policy", "no-referrer");
      res.setHeader("Cross-Origin-Resource-Policy", "same-origin");
      res.setHeader("Cross-Origin-Opener-Policy", "same-origin");
      res.setHeader("X-Frame-Options", "DENY");
      res.setHeader("X-Content-Type-Options", "nosniff");
      res.setHeader(
        "Content-Security-Policy",
        "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'",
      );
      const reply = (status, content, type) => {
        if (res.destroyed || res.writableEnded) return;
        res.writeHead(status, { "Content-Type": type ?? "application/json; charset=utf-8" });
        res.end(type ? content : JSON.stringify(content));
      };
      const no = () => reply(403, { error: "이 PC에서 마지미 수정 도구를 먼저 열어 주세요." });
      try {
        if (req.headers.host !== "127.0.0.1:" + port) return no();
        const bridge = req.url.match(/^\/ai-intent\/(codex|claude)$/);
        if (bridge || req.url === "/ai-status") {
          const source = req.headers.origin;
          const allowed =
            teamOrigin(source) ||
            source === "https://mazimi.168.138.36.235.sslip.io" ||
            (source === client.origin && /^http:\/\/127\.0\.0\.1:\d+$/.test(source));
          if (!allowed) return no();
          res.setHeader("Access-Control-Allow-Origin", source);
          res.setHeader("Vary", "Origin");
          res.setHeader("Access-Control-Allow-Methods", "POST");
          res.setHeader("Access-Control-Allow-Headers", "Content-Type");
          res.setHeader("Access-Control-Allow-Private-Network", "true");
          if (req.method === "OPTIONS") return reply(200, {});
          if (
            req.method !== "POST" ||
            req.headers["content-type"] !== "application/json" ||
            !(Number(req.headers["content-length"]) <= 96)
          )
            return no();
          req.resume();
          if (!bridge) return reply(200, await reader.read());
          for (const [key, value] of intents) if (value.expires < Date.now()) intents.delete(key);
          if (intents.size >= 10) return no();
          const intent = random();
          intents.set(intent, { provider: bridge[1], expires: Date.now() + 60000 });
          return reply(200, { intent });
        }
        if (req.method === "GET" && Object.hasOwn(assets, req.url)) {
          const [file, type] = assets[req.url];
          return reply(200, await readFile(new URL(file, import.meta.url)), type);
        }
        const key = req.headers["x-mazimi-editor"];
        if (
          req.method !== "POST" ||
          req.headers.origin !== origin ||
          req.headers["content-type"] !== "application/json" ||
          (req.headers["sec-fetch-site"] && req.headers["sec-fetch-site"] !== "same-origin") ||
          !/^[\w-]{43}$/.test(key) ||
          !timingSafeEqual(Buffer.from(key), Buffer.from(token))
        )
          return no();
        const chunks = [];
        let length = 0;
        for await (const part of req) {
          length += part.length;
          if (length > 5000) return reply(413, { error: "요청이 너무 길어요." });
          chunks.push(part);
        }
        const data = JSON.parse(Buffer.concat(chunks).toString("utf8"));
        check(data && typeof data === "object" && !Array.isArray(data));
        return reply(200, await action(req.url, data));
      } catch (e) {
        return reply(e instanceof Problem ? 400 : 500, {
          error:
            e instanceof Problem
              ? e.message
              : "작업을 완료하지 못했어요. 수정 도구가 실행 중인지 확인해 주세요.",
        });
      }
    },
  );
  return {
    server,
    origin,
    link: origin + "/#connect=" + token,
    close() {
      intents.clear();
      if (active?.job !== "/publish") active?.controller.abort();
      server.close();
    },
  };
}
