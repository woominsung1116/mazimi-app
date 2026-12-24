// ---------------------------------------------------------------------------
// Push notification utilities
//
// Whether this phone can receive a push: pushReach(). The switches and the app
// start use it through lib/pushNotice.ts.
//
// Local deadline reminders:
//   scheduleLocalNotification(title, body, data, triggerDate)
// ---------------------------------------------------------------------------

import * as Notifications from "expo-notifications";
import * as Crypto from "expo-crypto";
import * as Device from "expo-device";  // bundled with expo, no extra install
import * as SecureStore from "expo-secure-store";
import { Platform } from "react-native";
import { api, ApiRequestError } from "./api";
import { useAuthStore } from "@/store/auth";

// ---------------------------------------------------------------------------
// Notification channel (Android)
// ---------------------------------------------------------------------------

const ANDROID_CHANNEL_ID = "wello-default";

async function ensureAndroidChannel(): Promise<void> {
  if (Platform.OS !== "android") return;
  await Notifications.setNotificationChannelAsync(ANDROID_CHANNEL_ID, {
    name: "마지미 알림",
    importance: Notifications.AndroidImportance.HIGH,
    vibrationPattern: [0, 250, 250, 250],
    lightColor: "#34BB84",
    enableVibrate: true,
    showBadge: true,
  });
}

// ---------------------------------------------------------------------------
// Foreground presentation behaviour
// ---------------------------------------------------------------------------

// 웹은 푸시를 쓰지 않는다
if (Platform.OS !== "web") Notifications.setNotificationHandler({
  handleNotification: async () => ({
    shouldShowAlert: true,
    shouldPlaySound: true,
    shouldSetBadge: true,
    shouldShowBanner: true,
    shouldShowList: true,
  }),
});

// ---------------------------------------------------------------------------
// Exported: requestPermissions
// ---------------------------------------------------------------------------

/**
 * Requests the OS-level push notification permission.
 * Returns true when permission is granted (or was already granted).
 * Must be called from a user-gesture context on first run.
 */
export async function requestPermissions(): Promise<boolean> {
  if (!Device.isDevice) {
    // Simulators / emulators cannot receive push notifications.
    // Return false silently so the rest of the flow is skipped.
    return false;
  }

  await ensureAndroidChannel();

  const { status: existing } = await Notifications.getPermissionsAsync();

  if (existing === "granted") return true;

  const { status } = await Notifications.requestPermissionsAsync({
    ios: {
      allowAlert: true,
      allowBadge: true,
      allowSound: true,
      allowProvisional: false,
    },
  });

  return status === "granted";
}

// ---------------------------------------------------------------------------
// Registration: which account this phone's token belongs to
// ---------------------------------------------------------------------------

/**
 * A random value that proves to the server that two requests come from this
 * phone: the next account takes the token over with it at once, and a sign-out
 * the server never saw is finished with it. Like the owners below it never
 * leaves this phone in a backup.
 */
const DEVICE_SECRET_KEY = "mazimi_push_device_secret";
/** Accounts the server may still have this phone registered for. */
const OWNERS_KEY = "mazimi_push_owners";
const THIS_DEVICE = { keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY };
/** `at`: when it was registered. `cleared`: its shown notifications were taken off the screen. `refusedAt`: when the server last turned the release down. */
interface Owner { token: string; userId: string; at: number; cleared?: boolean; refusedAt?: number }
/** The server gives a registration not renewed for this long to the next account (PUSH_TOKEN_STALE_DAYS). */
const OWNER_MS = 30 * 86_400_000;
const DAY_MS = 86_400_000;

async function deviceSecret(): Promise<string> {
  const stored = await SecureStore.getItemAsync(DEVICE_SECRET_KEY, THIS_DEVICE);
  if (stored) return stored;
  const secret = Array.from(Crypto.getRandomBytes(32), b => b.toString(16).padStart(2, "0")).join("");
  await SecureStore.setItemAsync(DEVICE_SECRET_KEY, secret, THIS_DEVICE);
  return secret;
}

