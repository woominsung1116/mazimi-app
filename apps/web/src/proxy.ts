import { NextResponse, type NextRequest } from "next/server";
import { appWebPath } from "@/lib/appWeb";

/**
 * Member screens move permanently (301) to the app web (lib/appWeb). Off
 * without APP_DOMAIN (local development and the local checks), so this site
 * then serves every screen as before.
 */
export function proxy(request: NextRequest) {
  const appDomain = process.env.APP_DOMAIN?.trim();
  if (!appDomain) return NextResponse.next();
  const target = appWebPath(request.nextUrl.pathname, request.nextUrl.searchParams.get("callbackUrl"));
  if (target === null) return NextResponse.next();
  return NextResponse.redirect(new URL(target, `https://${appDomain}`), 301);
}

export const config = {
  // Build output and public files (sw.js, manifest.json) are never member screens.
  matcher: ["/((?!_next/|.*\\.[A-Za-z0-9]+$).*)"],
};
