/**
 * lib/deadlineDocs.ts — 관심 혜택 마감 전 서류 준비 알림의 일정.
 *
 * Pure logic (no React Native imports) so node tests run it directly. For each
 * saved programme whose deadline alert the user turned on, the programme's
 * required documents are matched against the vault ON THIS DEVICE by the app's
 * one matcher (documentReadiness). A reminder is planned only when a document
 * the matcher knows is missing from the vault or past its issue window. At most
 * one reminder per Korean day, at 09:00 KST, like the server's proactive alerts.
 */
import { documentReadiness } from "./documentReadiness";
import type { StoredDocument } from "./vault";

export const DEADLINE_DOCS_TYPE = "vault_deadline_docs";
/** Days before the deadline that get a reminder. */
export const DEADLINE_DOCS_DAYS = [7, 3] as const;
/** Programmes looked at: the nearest deadlines within this many days. */
export const DEADLINE_DOCS_HORIZON_DAYS = 30;
export const MAX_DEADLINE_DOCS_PROGRAMS = 10;

const KST_MS = 9 * 3600_000;
const DAY_MS = 86_400_000;
const kstDay = (t: number) => Math.floor((t + KST_MS) / DAY_MS);

export interface DeadlineProgram {
  id: string;
  title: string;
  /** ISO deadline (effective_deadline). */
  deadline: string;
  documents: { name: string; detail?: string | null; required?: boolean | null }[];
}

export interface DeadlineDocsReminder { programId: string; fireAt: Date; title: string; body: string }

/** Required documents the matcher knows that are not ready in the vault. */
export function documentsToPrepare(program: DeadlineProgram, vault: StoredDocument[], now: Date = new Date()): number {
  const docs = program.documents.filter(d => d.required !== false && d.name.trim());
  const rows = documentReadiness(docs.map((d, i) => ({ id: `d${i}`, title: d.name, detail: d.detail ?? null, kind: "document" })), vault, now);
  return rows.filter(r => r.type !== null && (r.status === "missing" || r.status === "stale")).length;
}

/** The programmes worth fetching documents for: deadline still ahead and within the horizon, nearest first. */
export function deadlineCandidates<T extends { deadline: string | null }>(programs: T[], now: Date = new Date()): (T & { deadline: string })[] {
  const today = kstDay(now.getTime());
  return programs
    .filter((p): p is T & { deadline: string } => !!p.deadline && Number.isFinite(Date.parse(p.deadline)))
    .filter(p => { const d = kstDay(Date.parse(p.deadline)) - today; return d >= 0 && d <= DEADLINE_DOCS_HORIZON_DAYS; })
    .sort((a, b) => Date.parse(a.deadline) - Date.parse(b.deadline))
    .slice(0, MAX_DEADLINE_DOCS_PROGRAMS);
}

/** The reminders, at most one per Korean day; future fire times only. */
export function planDeadlineDocsReminders(programs: DeadlineProgram[], vault: StoredDocument[], now: Date = new Date()): DeadlineDocsReminder[] {
  const byDay = new Map<number, { programId: string; title: string; count: number; before: number }[]>();
  for (const program of programs) {
    const deadline = Date.parse(program.deadline);
    if (!Number.isFinite(deadline)) continue;
    const count = documentsToPrepare(program, vault, now);
    if (!count) continue;
    for (const before of DEADLINE_DOCS_DAYS) {
      const day = kstDay(deadline) - before;
      const fireAt = day * DAY_MS - KST_MS + 9 * 3600_000;
      if (fireAt <= now.getTime()) continue;
      byDay.set(day, [...(byDay.get(day) ?? []), { programId: program.id, title: program.title, count, before }]);
    }
  }
  return [...byDay.entries()].sort(([a], [b]) => a - b).map(([day, items]): DeadlineDocsReminder => {
    const fireAt = new Date(day * DAY_MS - KST_MS + 9 * 3600_000);
    const [first] = items.sort((a, b) => a.before - b.before);
    return items.length === 1
      ? { programId: first.programId, fireAt, title: `서류 준비 D-${first.before}`, body: `${first.title} 마감이 ${first.before}일 남았어요. 아직 준비하지 않은 서류가 ${first.count}개 있어요.` }
      : { programId: first.programId, fireAt, title: "서류 준비", body: `관심 혜택 ${items.length}개의 마감이 다가와요. 아직 준비하지 않은 서류를 확인해 주세요.` };
  });
}