async function owners(): Promise<Owner[]> {
  const raw = await SecureStore.getItemAsync(OWNERS_KEY, THIS_DEVICE);
  try { return raw ? JSON.parse(raw) as Owner[] : []; } catch { return []; }
}
const saveOwners = (list: Owner[]) => list.length
  ? SecureStore.setItemAsync(OWNERS_KEY, JSON.stringify(list), THIS_DEVICE)
  : SecureStore.deleteItemAsync(OWNERS_KEY, THIS_DEVICE);

/**
 * Ends the registrations of every account but `userId`. One that is not ended
 * stays listed: a request that failed for now (offline, too many requests, a
 * server error) is repeated the next time, one the server turned down (an older
 * server, or one that does not know this phone's secret for it) a day later.
 */
async function releaseOthers(userId: string | null): Promise<void> {
  const all = await owners();
  if (all.every(o => o.userId === userId)) return;
  // Shown for the account that left; not for whoever holds the phone now.
  if (all.some(o => o.userId !== userId && !o.cleared)) await Notifications.dismissAllNotificationsAsync().catch(() => {});
  const device_secret = await deviceSecret();
  const kept: Owner[] = [];
  for (const owner of all) {
    if (owner.userId === userId) { kept.push(owner); continue; }
    if (Date.now() - owner.at >= OWNER_MS) continue;
    if (owner.refusedAt && Date.now() - owner.refusedAt < DAY_MS) { kept.push(owner); continue; }
    try {
      const answer = await api.releasePushToken({ token: owner.token, user_id: owner.userId, device_secret });
      if (answer.released === false) kept.push({ ...owner, cleared: true, refusedAt: Date.now() });
    } catch (error) {
      const refused = error instanceof ApiRequestError && error.status >= 400 && error.status < 500 && error.status !== 429;
      kept.push({ ...owner, cleared: true, ...(refused && { refusedAt: Date.now() }) });
    }
  }
  await saveOwners(kept);
}

let currentToken: string | null = null;
/** Registrations and releases run one at a time: a late release must not end a newer registration. */
let queue: Promise<unknown> = Promise.resolve();
function inTurn<T>(job: () => Promise<T>): Promise<T> {
  const run = queue.then(job);
  queue = run.catch(() => {});
  return run;
}

/** A sign-out the server confirmed: nothing is left to release for this account. */
export function pushTokenUnregistered(token: string, userId: string): Promise<void> {
  return inTurn(async () => {
    await Notifications.dismissAllNotificationsAsync().catch(() => {});
    await saveOwners((await owners()).filter(o => o.token !== token || o.userId !== userId));
  });
}

/** Registers this phone for the signed-in account. refused: it is registered to another account and cannot prove it is the same phone. */
async function registerForPushNotifications(): Promise<"ready" | "unregistered" | "refused"> {
  const userId = useAuthStore.getState().user?.id;
  if (!userId) return "unregistered";
  try {
    const token = (await Notifications.getExpoPushTokenAsync()).data;
    currentToken = token;
    return await inTurn(async () => {
      if (useAuthStore.getState().user?.id !== userId) return "unregistered";
      // The key store can fail; the registration itself must not depend on it.
      const secret = await (async () => {
        await releaseOthers(userId);
        // Listed before the request: its answer may be lost after the server took it.
        const rest = (await owners()).filter(o => o.token !== token || o.userId !== userId);
        await saveOwners([...rest, { token, userId, at: Date.now() }]);
        return await deviceSecret();
      })().catch(() => undefined);
      await api.registerPushToken(token, Platform.OS, secret);
      // A token has one account on the server: no other is registered with it now.
      await owners().then(list => saveOwners(list.filter(o => o.token !== token || o.userId === userId))).catch(() => {});
      return "ready";
    });
  } catch (err) {
    console.warn("[notifications] Failed to register this device:", err);
    return err instanceof ApiRequestError && err.status === 409 ? "refused" : "unregistered";
  }
}

/** Without a session nobody's alerts belong on this phone: finishes a sign-out the server never saw, or a session it ended. */
export async function releasePushWhenSignedOut(): Promise<void> {
  if (Platform.OS === "web" || !Device.isDevice) return;
  await inTurn(async () => {
    const { user, isLoading, sessionError } = useAuthStore.getState();
    // A stored session that only could not be confirmed is still signed in.
    if (!user && !isLoading && !sessionError) await releaseOthers(null);
  });
}

