/**
 * lib/vaultReminders.ts — 보관함 유효기간 알림을 이 기기에 예약한다.
 *
 * Local notifications only: nothing is sent to the server. Every sync cancels
 * all vault reminders on the device (any account), then reads the signed-in
 * account's list and schedules its reminders again. It runs when the signed-in
 * account changes (login, logout, app start: components/PushRouting.tsx), when
 * the vault screen shows a list, and on account deletion. Syncs run one at a time.
 */
import * as Notifications from "expo-notifications";
import { Platform } from "react-native";
import { scheduleLocalNotification } from "./notifications";
import { planVaultReminders, VAULT_REMINDER_TYPE } from "./vaultDates";
import { loadVaultDocuments } from "./vault";

let chain: Promise<unknown> = Promise.resolve();

async function cancelAll(): Promise<void> {
  const scheduled = await Notifications.getAllScheduledNotificationsAsync();
  await Promise.all(scheduled
    .filter(n => n.content.data?.type === VAULT_REMINDER_TYPE)
    .map(n => Notifications.cancelScheduledNotificationAsync(n.identifier)));
}

/** `userId` null: only cancel (signed out, account deleted). Schedules only when notifications are already allowed. */
export function syncVaultReminders(userId: string | null): Promise<void> {
  if (Platform.OS === "web") return Promise.resolve();
  const run = chain.then(async () => {
    await cancelAll();
    if (!userId) return;
    const { status } = await Notifications.getPermissionsAsync();
    if (status !== "granted") return;
    // Read here, in turn, so a sync never schedules from a list that a later change replaced.
    for (const r of planVaultReminders(await loadVaultDocuments(userId))) {
      await scheduleLocalNotification(r.title, r.body, { type: VAULT_REMINDER_TYPE, documentId: r.documentId }, r.fireAt);
    }
  });
  chain = run.catch(() => {});
  return run;
}
