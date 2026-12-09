import { useEffect } from "react";
import { Platform } from "react-native";
import { useRouter } from "expo-router";
import * as Notifications from "expo-notifications";
import { setupNotificationHandlers, syncPushIfGranted } from "@/lib/notifications";
import { useAuthStore } from "@/store/auth";
import { VAULT_REMINDER_TYPE } from "@/lib/vaultDates";
import { syncVaultReminders } from "@/lib/vaultReminders";
import { noteDetailEntry, trackEvent } from "@/lib/analytics";
import { token } from "@/lib/eventQueue";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** 푸시 알림을 누르면 해당 혜택 상세로 보내고, 로그인한 기기는 알림 받을 곳으로 다시 등록한다 */
export default function PushRouting() {
  const router = useRouter();
  const userId = useAuthStore(s => s.user?.id);
  useEffect(() => { if (userId) void syncPushIfGranted(); }, [userId]);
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
      const id = data?.programId;
      const program = typeof id === "string" && UUID.test(id) ? id : null;
      trackEvent("notification_open", { source: "notification", program_id: program, attrs: { kind: token(typeof data?.type === "string" ? data.type : null) } });
      // 보관함 유효기간 알림 (lib/vaultReminders.ts)
      if (data?.type === VAULT_REMINDER_TYPE) { router.push("/vault"); return; }
      if (program) { noteDetailEntry("notification", program); router.push(`/programs/${program}`); }
    };
    // 앱이 꺼진 상태에서 알림을 눌러 켠 경우
    void Notifications.getLastNotificationResponseAsync().then(response => { if (response) open(response); }).catch(() => {});
    return setupNotificationHandlers(open);
  }, []);
  return null;
}
