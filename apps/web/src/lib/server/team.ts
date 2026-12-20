import { createHash, createHmac } from "node:crypto";
import { readFile } from "node:fs/promises";
import { request as send } from "node:http";
import type { NextRequest } from "next/server";
import { ACCESS_COOKIE, apiInternalBase, forwardedFor } from "./session";

export const teamSite = "https://mazimi-qa.tail874359.ts.net";

export function isTeamHost(request: NextRequest) {
  return process.env.MAZIMI_TEAM_SITE === teamSite && request.headers.get("host") === new URL(teamSite).host;
}

// Only the web container can read this mount. The QA server never sees
// a user ID, an admin cookie, the API's bearer, or an OAuth verifier.
export async function teamConfig() {
  if (process.env.MAZIMI_TEAM_SITE !== teamSite) throw Error("Team site disabled");
  const file = process.env.MAZIMI_TEAM_CONFIG || "/run/mazimi-team/web.json";
  const config = JSON.parse(await readFile(file, "utf8"));
  if (![config.code, config.bridge].every((k) => typeof k === "string" && /^[\w-]{43}$/.test(k)))
    throw Error("Team configuration");
  return {
    code: config.code as string,
    bridge: config.bridge as string,
    local: config.local === true && !!process.env.MAZIMI_TEAM_CONFIG,
  };
}
export type TeamConfig = Awaited<ReturnType<typeof teamConfig>>;

// One graph can load dozens of thumbnails at once. Coalesce those reads for
// the same access cookie only. Never reuse this decision for writes.
const reads = new Map<string, { until: number; result: Promise<string | number> }>();
export async function adminFor(request: NextRequest) {
  const token = request.cookies.get(ACCESS_COOKIE)?.value;
  if (!token) return 401;
  const key = createHash("sha256").update(token).digest("hex");
  const hit = reads.get(key);
  if (request.method === "GET" && hit && hit.until > Date.now()) return hit.result;
  reads.delete(key);
  if (request.method !== "GET") return checkAdmin(request);
  const result = checkAdmin(request);
  if (reads.size < 128) {
    const item = { until: Date.now() + 5000, result };
    reads.set(key, item);
    setTimeout(() => {
      if (reads.get(key) === item) reads.delete(key);
    }, 5000).unref();
  }
  return result;
}
async function checkAdmin(request: NextRequest) {
  const token = request.cookies.get(ACCESS_COOKIE)?.value;
  if (!token) return 401;
  const response = await fetch(apiInternalBase() + "/api/v1/auth/me", {
    headers: { authorization: "Bearer " + token, ...forwardedFor(request) },
    redirect: "manual",
    cache: "no-store",
    signal: AbortSignal.timeout(7500),
  });
  if (!response.ok) return response.status === 401 ? 401 : response.status === 403 ? 403 : 503;
  const user = await response.json();
  return user.role === "admin" && typeof user.id === "string" && user.id.length > 0 ? (user.id as string) : 403;
}

export function teamRequest(
  config: TeamConfig,
  path: string,
  adminId: string,
  body?: Uint8Array,
  signal?: AbortSignal,
  bridge = false,
) {
  const method = body === undefined ? "GET" : "POST";
  const headers: Record<string, string> = {
    Host: new URL(teamSite).host,
    Origin: teamSite,
    "Content-Type": "application/json",
    "X-Mazimi-Client": createHmac("sha256", config.bridge)
      .update("admin/" + adminId)
      .digest("base64url")
      .slice(0, 24),
  };
  if (bridge) headers["X-Mazimi-Bridge"] = config.bridge;
  else headers.Authorization = "Bearer " + config.code;
  if (body !== undefined) headers["Content-Length"] = String(body.byteLength);
  return new Promise<{ status: number; data: Buffer<ArrayBuffer> }>((resolve, reject) => {
    const req = send(
      {
        hostname: config.local ? "127.0.0.1" : "mazimi-team-qa",
        port: config.local ? 18790 : 8790,
        method,
        path,
        headers,
        signal: AbortSignal.any([
          AbortSignal.timeout(path.startsWith("/api/state") ? 23000 : 9500),
          ...(signal ? [signal] : []),
        ]),
      },
      (res) => {
        const parts: Buffer[] = [];
        let length = 0;
        res.on("data", (data: Buffer) => {
          length += data.length;
          if (length > 3500000) {
            res.destroy(new Error("Team asset too large"));
            return;
          }
          parts.push(data);
        });
        res.on("error", reject);
        res.on("end", () => resolve({ status: res.statusCode ?? 502, data: Buffer.concat(parts) }));
      },
    );
    req.on("error", reject);
    req.end(body);
  });
}
