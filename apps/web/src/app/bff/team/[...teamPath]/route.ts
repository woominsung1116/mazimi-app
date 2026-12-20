import { NextResponse, type NextRequest } from "next/server";
import { isSameOriginCall, noStore } from "@/lib/server/session";
import { adminFor, teamConfig, teamRequest } from "@/lib/server/team";

export const dynamic = "force-dynamic";
const error = (status: number, message: string) => noStore(NextResponse.json({ error: message }, { status }));
const assets = new Map([
  ["board", "text/html; charset=utf-8"],
  ["app.js", "text/javascript"],
  ["map.mjs", "text/javascript"],
  ["flow.mjs", "text/javascript"],
  ["catalog.mjs", "text/javascript"],
  ["style.css", "text/css"],
  ["map.css", "text/css"],
  ["mazimi.png", "image/png"],
]);

// This is an admin-only view of the same QA queue. A public team invitation
// cannot authenticate here. No request headers or cookies flow into QA.
async function handle(request: NextRequest, { params }: { params: Promise<{ teamPath: string[] }> }) {
  const { teamPath } = await params;
  if (teamPath.some((p) => !p || p === "." || p === ".." || /[^a-zA-Z0-9_.-]/.test(p)))
    return error(404, "없는 경로입니다.");
  const path = teamPath.join("/");
  const get = request.method === "GET";
  const image = /^screens\/[0-9a-f-]{36}\/[a-z]+\/[0-9]{3}\.png$/.test(path);
  const asset = assets.get(path);
  if (get && (image || asset)) {
    if (request.headers.get("sec-fetch-site") !== "same-origin") return error(403, "관리자에서 열어 주세요.");
  } else if (!isSameOriginCall(request)) return error(403, "관리자에서 열어 주세요.");
  const read = path === "api/state" || /^api\/runs\/[0-9a-f-]{36}$/.test(path);
  const write = path === "api/runs" || /^api\/runs\/[0-9a-f-]{36}\/(retry|stop)$/.test(path);
  const bridge = /^figma\/(status|ticket|campaign)$/.test(path);
  if (get ? !(asset || image || read) : !(write || bridge)) return error(404, "없는 경로입니다.");
  try {
    const user = await adminFor(request);
    if (typeof user !== "string") return error(user, "관리자 로그인을 확인해 주세요.");
    const config = await teamConfig();
    let payload: Uint8Array | undefined;
    if (!get) {
      const limit = bridge ? 24000 : 1536;
      if (!request.headers.get("content-type")?.toLowerCase().startsWith("application/json"))
        return error(400, "잘못된 형식입니다.");
      if (Number(request.headers.get("content-length")) > limit) return error(413, "요청이 너무 큽니다.");
      const reader = request.body?.getReader();
      if (!reader) return error(400, "요청을 확인해 주세요.");
      const out = new Uint8Array(limit);
      let n = 0;
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        if (n + value.length > limit) {
          await reader.cancel();
          return error(413, "요청이 너무 큽니다.");
        }
        out.set(value, n);
        n += value.length;
      }
      payload = out.slice(0, n);
    }
    const after = request.nextUrl.searchParams.get("after");
    const query = path === "api/state" && after && /^[\w-]{1,64}$/.test(after) ? "?after=" + after : "";
    const target = path === "board" ? "/team" : (bridge ? "/internal/" : "/") + path + query;
    const origin = await teamRequest(config, target, user, payload, request.signal, bridge);
    const headers = {
      "Content-Type":
        origin.status === 200 && asset ? asset : image && origin.status === 200 ? "image/png" : "application/json",
      "Cache-Control": "private, no-store",
      "X-Frame-Options": "SAMEORIGIN",
      "X-Content-Type-Options": "nosniff",
      "Referrer-Policy": "no-referrer",
      "Cross-Origin-Resource-Policy": "same-origin",
      "Content-Security-Policy":
        "default-src 'none'; script-src 'self'; connect-src 'self' http://127.0.0.1:8791 http://127.0.0.1:8792; style-src 'self'; img-src 'self'; font-src 'self'; base-uri 'none'; frame-ancestors 'self'; form-action 'none'",
    };
    return new NextResponse(origin.data, { status: origin.status, headers });
  } catch {
    return error(503, "팀 테스트에 연결하지 못했어요.");
  }
}
export { handle as GET, handle as POST };
