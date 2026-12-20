import { randomBytes, createHmac, timingSafeEqual } from "node:crypto";
export const teamOrigin = (origin) =>
  origin === "https://qa-mazimi.168.138.36.235.sslip.io" ||
  origin === "https://mazimi-qa.tail874359.ts.net";
const lifetime = 7 * 24 * 3600;
const token = (n) => randomBytes(n).toString("base64url");
export const randomSecret = () => token(32);
function sameText(a, b) {
  return (
    typeof a === "string" &&
    a.length === b.length &&
    /^[\w-]+$/.test(a) &&
    timingSafeEqual(Buffer.from(a), Buffer.from(b))
  );
}
export function accessFor(secret, origin) {
  if (!/^[\w-]{43}$/.test(secret))
    throw new Error("QA secret must contain 32 base64url-encoded random bytes");
  const base = new URL(origin);
  const secure = base.protocol === "https:";
  if (base.origin !== origin || (!secure && !(base.protocol === "http:" && base.hostname === "127.0.0.1")))
    throw new Error("QA origin");
  const sign = (purpose) =>
    createHmac("sha256", secret)
      .update(origin + "\n" + purpose)
      .digest("base64url");
  const invite = sign("team-entry");
  const cookie = secure ? "__Host-mazimiQA" : "mazimiQA";
  return {
    origin,
    host: base.host,
    link: origin + "/#" + invite,
    accept(code) {
      return sameText(code, invite);
    },
    issue(now = Date.now()) {
      const id = token(18) + "." + (Math.floor(now / 1000) + lifetime);
      return (
        cookie +
        "=" +
        id +
        "." +
        sign("browser " + id) +
        "; HttpOnly; SameSite=Strict; Path=/; Max-Age=" +
        lifetime +
        (secure ? "; Secure" : "")
      );
    },
    identify(headers, now = Date.now()) {
      // Only the private local CLI sends a bearer. Browsers use an HttpOnly cookie.
      if (headers.authorization) {
        const value = headers.authorization.slice(7);
        const id = headers["x-mazimi-client"];
        if (
          headers.authorization.startsWith("Bearer ") &&
          sameText(value, invite) &&
          /^[\w-]{24}$/.test(String(id))
        )
          return "cli-" + id;
        return null;
      }
      const raw = (headers.cookie || "")
        .split(/;\s*/)
        .find((p) => p.startsWith(cookie + "="))
        ?.slice(cookie.length + 1);
      const fields = raw?.split(".");
      if (fields?.length !== 3) return null;
      const [id, exp, mac] = fields;
      if (!/^[\w-]{24}$/.test(id) || !/^\d{10}$/.test(exp) || Number(exp) <= now / 1000) return null;
      return sameText(mac, sign("browser " + id + "." + exp)) ? id : null;
    },
  };
}
