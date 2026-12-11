import AsyncStorage from "@react-native-async-storage/async-storage";

/** 홈 "나에게 맞는 혜택 후보": per member, the last total_available, shown at the next launch while it is read again. */
const PREFIX = "mazimi_candidate_count_v1:";
const keyOf = (userId: string) => `${PREFIX}${userId}`;

/** null: nothing stored for this member on this device. */
export async function readCandidateCount(userId: string): Promise<number | null> {
  try {
    const raw = await AsyncStorage.getItem(keyOf(userId));
    const count = raw === null ? NaN : Number(raw);
    return Number.isInteger(count) && count >= 0 ? count : null;
  } catch { return null; }
}

export async function saveCandidateCount(userId: string, count: number): Promise<void> {
  try { await AsyncStorage.setItem(keyOf(userId), String(count)); } catch { /* read fresh next launch */ }
}

/** Logout and account deletion: every member's count on this device. */
export async function clearCandidateCounts(): Promise<void> {
  try {
    const keys = (await AsyncStorage.getAllKeys()).filter(key => key.startsWith(PREFIX));
    if (keys.length) await AsyncStorage.multiRemove(keys);
  } catch { /* nothing more to do on this device */ }
}
