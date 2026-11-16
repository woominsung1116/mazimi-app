/**
 * lib/vaultReminders.ts — 보관함 알림을 이 기기에 예약한다: 서류 유효기간 알림과,
 * 마감 알림을 켠 관심 혜택의 서류 준비 알림.
 *
 * Local notifications only; the vault is matched on this device and never sent
 * anywhere. Every sync cancels all of these reminders on the device (any
 * account), then reads the signed-in account's list and schedules its reminders
 * again. It runs when the signed-in account changes (login, logout, app start:
 * components/PushRouting.tsx), when the vault screen shows a list, and on
 * account deletion. Syncs run one at a time.
 */
import * as Notifications from "expo-notifications";
import { Platform } from "react-native";
import { api, displayTitle } from "./api";
import { scheduleLocalNotification } from "./notifications";
import { deadlineCandidates, DEADLINE_DOCS_TYPE, planDeadlineDocsReminders, type DeadlineProgram } from "./deadlineDocs";
import { planVaultReminders, VAULT_REMINDER_TYPE } from "./vaultDates";
import { loadVaultDocuments, missingVaultFiles } from "./vault";
import { useAuthStore } from "@/store/auth";

let chain: Promise<unknown> = Promise.resolve();

async function cancelAll(): Promise<void> {
  const scheduled = await Notifications.getAllScheduledNotificationsAsync();
  await Promise.all(scheduled
    .filter(n => n.content.data?.type === VAULT_REMINDER_TYPE || n.content.data?.type === DEADLINE_DOCS_TYPE)
    .map(n => Notifications.cancelScheduledNotificationAsync(n.identifier)));
}

/** Saved programmes, their alert choice and documents change slowly: read them at most every 6 hours. */
export const deadlineCache = { ms: 6 * 3600_000, entry: null as { userId: string; at: number; programs: DeadlineProgram[] } | null };

/**
 * Saved, open programmes due within the horizon whose deadline alert the user
 * turned on (and the 마감 알림 setting is on), with their required documents.
 * Only public programme data is read; nothing about the vault is sent.
 */
async function deadlinePrograms(userId: string): Promise<DeadlineProgram[]> {
  const cached = deadlineCache.entry;
  if (cached && cached.userId === userId && Date.now() - cached.at < deadlineCache.ms) return cached.programs;
  const programs: DeadlineProgram[] = [];
  const prefs = await api.getNotificationPreferences();
  if (prefs.deadline) {
    const saved = (await api.getSaved()).items.filter(p => p.available);
    for (const p of deadlineCandidates(saved.map(s => ({ ...s, deadline: s.effective_deadline })))) {
      if (!(await api.getAlertPreference(p.id)).enabled) continue;
      const detail = await api.getProgram(p.id);
      const documents = (detail.required_documents ?? []).map(d => ({ name: d.document_name, detail: d.description, required: d.is_required }));
      if (documents.length) programs.push({ id: p.id, title: displayTitle(p), deadline: p.deadline, documents });
    }
  }
  deadlineCache.entry = { userId, at: Date.now(), programs };
  return programs;
}

/** `userId` null: only cancel (signed out, account deleted). Schedules only when notifications are already allowed. */
export function syncVaultReminders(userId: string | null): Promise<void> {
  if (Platform.OS === "web") return Promise.resolve();
  const run = chain.then(async () => {
    await cancelAll();
    if (!userId) { deadlineCache.entry = null; return; }
    const { status } = await Notifications.getPermissionsAsync();
    if (status !== "granted") return;
    // Read here, in turn, so a sync never schedules from a list that a later change replaced.
    const listed = await loadVaultDocuments(userId);
    for (const r of planVaultReminders(listed)) {
      await scheduleLocalNotification(r.title, r.body, { type: VAULT_REMINDER_TYPE, documentId: r.documentId }, r.fireAt);
    }
    // 서류 준비 알림: a failed read leaves only these out; the next sync tries again.
    let programs: DeadlineProgram[];
    try { programs = await deadlinePrograms(userId); } catch { return; }
    if (useAuthStore.getState().user?.id !== userId) return;
    // A copy whose file is not on this device is not a document in hand.
    const missing = await missingVaultFiles(userId, listed);
    const vault = listed.map(d => missing.has(d.id) ? { ...d, fileUri: null } : d);
    for (const r of planDeadlineDocsReminders(programs, vault)) {
      await scheduleLocalNotification(r.title, r.body, { type: DEADLINE_DOCS_TYPE, programId: r.programId }, r.fireAt);
    }
  });
  chain = run.catch(() => {});
  return run;
}
