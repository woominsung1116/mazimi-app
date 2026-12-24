/**
 * lib/pushNotice.ts — "an alert is on" versus "this phone can receive it".
 *
 * An alert is stored per account; permission and the push token belong to the
 * phone. Every switch that turns an alert on, wherever it is, calls
 * checkPushAfterTurningOn(): the moment the OS question makes sense. The app
 * start asks nothing by itself; when something is on and this phone cannot
 * receive it (a reinstall, a new phone), it says so once and offers the way.
 * The pop-up is drawn by components/PushRouting.tsx.
 */
import AsyncStorage from "@react-native-async-storage/async-storage";
import { Linking, Platform } from "react-native";
import { api } from "./api";
import { notify } from "./notify";
import { pushReach, type PushReach } from "./notifications";
import { useAuthStore } from "@/store/auth";

export interface PushNotice { title: string; message: string; confirm: string; tone: "primary"; onConfirm: () => void }

/** Set once the person has been told; removed when this phone can receive again. */
export const TOLD_KEY = "mazimi_push_notice_told";

let show: ((notice: PushNotice) => void) | null = null;
let last: PushReach | null = null;

export function setPushNoticeHost(host: ((notice: PushNotice) => void) | null): void { show = host; }

async function reach(ask: boolean): Promise<PushReach> {
  last = await pushReach(ask);
  if (last === "ready") await AsyncStorage.removeItem(TOLD_KEY).catch(() => {});
  return last;
}

async function tell(state: "askable" | "blocked"): Promise<void> {
  await AsyncStorage.setItem(TOLD_KEY, "1").catch(() => {});
  show?.(state === "askable"
    ? { title: "알림 권한이 꺼져 있어요", message: "알림을 허용하면 켜 둔 알림이 이 기기로 와요.", confirm: "허용하기", tone: "primary", onConfirm: () => void checkPushAfterTurningOn() }
    : { title: "알림 권한이 꺼져 있어요", message: "기기 설정에서 마지미 알림을 허용해야 푸시 알림을 받을 수 있어요.", confirm: "설정 열기", tone: "primary", onConfirm: () => void Linking.openSettings().catch(() => {}) });
}

/** After a switch, a bell or an approved card turned an alert on. */
export async function checkPushAfterTurningOn(): Promise<void> {
  if (Platform.OS === "web") { notify("푸시 알림은 마지미 앱으로 와요."); return; }
  const state = await reach(true);
  if (state === "blocked") await tell(state);
  else if (state === "unregistered") {
    show?.({ title: "이 기기를 알림에 등록하지 못했어요", message: "연결을 확인하고 다시 시도해 주세요.", confirm: "다시 시도", tone: "primary", onConfirm: () => void checkPushAfterTurningOn() });
  }
}

/** Whether the server would push anything to this account. */
async function somethingOn(): Promise<boolean> {
  const preferences = await api.getNotificationPreferences();
  if (!preferences.channels.push) return false;
  if (preferences.deadline && preferences.alerts_on) return true;
  const proactive = await api.getAgentProactive();
  return proactive.available === true && Object.values(proactive.settings).some(Boolean);
}

/** On app start and login: registers a phone that may receive, and tells one that may not, once. */
export async function checkPushAtStart(userId: string): Promise<void> {
  const state = await reach(false);
  if (state !== "askable" && state !== "blocked") return;
  if (await AsyncStorage.getItem(TOLD_KEY) || !(await somethingOn())) return;
  if (useAuthStore.getState().user?.id === userId) await tell(state);
}

/** Back in the foreground, perhaps from the phone's settings: try again quietly. */
export async function recheckPush(): Promise<void> {
  if (last !== "ready") await reach(false);
}
