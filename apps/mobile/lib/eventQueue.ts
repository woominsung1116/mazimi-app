// On-device queue of behaviour events (lib/analytics.ts sends them).
// No React or RN imports, so scripts/check-event-queue.cjs runs it in node.
//
// - Each event gets its id when it is queued; a retry sends the same id, and
//   the server keeps one row per id.
// - A member's event is sent only while that member is signed in (never
//   under another account); a non-member's event goes to the anonymous
//   endpoint, which only counts it.
// - Kept at most MAX_AGE_MS (the server refuses older) and MAX_EVENTS (oldest
//   dropped first). A batch the server refuses as malformed (400/413/422) is
//   dropped: it can never succeed. Network failures, 401, 429 and 5xx keep it.
// - A member's events leave the device when that member signs out or
//   deletes the account (`purgeMember`).
// - Storage is written only when the queue changed.

export const STORAGE_KEY = "mazimi_behavior_events_v1";
export const MAX_BATCH = 50;
export const MAX_EVENTS = 500;
export const MAX_AGE_MS = 7 * 24 * 60 * 60 * 1000;

export type EventAttrs = {
  category?: string; provider?: string; purpose?: string;
  result_bucket?: "0" | "1-5" | "6-20" | "21+";
  link_kind?: "apply" | "official" | "source" | "issuer" | "form" | "other";
  kind?: string;
};

/** What the server receives for one event. */
export type WireEvent = {
  event_id: string; event_type: string; occurred_at: string;
  source?: string; program_id?: string; attrs?: EventAttrs;
};

/** A queued event: the wire event plus the member it belongs to (null: non-member). Kept on this device only. */
export type QueuedEvent = WireEvent & { member: string | null };

export type QueueStorage = {
  getItem: (key: string) => Promise<string | null>;
  setItem: (key: string, value: string) => Promise<void>;
};

/** Sends one batch; resolves to the HTTP status (0: no response). */
export type SendBatch = (events: WireEvent[], audience: "member" | "anonymous") => Promise<number>;

/** Storage writes one at a time, so an event queued during a send is never lost. */
let chain: Promise<unknown> = Promise.resolve();
function serial<T>(work: () => Promise<T>): Promise<T> {
  const next = chain.then(work, work);
  chain = next.catch(() => undefined);
  return next;
}

async function read(storage: QueueStorage): Promise<QueuedEvent[]> {
  try {
    const parsed = JSON.parse((await storage.getItem(STORAGE_KEY)) ?? "[]");
    return Array.isArray(parsed) ? parsed : [];
  } catch { return []; }
}

const fresh = (events: QueuedEvent[], now: number) =>
  events.filter(e => now - Date.parse(e.occurred_at) <= MAX_AGE_MS).slice(-MAX_EVENTS);

export function enqueue(storage: QueueStorage, event: QueuedEvent, now = Date.now()): Promise<void> {
  return serial(async () => { await storage.setItem(STORAGE_KEY, JSON.stringify(fresh([...await read(storage), event], now))); });
}

function wire({ member: _member, ...event }: QueuedEvent): WireEvent { return event; }

/** Whether a batch that got `status` leaves the queue. */
export const settled = (status: number) => (status >= 200 && status < 300) || status === 400 || status === 413 || status === 422;

/**
 * Sends what can be sent now: the signed-in member's events (or none when
 * signed out) and every non-member event, in batches of MAX_BATCH. Stops at
 * the first batch that must be retried. Returns how many events left the queue.
 */
export async function flush(storage: QueueStorage, send: SendBatch, currentMember: string | null, now = Date.now()): Promise<number> {
  const queued = await serial(async () => {
    const stored = await read(storage);
    const events = fresh(stored, now);
    if (events.length !== stored.length) await storage.setItem(STORAGE_KEY, JSON.stringify(events));
    return events;
  });
  const done = new Set<string>();
  for (const audience of ["member", "anonymous"] as const) {
    const ready = queued.filter(e => audience === "member" ? e.member !== null && e.member === currentMember : e.member === null);
    for (let i = 0; i < ready.length; i += MAX_BATCH) {
      const batch = ready.slice(i, i + MAX_BATCH);
      let status = 0;
      try { status = await send(batch.map(wire), audience); } catch { status = 0; }
      if (!settled(status)) break;
      for (const e of batch) done.add(e.event_id);
    }
  }
  if (done.size === 0) return 0;
  await serial(async () => { await storage.setItem(STORAGE_KEY, JSON.stringify((await read(storage)).filter(e => !done.has(e.event_id)))); });
  return done.size;
}

/** Drops every queued event of `member` (sign-out, account deletion). */
export function purgeMember(storage: QueueStorage, member: string): Promise<void> {
  return serial(async () => {
    const stored = await read(storage);
    const kept = stored.filter(e => e.member !== member);
    if (kept.length !== stored.length) await storage.setItem(STORAGE_KEY, JSON.stringify(kept));
  });
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
/** A programme id the server accepts, or nothing. */
export function programId(value: string | null | undefined): string | undefined {
  return value && UUID.test(value) ? value : undefined;
}

/** The result-count bucket a search reports (never the count itself). */
export function resultBucket(count: number): NonNullable<EventAttrs["result_bucket"]> {
  if (count <= 0) return "0";
  if (count <= 5) return "1-5";
  if (count <= 20) return "6-20";
  return "21+";
}

/** A filter value as the server admits it (`[a-z0-9_]`, 1-40), or nothing. Free text never passes. */
export function token(value: string | null | undefined): string | undefined {
  return value && /^[a-z0-9_]{1,40}$/.test(value) ? value : undefined;
}
