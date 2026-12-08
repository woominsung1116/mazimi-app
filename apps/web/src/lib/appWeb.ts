// Member screens live on the app web (APP_DOMAIN, the Expo web build), which
// has the consent screen with the 만 14세 check, 이용약관 and 개인정보처리방침.
// This site keeps only what is not a member screen: the admin and its
// sign-in, the session routes, the /bff proxy, the crawler policy page and
// the API.

/** This site's own paths: /admin, the session routes, the BFF proxy, the API and the crawler policy (CORPORATE_BOT_CONTACT_URL). */
const KEPT = /^\/(?:admin|auth|bff|api)(?:\/|$)|^\/crawler-policy\/?$/;

/** The app web screen for a member path of this site; anything else goes to its first screen. */
const MOVED: readonly [RegExp, (match: RegExpMatchArray) => string][] = [
  [/^\/login\/?$/, () => "/login"],
  [/^\/onboarding(?:\/.*)?$/, () => "/onboarding"],
  [/^\/programs\/?$/, () => "/explore"],
  [/^\/programs\/([^/]+)\/?$/, match => `/programs/${match[1]}`],
  [/^\/alerts\/?$/, () => "/notifications"],
  [/^\/my\/saved\/?$/, () => "/manage"],
  [/^\/my\/applications\/?$/, () => "/applications"],
  [/^\/settings\/?$/, () => "/profile"],
];

/**
 * Where a request to this site moves on the app web, as a path, or null when it stays.
 * The sign-in page stays only for the admin (callbackUrl under /admin, as the admin layout sends it).
 */
export function appWebPath(pathname: string, callbackUrl: string | null): string | null {
  if (KEPT.test(pathname)) return null;
  if (/^\/login\/?$/.test(pathname) && /^\/admin(?:[/?#]|$)/.test(callbackUrl ?? "")) return null;
  for (const [pattern, target] of MOVED) {
    const match = pathname.match(pattern);
    if (match) return target(match);
  }
  return "/";
}
