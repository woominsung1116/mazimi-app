import { NextResponse, type NextRequest } from "next/server";
import {
  SETUP_COOKIE,
  isSameOriginCall,
  isTokenPair,
  noStore,
  postToApi,
  setAdminSetupCookie,
  setSessionCookies,
} from "@/lib/server/session";

export const dynamic = "force-dynamic";

function result(status: number) {
  return noStore(new NextResponse(null, { status }));
}

// A setup grant is never accepted from page scripts. Only the server can
// supply the single-use grant bound to the browser that verified the account.
export async function POST(request: NextRequest, { params }: { params: Promise<{ action: string }> }) {
  const { action } = await params;
  if (action !== "login" && action !== "setup") return result(404);
  if (!isSameOriginCall(request)) return result(403);
  if (request.headers.get("content-type")?.split(";")[0].trim() !== "application/json") return result(415);
  if (Number(request.headers.get("content-length")) > 4096) return result(413);
  const body = await request.json().catch(() => null);
  if (
    typeof body?.login_id !== "string" ||
    typeof body?.password !== "string" ||
    body.login_id.length > 40 ||
    body.password.length > 512
  )
    return result(400);
  const setup = action === "setup";
  const proof = setup ? request.cookies.get(SETUP_COOKIE)?.value : undefined;
  if (setup && !proof) return result(401);

  try {
    const api = await postToApi(request, `/api/v1/auth/admin/${action}`, {
      login_id: body.login_id,
      password: body.password,
      proof,
    });
    if (!api.ok) {
      const res = result([400, 401, 403, 409, 422, 429].includes(api.status) ? api.status : 502);
      if (setup && api.status === 401) setAdminSetupCookie(res, "");
      return res;
    }
    const issued = await api.json();
    if (!isTokenPair(issued)) return result(502);
    const res = result(204);
    setAdminSetupCookie(res, "");
    setSessionCookies(res, issued.token, issued.refresh_token);
    return res;
  } catch {
    return result(502);
  }
}
