import type { TemplateSource } from './pdf';

// One short-lived, single-use blank. No field data, session or filled file.
// The form screen must request fresh metadata before it can consume these bytes.
export function blankBuffer() {
  type Slot = { key:string; expires:number; bytes:Promise<Uint8Array | null> };
  let slot: Slot | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  function clear() { slot = null; clearTimeout(timer); }
  const key = (scope:string, s:TemplateSource) => JSON.stringify([scope,s.url,s.content_hash,s.byte_size]);
  function prepare(scope:string, s:TemplateSource, until:number, download:() => Promise<Uint8Array>) {
    const ttl = Math.min(until - Date.now(), 120000);
    if (!(ttl > 0) || !s.content_hash) return;
    if (slot?.key === key(scope,s) && slot.expires > Date.now()) return;
    clear();
    slot = {key:key(scope,s), expires:Date.now()+ttl, bytes:download().catch(() => null)};
    timer = setTimeout(clear, ttl);
  }
  async function take(scope:string, s:TemplateSource) {
    const item = slot;
    clear();
    if (!item || item.key !== key(scope,s) || item.expires <= Date.now()) return null;
    const result = await item.bytes;
    return item.expires > Date.now() ? result : null;
  }
  return {prepare,take,clear};
}
export const blankScope = (program:string, resource:string, sha:string | null) => JSON.stringify([program,resource,sha]);
