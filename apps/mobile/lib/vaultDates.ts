/**
 * lib/vaultDates.ts — 서류 보관함의 발급일·유효기간과 유효기간 알림 일정.
 *
 * Pure logic (no React Native imports) so node tests run it directly. Dates
 * are Korean calendar days: 발급일 is stored as 00:00 KST of that day and
 * 유효기간 as the last moment (23:59:59.999 KST) of its day, so a document is
 * valid through the day the user picked.
 */
import { daysInMonth, formatBirthDate, kstToday, parseBirthDate, type YearMonthDay } from "./birthDate";
import type { DocumentType, StoredDocument } from "./vault";

const KST_MS = 9 * 3600_000;
const DAY_MS = 86_400_000;
/** Earliest 발급일 the sheet offers. */
export const VAULT_MIN_YEAR = 2000;
/** 유효기간 can be set this many years ahead. */
export const VAULT_EXPIRY_YEARS_AHEAD = 10;

export const parseVaultDate = parseBirthDate;
export const formatVaultDate = formatBirthDate;

/** Today's Korean date as "YYYY-MM-DD". */
export function todayVaultDate(now: Date = new Date()): string {
  return formatBirthDate(kstToday(now));
}

const kstStart = ({ year, month, day }: YearMonthDay) => Date.UTC(year, month - 1, day) - KST_MS;

/** "YYYY-MM-DD" → ISO of 00:00 KST that day (발급일). */
export function issuedAtIso(date: string): string {
  const d = parseBirthDate(date);
  if (!d) throw new Error("Invalid date");
  return new Date(kstStart(d)).toISOString();
}

/** "YYYY-MM-DD" → ISO of the last moment of that KST day (유효기간). */
export function expiresAtIso(date: string): string {
  const d = parseBirthDate(date);
  if (!d) throw new Error("Invalid date");
  return new Date(kstStart(d) + DAY_MS - 1).toISOString();
}

/** A stored ISO date → its Korean calendar day "YYYY-MM-DD", or "" when unreadable. */
export function vaultDateOf(iso: string | null | undefined): string {
  const t = iso ? Date.parse(iso) : NaN;
  return Number.isFinite(t) ? formatBirthDate(kstToday(new Date(t))) : "";
}

/** The card's "2026.11.16". */
export function displayVaultDate(iso: string | null | undefined): string {
  return vaultDateOf(iso).replace(/-/g, ".");
}

/** A date picker value with only some of 연·월·일 chosen. */
export const INCOMPLETE_DATE = "incomplete";

export type VaultDateProblem = "issued_missing" | "issued_future" | "issued_too_old" | "expires_incomplete" | "expires_before_issued" | "expires_too_far";

export const VAULT_DATE_MESSAGES: Record<VaultDateProblem, string> = {
  issued_missing: "발급일의 연, 월, 일을 모두 골라 주세요.",
  expires_incomplete: "유효기간의 연, 월, 일을 모두 고르거나 지워 주세요.",
  issued_future: "발급일이 오늘보다 늦어요.",
  issued_too_old: `발급일은 ${VAULT_MIN_YEAR}년 이후로 골라 주세요.`,
  expires_before_issued: "유효기간이 발급일보다 빨라요.",
  expires_too_far: `유효기간은 ${VAULT_EXPIRY_YEARS_AHEAD}년 안으로 골라 주세요.`,
};

/** What is wrong with the sheet's two dates. `expires` "" means no 유효기간; INCOMPLETE_DATE (or any non-date) is a half-picked one. */
export function vaultDateProblem(issued: string, expires: string, now: Date = new Date()): VaultDateProblem | null {
  const i = parseBirthDate(issued);
  if (!i) return "issued_missing";
  const today = todayVaultDate(now);
  if (issued > today) return "issued_future";
  if (i.year < VAULT_MIN_YEAR) return "issued_too_old";
  if (!expires) return null;
  const e = parseBirthDate(expires);
  if (!e) return "expires_incomplete";
  if (expires < issued) return "expires_before_issued";
  if (e.year > kstToday(now).year + VAULT_EXPIRY_YEARS_AHEAD) return "expires_too_far";
  return null;
}

/** Whole days from today (KST) to the 유효기간 day; negative once it has passed. */
export function daysUntilExpiry(expiresAt: string, now: Date = new Date()): number | null {
  const date = vaultDateOf(expiresAt);
  const d = parseBirthDate(date);
  if (!d) return null;
  return Math.round((kstStart(d) - kstStart(kstToday(now))) / DAY_MS);
}

// ---------------------------------------------------------------------------
// 유효기간 알림
// ---------------------------------------------------------------------------

export const VAULT_REMINDER_TYPE = "vault_expiry";
/** Days before the 유효기간 day that get a reminder (0 = the day itself). */
export const VAULT_REMINDER_DAYS = [7, 0] as const;
/** Reminders fire at 09:00 KST. */
const REMINDER_HOUR_KST = 9;
/** iOS keeps at most 64 pending local notifications for the whole app. */
export const MAX_VAULT_REMINDERS = 20;

export interface VaultReminder { documentId: string; fireAt: Date; title: string; body: string }

/** What a reminder calls each type. Types that reveal health or disability are not named. */
export const REMINDER_TYPE_LABELS: Record<DocumentType, string> = {
  resident_register: "주민등록등본", income_proof: "소득증명원", enrollment_cert: "재학증명서", leave_cert: "휴학증명서",
  graduation_cert: "졸업증명서", health_insurance: "서류", family_relation: "가족관계증명서", bank_statement: "통장사본",
  disability_cert: "서류", other: "서류",
};

/**
 * The reminders for every entry with a 유효기간 still ahead. The text names at
 * most the document type (never the name the user typed), since it shows on
 * the lock screen. Only fire times after `now`, the nearest first, at most MAX_VAULT_REMINDERS.
 */
export function planVaultReminders(docs: StoredDocument[], typeLabel: (type: DocumentType) => string = type => REMINDER_TYPE_LABELS[type] ?? "서류", now: Date = new Date()): VaultReminder[] {
  const reminders: VaultReminder[] = [];
  for (const doc of docs) {
    const d = parseBirthDate(vaultDateOf(doc.expiresAt));
    // Already expired (an official form a newer version replaced is marked expired at that moment).
    if (!d || Date.parse(doc.expiresAt!) <= now.getTime()) continue;
    for (const before of VAULT_REMINDER_DAYS) {
      const fireAt = new Date(kstStart(d) - before * DAY_MS + REMINDER_HOUR_KST * 3600_000);
      if (fireAt.getTime() <= now.getTime()) continue;
      const label = typeLabel(doc.type);
      reminders.push(before === 0
        ? { documentId: doc.id, fireAt, title: "서류 유효기간 마지막 날", body: `보관함의 ${label} 유효기간이 오늘까지예요.` }
        : { documentId: doc.id, fireAt, title: `서류 유효기간 D-${before}`, body: `보관함의 ${label} 유효기간이 ${before}일 남았어요.` });
    }
  }
  return reminders.sort((a, b) => a.fireAt.getTime() - b.fireAt.getTime()).slice(0, MAX_VAULT_REMINDERS);
}

/** Year options for a date dropdown, newest first. */
export function yearRange(from: number, to: number): number[] {
  return Array.from({ length: Math.max(0, to - from + 1) }, (_, i) => to - i);
}

export { daysInMonth };