/**
 * Whether a push reaches this phone.
 * ready: allowed, and the server has this phone for this account.
 * askable: the OS question was not answered yet. blocked: only the phone's settings can allow it.
 * unregistered: allowed, but the server did not take the registration.
 * refused: allowed, but the phone is registered to another account.
 * unsupported: web and simulators.
 */
export type PushReach = "ready" | "askable" | "blocked" | "unregistered" | "refused" | "unsupported";

/** `ask`: show the OS question if it can still be shown. Registers whenever pushes are allowed. */
export async function pushReach(ask: boolean): Promise<PushReach> {
  if (Platform.OS === "web" || !Device.isDevice) return "unsupported";
  if (ask) await requestPermissions();
  const { status, canAskAgain } = await Notifications.getPermissionsAsync();
  if (status !== "granted") return canAskAgain && !ask ? "askable" : "blocked";
  // Android below 13 allows without a question: the channel may not exist yet.
  await ensureAndroidChannel();
  return registerForPushNotifications();
}

/**
 * This device's Expo push token, so sign-out removes only this device and the
 * account's other devices stay subscribed. Waits for an in-flight
 * registration so the DELETE cannot overtake it. Null on web, simulators and
 * devices without permission: nothing was registered from them.
 * Called by lib/session.ts signOut() while the session is still valid.
 */
export async function thisDevicePushToken(): Promise<string | null> {
  if (Platform.OS === "web" || !Device.isDevice) return null;
  await queue;
  if (currentToken) return currentToken;
  const { status } = await Notifications.getPermissionsAsync();
  if (status !== "granted") return null;
  return (await Notifications.getExpoPushTokenAsync()).data;
}

// ---------------------------------------------------------------------------
// Exported: setupNotificationHandlers
// ---------------------------------------------------------------------------

/**
 * Attaches the global listener for notification taps (background / killed
 * state). A push that arrives in the foreground is only shown, by the handler
 * above; nothing of it is stored.
 *
 * Call this once in the root layout, **after** auth has been restored.
 * Returns a cleanup function — call it inside the useEffect teardown.
 *
 * @param onNotificationTap  Callback invoked with the raw notification
 *                           response when the user taps a notification.
 *                           Typically used to trigger deep-link navigation.
 */
export function setupNotificationHandlers(
  onNotificationTap: (response: Notifications.NotificationResponse) => void
): () => void {
  const responseSub = Notifications.addNotificationResponseReceivedListener(
    (response) => {
      onNotificationTap(response);
    }
  );

  // Return cleanup function for useEffect
  return () => {
    responseSub.remove();
  };
}

// ---------------------------------------------------------------------------
// Exported: scheduleLocalNotification
// ---------------------------------------------------------------------------

/** Shape of the `data` payload embedded in every notification. */
export interface NotificationPayload {
  /** "program_deadline" | "new_match" | "custom" */
  type: string;
  /** UUID of the related program, if any. */
  programId?: string;
  /** Any extra key-value pairs forwarded from the backend. */
  [key: string]: unknown;
}

/**
 * Schedules a local notification at a specific date/time.
 * Ideal for deadline reminders set by the user.
 *
 * @param title        Notification title (e.g. "마감 D-3")
 * @param body         Notification body text
 * @param data         Structured payload — at minimum supply `type`
 * @param triggerDate  When the notification should fire (defaults to 1 hour
 *                     from now when omitted)
 * @returns            The notification identifier (use to cancel later)
 */
export async function scheduleLocalNotification(
  title: string,
  body: string,
  data: NotificationPayload,
  triggerDate?: Date
): Promise<string> {
  const fireAt = triggerDate ?? new Date(Date.now() + 60 * 60 * 1000);
  // The channel must exist before a notification names it (Android 8+).
  await ensureAndroidChannel();

  const id = await Notifications.scheduleNotificationAsync({
    content: {
      title,
      body,
      data: data as Record<string, unknown>,
      sound: true,
    },
    trigger: {
      type: Notifications.SchedulableTriggerInputTypes.DATE,
      date: fireAt,
      channelId: ANDROID_CHANNEL_ID,
    },
  });

  return id;
}

/**
 * Cancels a previously scheduled local notification by its identifier.
 */
export async function cancelLocalNotification(id: string): Promise<void> {
  await Notifications.cancelScheduledNotificationAsync(id);
}
