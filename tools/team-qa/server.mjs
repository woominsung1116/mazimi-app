import http from "node:http";
import { readFileSync, writeFileSync, existsSync, mkdirSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import { join, resolve } from "node:path";
import { createHash } from "node:crypto";
import { accessFor, randomSecret, teamOrigin } from "./access.mjs";
import { Refused, RunQueue } from "./queue.mjs";
import { createDesignSync } from "./design-sync.mjs";
import { requestPlan } from "./catalog.mjs";

const prefix = fileURLToPath(new URL("./", import.meta.url));
const assets = {
  "/": ["public/index.html", "text/html; charset=utf-8"],
  "/team": ["public/index.html", "text/html; charset=utf-8"],
  "/entry.js": ["public/entry.js", "text/javascript"],
  "/style.css": ["public/style.css", "text/css"],
  "/app.js": ["public/app.js", "text/javascript"],
  "/map.mjs": ["public/map.mjs", "text/javascript"],
  "/flow.mjs": ["public/flow.mjs", "text/javascript"],
  "/map.css": ["public/map.css", "text/css"],
  "/catalog.mjs": ["catalog.mjs", "text/javascript"],
  "/mazimi.png": ["public/mazimi.png", "image/png"],
};
const deny = () => {
  throw new Refused(403, "팀 전용 링크로 다시 열어 주세요.");
};
const notFound = () => {
  throw new Refused(404, "요청한 항목이 없어요.");
};
const badRequest = () => {
  throw new Refused(400, "요청 내용을 확인해 주세요.");
};
async function parse(req, limit = 1536) {
  if (!/^application\/json(?:; *charset=utf-8)?$/i.test(req.headers["content-type"] || "")) badRequest();
  const chunks = [];
  let length = 0;
  for await (const part of req) {
    length += part.length;
    if (length > limit) throw new Refused(413, "요청이 너무 길어요.");
    chunks.push(part);
  }
  try {
    const data = JSON.parse(Buffer.concat(chunks).toString("utf8"));
    if (!data || typeof data !== "object" || Array.isArray(data)) badRequest();
    return data;
  } catch {
    badRequest();
  }
}
function reply(res, code, data, format) {
  if (res.writableEnded || res.destroyed) return;
  res.writeHead(code, { "Content-Type": format || "application/json; charset=utf-8" });
  res.end(format ? data : JSON.stringify(data));
}
function thresholds() {
  const hits = new Map();
  return (key, max) => {
    const now = Date.now();
    if (hits.size > 512) for (const [k, v] of hits) if (now >= v.expires) hits.delete(k);
    if (hits.size >= 2048 && !hits.has(key)) throw new Refused(429, "잠시 뒤 다시 시도해 주세요.");
    let record = hits.get(key);
    if (!record || now >= record.expires) {
      record = { n: 0, expires: now + 60000 };
      hits.set(key, record);
    }
    if (++record.n > max) throw new Refused(429, "잠시 뒤 다시 시도해 주세요.");
  };
}
export function createService({ origin: primary, funnel, secret, root, web, revision, runner, bridge }) {
  const main = accessFor(secret, primary);
  const sites = new Map([[main.host, main]]);
  if (funnel) {
    if (!teamOrigin(funnel) || !funnel.endsWith(".ts.net")) throw new Error("Unexpected Funnel origin");
    const entry = accessFor(secret, funnel);
    sites.set(entry.host, entry);
  }
  const limited = thresholds();
  const listeners = new Set();
  const queue = new RunQueue({
    root,
    web,
    revision,
    runner,
    onChange: () => {
      for (const notify of listeners) notify();
    },
  });
  const design = createDesignSync({ root, queue, bridge });
  const server = http.createServer(
    { maxHeaderSize: 8192, requestTimeout: 10000, headersTimeout: 9000 },
    async (req, res) => {
      res.setHeader("Cache-Control", "private, no-store");
      res.setHeader("X-Content-Type-Options", "nosniff");
      res.setHeader("Referrer-Policy", "no-referrer");
      res.setHeader("Cross-Origin-Resource-Policy", "same-origin");
      res.setHeader("Permissions-Policy", "camera=(), microphone=(), geolocation=(), payment=()");
      res.setHeader("X-Robots-Tag", "noindex, nofollow, noarchive");
      res.setHeader("X-Frame-Options", "DENY");
      res.setHeader(
        "Content-Security-Policy",
        "default-src 'none'; script-src 'self'; connect-src 'self' http://127.0.0.1:8791 http://127.0.0.1:8792; style-src 'self'; img-src 'self'; font-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'",
      );
      try {
        const get = req.method === "GET";
        // Each hostname has its own invitation and cookies. Both read the same queue.
        const auth = sites.get(req.headers.host);
        if (!auth || !req.url?.startsWith("/") || req.url.startsWith("//") || req.url.length > 190) deny();
        const { origin } = auth;
        const url = new URL(req.url, origin),
          p = url.pathname;
        if (url.origin !== origin) deny();
        const channel = p.match(/^\/(internal\/)?figma\/(status|ticket|campaign|next|ack|failed|preview)$/);
        if (channel) {
          if (!design.enabled || origin !== "https://mazimi-qa.tail874359.ts.net" || url.search) notFound();
          const [, inside, action] = channel;
          if (inside) {
            if (req.method !== "POST" || req.headers.origin !== origin || !req.headers["x-mazimi-bridge"])
              notFound();
            return reply(
              res,
              200,
              design.internal(action, await parse(req, 24000), req.headers["x-mazimi-bridge"]),
            );
          }
          if (action !== "preview") notFound();
          if (req.method !== "POST" || req.headers.cookie || req.headers.authorization) deny();
          const peer = createHash("sha256")
            .update(req.headers["x-real-ip"] || req.socket.remoteAddress || "local")
            .digest("hex");
          limited("figma-preview:" + peer, 18);
          const data = await parse(req, 3350000);
          return reply(res, 200, design.external(action, data));
        }
        if (!get && req.method !== "POST") throw new Refused(405, "허용하지 않는 요청입니다.");
        if (get && p === "/" && design.enabled && origin === "https://mazimi-qa.tail874359.ts.net") {
          return reply(
            res,
            200,
            await readFile(join(prefix, "public/entry.html")),
            "text/html; charset=utf-8",
          );
        }
        if (get && Object.hasOwn(assets, p)) {
          const [file, type] = assets[p];
          return reply(res, 200, await readFile(join(prefix, file)), type);
        }
        if (get && p === "/healthz")
          return reply(res, queue.stopped ? 503 : 200, { ready: !queue.stopped });
        if ((!get || req.headers.origin) && req.headers.origin !== origin) deny();
        if (req.headers["sec-fetch-site"] && req.headers["sec-fetch-site"] !== "same-origin") deny();
        if (!get && p === "/session") {
          const peer = createHash("sha256")
            .update(req.headers["x-real-ip"] || req.socket.remoteAddress || "local")
            .digest("hex");
          limited("entry:" + peer, 45);
          const data = await parse(req);
          if (!auth.accept(data.code)) deny();
          // Opening the same link in a second tab must not steal the first tab's stop control.
          if (!auth.identify({ cookie: req.headers.cookie })) res.setHeader("Set-Cookie", auth.issue());
          return reply(res, 200, { ok: true });
        }
        const owner = auth.identify(req.headers);
        if (!owner) throw new Refused(401, "팀 전용 링크로 열어 주세요.");
        limited("read:" + owner, 480);
        if (get && p === "/api/state") {
          const after = url.searchParams.get("after");
          if (after === String(queue.cursor) && listeners.size < 60) {
            await new Promise((done) => {
              const finish = () => {
                clearTimeout(timer);
                listeners.delete(finish);
                res.off("close", finish);
                done();
              };
              const timer = setTimeout(finish, 16_000);
              listeners.add(finish);
              res.once("close", finish);
            });
          }
          return reply(res, 200, queue.list(owner));
        }
        const parts = p.match(/^\/api\/runs\/([0-9a-f-]{36})(?:\/(retry|stop))?$/);
        if (get && parts && !parts[2]) return reply(res, 200, queue.detail(parts[1], owner));
        const img = p.match(/^\/screens\/([0-9a-f-]{36})\/([a-z]+)\/(\d{3})\.png$/);
        if (get && img) {
          const run = queue.get(img[1]);
          const job = run.jobs.find((j) => j.key === img[2]);
          if (!job?.frames.some((f) => f.nn === img[3])) notFound();
          return reply(
            res,
            200,
            await readFile(join(queue.folder(run), job.key, img[3] + ".png")),
            "image/png",
          );
        }
        if (!get) {
          limited("submit:" + owner, 12);
          const data = await parse(req);
          if (p === "/api/runs") {
            const modes = ["text", "selected", "query"].filter((k) => Object.hasOwn(data, k));
            if (modes.length !== 1) badRequest();
            const { selected, query } = modes[0] === "text" ? requestPlan(data.text) : data;
            return reply(res, 202, queue.start({ owner, selected, query, width: data.width }));
          }
          if (parts?.[2] === "stop") {
            queue.cancel(parts[1], owner);
            return reply(res, 202, { ok: true });
          }
          if (parts?.[2] === "retry") {
            return reply(res, 202, queue.start({ owner, previous: queue.get(parts[1]) }));
          }
        }
        notFound();
      } catch (error) {
        const err =
          error instanceof Refused
            ? error
            : new Refused(500, "요청을 처리하지 못했어요. 잠시 뒤 다시 시도해 주세요.");
        reply(res, err.status, { error: err.message });
      }
    },
  );
  server.on("close", () => queue.close());
  const stop = () => {
    queue.close();
    for (const done of listeners) done();
    server.close();
  };
  return { server, queue, link: main.link, stop };
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  process.umask(0o077);
  const port = Number(process.env.PORT || 8790),
    bind = process.env.QA_BIND || "127.0.0.1";
  const origin = process.env.QA_ORIGIN || "http://127.0.0.1:" + port;
  if (bind !== "127.0.0.1" && (!origin.startsWith("https://") || !process.env.QA_ENTRY_FILE))
    throw new Error("Team HTTPS origin and private key file are required");
  const web = resolve(process.env.QA_WEB || "../../releases/mobile-figma");
  const root = resolve(process.env.QA_STATE || ".state");
  const key = process.env.QA_ENTRY_FILE || join(root, "key");
  if (!existsSync(join(web, "index.html")) || !process.env.MAT_ROOT)
    throw new Error("Set QA_WEB and MAT_ROOT");
  mkdirSync(root, { recursive: true });
  if (!process.env.QA_ENTRY_FILE && !existsSync(key))
    writeFileSync(key, randomSecret(), { flag: "wx", mode: 0o600 });
  const service = createService({
    root,
    web,
    origin,
    funnel: process.env.QA_FUNNEL_ORIGIN,
    secret: readFileSync(key, "utf8").trim(),
    bridge: process.env.QA_BRIDGE_FILE
      ? readFileSync(process.env.QA_BRIDGE_FILE, "utf8").trim()
      : undefined,
    revision: process.env.QA_REVISION || "local",
  });
  if (!process.env.QA_ENTRY_FILE)
    writeFileSync(join(root, "team-link.txt"), service.link + "\n", { mode: 0o600 });
  service.server.listen(port, bind, () => console.log("마지미 테스트 실행 중", origin));
  for (const signal of ["SIGTERM", "SIGINT"]) process.once(signal, service.stop);
}
