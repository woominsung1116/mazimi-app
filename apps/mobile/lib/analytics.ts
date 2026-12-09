// ---------------------------------------------------------------------------
// Behaviour events (POST /api/v1/events, /api/v1/events/anonymous).
//
// `trackEvent` queues one event on this device and returns at once; the queue
// (lib/eventQueue.ts) is sent every 30 s, when the app goes to the background
// and on the next launch, retrying with the same event ids. Nothing here ever
// blocks or fails a screen.
//
// Members' events are stored by the server under a pseudonym; non-members'
// events are only counted (no identifier). What may be sent is fixed: event
// type, where it happened (source), a programme id, and a few short filter
// tokens. Never search text, chat text, profile answers or documents.
// No impressions, no time-on-screen.
// ---------------------------------------------------------------------------

import AsyncStorage from "@react-native-async-storage/async-storage";
import * as Crypto from "expo-crypto";
import { AppState } from "react-native";
import { behaviorEventsStarted } from "../constants/legal";
import { useAuthStore } from "../store/auth";
import { API_BASE_URL } from "./apiBaseUrl";
import { enqueue, flush, programId, purgeMember, settled, type EventAttrs, type QueueStorage, type WireEvent } from "./eventQueue";

export type BehaviorEvent =
  | "app_open"
  | "detail_view"
  | "search"
  | "search_failed"
  | "outbound_click"
  | "apply_assistant_started"
  | "documents_step_reached"
  | "notification_open";

/** Where the event happened (detail_view: where the person came from). */
export type EventSource =
  | "home" | "explore" | "search" | "recommendation" | "notification" | "assistant" | "share"
  | "saved" | "detail" | "compare" | "apply_assistant" | "journey" | "vault" | "form" | "other";

export interface EventInput {
  source?: EventSource;
  program_id?: string | null;
  attrs?: EventAttrs;
}

/** Events the server accepts from a non-member (counts only). Others are dropped while signed out. */
const ANONYMOUS: ReadonlySet<BehaviorEvent> = new Set(["app_open", "detail_view", "search", "search_failed", "outbound_click"]);
const FLUSH_INTERVAL_MS = 30_000;
const APP_OPEN_GAP_MS = 30 * 60_000;

const MAX_BACKOFF_MS = 30 * 60_000;

const storage: QueueStorage = AsyncStorage;
let flushing = false;
/** After a send that must be retried, waits double each time (30 s up to 30 min). */
let failures = 0;
let retryAt = 0;
let retry = false;
/** The member the running flush sends for; a batch is sent only while that member is still signed in. */
let flushMember: string | null = null;

async function post(path: string, events: WireEvent[], token: string | null): Promise<number> {
  const response = await fetch(`${API_BASE_URL}${path}`, {
    method: "POST",
    headers: { "Content-Type": "application/json", ...(token ? { Authorization: `Bearer ${token}` } : {}) },
    body: JSON.stringify({ events }),
  });
  return response.status;
}

async function send(events: WireEvent[], audience: "member" | "anonymous"): Promise<number> {
  let status: number;
  if (audience === "anonymous") status = await post("/api/v1/events/anonymous", events, null);
  else {
    // Signed out or another member signed in since the flush started: stop,
    // so one member's events never go with another's token.
    const { token, user } = useAuthStore.getState();
    if (!token || !flushMember || user?.id !== flushMember) return 0;
    status = await post("/api/v1/events", events, token);
    // An expired access token: the session's own refresh (shared with every
    // other request), then one retry.
    if (status === 401 && await useAuthStore.getState().refreshAccessToken().catch(() => false)) {
      const fresh = useAuthStore.getState();
      if (fresh.token && fresh.user?.id === flushMember) status = await post("/api/v1/events", events, fresh.token);
    }
  }
  if (!settled(status)) retry = true;
  return status;
}

/** Sends the queue now unless a failed send is still backing off. Safe to call any time; a running send is not doubled. */
export async function flushEvents(): Promise<void> {
  if (flushing || Date.now() < retryAt || !behaviorEventsStarted()) return;
  flushing = true;
  retry = false;
  flushMember = useAuthStore.getState().user?.id ?? null;
  try { await flush(storage, send, flushMember); }
  catch { retry = true; /* The queue stays; the next flush retries. */ }
  finally {
    failures = retry ? failures + 1 : 0;
    retryAt = retry ? Date.now() + Math.min(FLUSH_INTERVAL_MS * 2 ** (failures - 1), MAX_BACKOFF_MS) : 0;
    flushing = false;
  }
}

