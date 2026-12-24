/**
 * lib/pushNotice.ts — "an alert is on" versus "this phone can receive it".
 *
 * An alert is stored per account; permission and the push token belong to the
 * phone. Every switch that turns an alert on, wherever it is, calls
 * checkPushAfterTurningOn(): the moment the OS question makes sense. The app
 * start asks nothing by itself; when something is on and this phone cannot
 * receive it (a reinstall, a new phone), it says so once per account and offers
 * the way. The pop-up is drawn by components/PushRouting.tsx.
 */
import AsyncStorage from "@react-native-async-storage/async-storage";
import { Linking, Platform } from "react-native";
import { api } from "./api";
import { pushReach, type PushReach } from "./notifications";
import { whenNoPopup } from "./popups";
import { useAuthStore } from "@/store/auth";

export interface PushNotice { title: string; message: string; confirm: string; tone: "primary"; onConfirm: () => void; onCancel?: () => void }

/** Accounts told on this phone, stored when they close the pop-up; removed when this phone can receive again. */
export const TOLD_KEY = "mazimi_push_notice_told";
/** The web has no push; its one hint was shown in this browser. */
const WEB_TOLD_KEY = "mazimi_push_web_told";

interface Host { ask: (notice: PushNotice) => void; toast: (text: string) => void }
let host: Host | null = null;
let last: PushReach | null = null;
let cancelWaiting = () => {};

export function setPushNoticeHost(next: Host | null): void { host = next; }

async function reach(ask: boolean): Promise<PushReach> {
  last = await pushReach(ask);
  if (last === "ready") await AsyncStorage.removeItem(TOLD_KEY).catch(() => {});
  return last;
}

async function toldAccounts(): Promise<string[]> {
  try { return JSON.parse(await AsyncStorage.getItem(TOLD_KEY) ?? "[]") as string[]; } catch { return []; }
}
async function rememberTold(userId: string): Promise<void> {
  const told = await toldAccounts();
  if (!told.includes(userId)) await AsyncStorage.setItem(TOLD_KEY, JSON.stringify([...told, userId])).catch(() => {});
}

type Problem = Exclude<PushReach, "ready" | "unsupported">;
const NOTICES: Record<Problem, { title: string; message: string; confirm: string; act: () => void }> = {
  askable: { title: "알림 권한이 꺼져 있어요", message: "알림을 허용하면 켜 둔 알림이 이 기기로 와요.", confirm: "허용하기", act: () => void checkPushAfterTurningOn().catch(() => {}) },
  blocked: { title: "알림 권한이 꺼져 있어요", message: "기기 설정에서 마지미 알림을 허용해야 푸시 알림을 받을 수 있어요.", confirm: "설정 열기", act: () => void Linking.openSettings().catch(() => {}) },
  unregistered: { title: "이 기기를 알림에 등록하지 못했어요", message: "연결을 확인하고 다시 시도해 주세요.", confirm: "다시 시도", act: () => void checkPushAfterTurningOn().catch(() => {}) },
  refused: { title: "이 기기를 알림에 등록하지 못했어요", message: "다른 계정에 등록된 기기예요. 그 계정으로 로그인했다가 로그아웃해 주세요.", confirm: "확인", act: () => {} },
};

/** Shows the notice once no other pop-up is up, unless the account or the state changed while it waited. */
function tell(state: Problem): void {
  const userId = useAuthStore.getState().user?.id;
  if (!userId) return;
  const { act, ...notice } = NOTICES[state];
  const closed = state === "askable" || state === "blocked" ? () => rememberTold(userId) : async () => {};
  cancelWaiting();
  cancelWaiting = whenNoPopup(() => {
    if (last !== state || useAuthStore.getState().user?.id !== userId) return;
    host?.ask({ ...notice, tone: "primary", onConfirm: () => void closed().then(act), onCancel: () => void closed() });
  });
}

/** After a switch, a bell or an approved card turned an alert on. */
export async function checkPushAfterTurningOn(): Promise<void> {
  if (Platform.OS === "web") {
    if (!host || await AsyncStorage.getItem(WEB_TOLD_KEY)) return;
    await AsyncStorage.setItem(WEB_TOLD_KEY, "1").catch(() => {});
    host.toast("푸시 알림은 마지미 앱으로 와요.");
    return;
  }
  const state = await reach(true);
  if (state !== "ready" && state !== "unsupported") tell(state);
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
  if ((await toldAccounts()).includes(userId) || !(await somethingOn())) return;
  if (useAuthStore.getState().user?.id === userId) tell(state);
}

/** Back in the foreground, perhaps from the phone's settings: try again quietly. */
export async function recheckPush(): Promise<void> {
  if (last !== "ready") await reach(false);
}
