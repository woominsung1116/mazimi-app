/**
 * 서류 발급 → 보관함: the user issues a paper on the official site, in the
 * system browser, signed in by themselves; then picks the issued file and the
 * vault sheet saves it encrypted, tagged with the type the user started from
 * and dated today.
 *
 * Pure logic (no React Native imports) so node tests run it directly. The app
 * never automates the official site, never reads its pages and never sends
 * the file anywhere. Links come from the one issuer catalog
 * (lib/documentReadiness.ts DOCUMENT_CATALOG); this module only lets through
 * the ones on an official https host.
 */
import { DOCUMENT_CATALOG } from "./documentReadiness";
import type { DocumentType } from "./vault";

/** The hosts the catalog links to. A link on any other host is never opened. */
export const ISSUER_HOSTS: readonly string[] = ["www.gov.kr", "efamily.scourt.go.kr"];

/**
 * The host of an https URL, read the same way on every JS runtime: letters,
 * digits, dots and hyphens right after "https://", then the end or / ? #.
 * Anything else there (credentials, a port, a backslash) gives null.
 */
export function httpsHost(url: string): string | null {
  const m = /^https:\/\/([a-z0-9.-]+)(?=[/?#]|$)/.exec(url.toLowerCase());
  return m ? m[1] : null;
}

/** An https URL whose host is exactly one of ISSUER_HOSTS. */
export function isIssuanceUrl(url: string): boolean {
  const host = httpsHost(url);
  return !!host && ISSUER_HOSTS.includes(host);
}

export interface IssuanceTarget { type: DocumentType; issuer: string; url: string }

/** Where a type is issued online, or null (school and bank papers, a link off the allowlist). */
export function issuanceTarget(type: DocumentType): IssuanceTarget | null {
  const entry = DOCUMENT_CATALOG.find(e => e.type === type);
  const url = entry?.issuer.url;
  return entry && url && isIssuanceUrl(url) ? { type, issuer: entry.issuer.name, url } : null;
}

/** A route's `issue` param as an issuable type, or null for anything else. */
export function issueParam(value: unknown): DocumentType | null {
  if (typeof value !== "string") return null;
  const entry = DOCUMENT_CATALOG.find(e => e.type === value);
  return entry && issuanceTarget(entry.type) ? entry.type : null;
}

/** iOS reports the app container as /private/var/… or /var/… (one is a link to the other). */
const sameRoot = (uri: string) => uri.replace(/^file:\/\/\/private\/var\//, "file:///var/");

/**
 * A copy the app made in its own cache (document picker, camera, image
 * manipulator) and may delete once the vault holds the encrypted file. A file
 * anywhere else is the user's own and is never touched.
 */
export function isAppTempCopy(uri: string, cacheDirectory: string | null | undefined): boolean {
  if (!cacheDirectory) return false;
  const dir = sameRoot(cacheDirectory), file = sameRoot(uri);
  if (!file.startsWith(dir)) return false;
  const rest = file.slice(dir.length);
  return !!rest && !rest.split("/").some(part => part === ".." || part === "." || part === "") && !/%2e|%2f|\\/i.test(rest);
}

/** The cache folders the pickers write their copies into, swept at app start (lib/vault.ts). */
export const PICKER_CACHE_DIRS: readonly string[] = ["DocumentPicker", "ImagePicker", "ImageManipulator"];

/** Deletes the app's own plaintext copies among `uris`; errors are ignored (the file may already be gone). */
export async function discardTempCopies(uris: Iterable<string>, fs: { cacheDirectory: string | null; deleteAsync: (uri: string, options: { idempotent: boolean }) => Promise<void> }): Promise<number> {
  let deleted = 0;
  for (const uri of new Set(uris)) {
    if (!isAppTempCopy(uri, fs.cacheDirectory)) continue;
    await fs.deleteAsync(uri, { idempotent: true }).then(() => { deleted++; }, () => {});
  }
  return deleted;
}