/** Queues one event. Fire and forget. */
export function trackEvent(event: BehaviorEvent, input: EventInput = {}): void {
  // Nothing is kept or sent before collection starts (the privacy policy discloses it from then).
  if (!behaviorEventsStarted()) return;
  const member = useAuthStore.getState().user?.id ?? null;
  if (!member && !ANONYMOUS.has(event)) return;
  const queued = {
    event_id: Crypto.randomUUID(),
    event_type: event,
    occurred_at: new Date().toISOString(),
    ...(input.source ? { source: input.source } : {}),
    ...(programId(input.program_id) ? { program_id: programId(input.program_id) } : {}),
    ...(input.attrs && Object.values(input.attrs).some(v => v !== undefined) ? { attrs: input.attrs } : {}),
    member,
  };
  void enqueue(storage, queued).catch(() => undefined);
}

// Searches: one event per settled search, never one per typed prefix. A
// search settles when its results have rested SEARCH_SETTLE_MS, when it is
// submitted, or when the screen is left; only the last query is sent.
const SEARCH_SETTLE_MS = 2_000;
let pendingSearch: { query: string; key: string; event: BehaviorEvent; input: EventInput } | null = null;
let searchTimer: ReturnType<typeof setTimeout> | undefined;
let submittedQuery = "";
let lastSearchKey = "";
function sendSearch(): void {
  clearTimeout(searchTimer);
  const search = pendingSearch;
  pendingSearch = null;
  if (!search || search.key === lastSearchKey) return;
  lastSearchKey = search.key;
  trackEvent(search.event, search.input);
}
/**
 * The search screen's state: `query` with its results loaded (`result`), or
 * still loading (null, which drops a pending search for another query).
 */
export function noteSearch(query: string, result: { event: "search" | "search_failed"; input: EventInput } | null): void {
  if (!result) {
    if (pendingSearch && pendingSearch.query !== query) { clearTimeout(searchTimer); pendingSearch = null; }
    return;
  }
  const key = JSON.stringify([query, result.event, result.input]);
  if (key === lastSearchKey) return;
  clearTimeout(searchTimer);
  pendingSearch = { query, key, ...result };
  if (query === submittedQuery) sendSearch();
  else searchTimer = setTimeout(sendSearch, SEARCH_SETTLE_MS);
}
/** The search was submitted: sent as soon as its results are in. */
export function submitSearch(query: string): void {
  submittedQuery = query;
  if (pendingSearch?.query === query) sendSearch();
}
/** The search screen was left: its last search is sent now. */
export function leaveSearch(): void {
  submittedQuery = "";
  sendSearch();
}

// Detail views say where the person came from. The tap that opens a detail
// screen notes its source; the screen takes it once on mount.
let pendingEntry: { source: EventSource; programId: string; at: number } | null = null;
export function noteDetailEntry(source: EventSource, programId: string): void {
  pendingEntry = { source, programId, at: Date.now() };
}
export function takeDetailEntry(programId: string): EventSource {
  const entry = pendingEntry;
  pendingEntry = null;
  return entry && entry.programId === programId && Date.now() - entry.at < 10_000 ? entry.source : "other";
}
/** The source of a tap on a list screen, from its route. */
export function sourceOfPath(pathname: string): EventSource {
  if (pathname === "/" || pathname === "/index") return "home";
  if (pathname.startsWith("/explore")) return "explore";
  if (pathname.startsWith("/manage")) return "saved";
  if (pathname.startsWith("/recommendations")) return "recommendation";
  if (pathname.startsWith("/notifications")) return "notification";
  if (pathname.startsWith("/agent") || pathname.startsWith("/assistant")) return "assistant";
  if (pathname.startsWith("/compare")) return "compare";
  return "other";
}

let started = false;
let lastOpen = 0;
function appOpen() {
  if (Date.now() - lastOpen < APP_OPEN_GAP_MS) return;
  lastOpen = Date.now();
  trackEvent("app_open");
}

/** Once, from the root layout: app_open after the session is restored and on return after 30 min, periodic sends, a send on background. */
export function startBehaviorEvents(): void {
  if (started) return;
  started = true;
  if (!useAuthStore.getState().isLoading) appOpen();
  else {
    const unsubscribe = useAuthStore.subscribe(state => { if (!state.isLoading) { unsubscribe(); appOpen(); void flushEvents(); } });
  }
  // Sign-out or account deletion: that member's unsent events leave the device.
  let member = useAuthStore.getState().user?.id ?? null;
  useAuthStore.subscribe(state => {
    const next = state.user?.id ?? null;
    if (member && next !== member) void purgeMember(storage, member).catch(() => undefined);
    member = next;
  });
  AppState.addEventListener("change", state => {
    if (state === "active") appOpen();
    else void flushEvents();
  });
  setInterval(() => { void flushEvents(); }, FLUSH_INTERVAL_MS);
  void flushEvents();
}
