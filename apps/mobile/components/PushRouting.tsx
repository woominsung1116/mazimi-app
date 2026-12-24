import { useEffect } from "react";
import { AppState, Platform } from "react-native";
import { useRouter } from "expo-router";
import * as Notifications from "expo-notifications";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useConfirmDialog } from "@/components/ConfirmDialog";
import UndoToast, { useUndoToast } from "@/components/UndoToast";
import { releasePushWhenSignedOut, setupNotificationHandlers } from "@/lib/notifications";
import { checkPushAtStart, recheckPush, setPushNoticeHost } from "@/lib/pushNotice";
import { pushTarget, uuidOf } from "@/lib/pushTarget";
import { useAuthStore } from "@/store/auth";
import { VAULT_REMINDER_TYPE } from "@/lib/vaultDates";
import { replanReminders, syncVaultReminders } from "@/lib/vaultReminders";
import { writeListeners, type WriteKind } from "@/lib/writeEffects";
import { noteDetailEntry, trackEvent } from "@/lib/analytics";
import { token } from "@/lib/eventQueue";

/** Writes that change which saved programmes need a 서류 준비 reminder. */
const REMINDER_WRITES: readonly WriteKind[] = ["bookmark", "set_alert", "record_application_status"];

/** 푸시 알림을 누르면 해당 화면으로 보내고, 로그인한 기기는 알림 받을 곳으로 다시 등록한다. 받을 수 없으면 그 안내를 띄운다 */
export default function PushRouting() {
  const router = useRouter();
  const userId = useAuthStore(s => s.user?.id);
  const signedOut = useAuthStore(s => !s.user && !s.isLoading && !s.sessionError);
  const { ask, dialog } = useConfirmDialog();
  const { toast, show, hide } = useUndoToast();
  const insets = useSafeAreaInsets();
  useEffect(() => { setPushNoticeHost({ ask, toast: text => show({ text }) }); return () => setPushNoticeHost(null); }, [ask, show]);
  useEffect(() => { if (userId) void checkPushAtStart(userId).catch(() => {}); }, [userId]);
  useEffect(() => { if (signedOut) void releasePushWhenSignedOut().catch(() => {}); }, [signedOut]);
  useEffect(() => {
    const sub = AppState.addEventListener("change", state => {
      if (state !== "active") return;
      if (!userId) { void releasePushWhenSignedOut().catch(() => {}); return; }
      void recheckPush().catch(() => {});
      void syncVaultReminders(userId).catch(() => {});
    });
    const replan = (write: WriteKind, programId: string | null) => { if (userId && REMINDER_WRITES.includes(write)) replanReminders(userId, programId); };
    writeListeners.add(replan);
    return () => { sub.remove(); writeListeners.delete(replan); };
  }, [userId]);
  // 보관함 유효기간 알림은 로그인한 계정 것만 남긴다 (로그아웃하면 모두 취소)
  useEffect(() => { void syncVaultReminders(userId ?? null).catch(() => {}); }, [userId]);
  useEffect(() => {
    if (Platform.OS === "web") return;
    // 같은 알림이 리스너와 마지막 응답 양쪽으로 들어와도 한 번만 연다
    const handled = new Set<string>();
    const open = (response: Notifications.NotificationResponse) => {
      const key = response.notification.request.identifier;
      if (handled.has(key)) return;
      handled.add(key);
      void Notifications.clearLastNotificationResponseAsync().catch(() => {});
      const data = response.notification.request.content.data;
      const program = uuidOf(data?.programId);
      trackEvent("notification_open", { source: "notification", program_id: program, attrs: { kind: token(typeof data?.type === "string" ? data.type : null) } });
      // 보관함 유효기간 알림 (lib/vaultReminders.ts)
      if (data?.type === VAULT_REMINDER_TYPE) { router.push("/vault"); return; }
      if (program) noteDetailEntry("notification", program);
      const target = pushTarget(data);
      if (target) router.push(target as never);
    };
    // 앱이 꺼진 상태에서 알림을 눌러 켠 경우
    void Notifications.getLastNotificationResponseAsync().then(response => { if (response) open(response); }).catch(() => {});
    return setupNotificationHandlers(open);
  }, []);
  // Above the screen, and above the toast of the programme page that says the alert is on.
  return <>{dialog}<UndoToast toast={toast} onHide={hide} style={{ bottom: insets.bottom + 160, zIndex: 100 }} /></>;
}
