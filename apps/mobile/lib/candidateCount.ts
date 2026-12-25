import AsyncStorage from "@react-native-async-storage/async-storage";

/** 홈 "나에게 맞는 혜택 후보": per member, the last total_available and the saved profile it was counted for,
 * shown at the next launch while it is read again. */
export type StoredCount = { count: number; profileVersion: number | null };
const PREFIX = "mazimi_candidate_count_v1:";
const keyOf = (userId: string) => `${PREFIX}${userId}`;

/** null: nothing stored for this member on this device. */
export async function readCandidateCount(userId: string): Promise<StoredCount | null> {
  try {
    const raw = await AsyncStorage.getItem(keyOf(userId));
    // "475" (written before 2026-12-24, for unknown conditions) or "475@12".
    const match = /^(\d+)(?:@(\d+))?$/.exec(raw ?? "");
    return match ? { count: Number(match[1]), profileVersion: match[2] ? Number(match[2]) : null } : null;
  } catch { return null; }
}

/** The stored count while the new one is read: any before the profile is known, afterwards only that of the same saved profile. */
export function countFor(stored: StoredCount | null, profileVersion: number | null): number | null {
  return stored && (profileVersion === null || stored.profileVersion === profileVersion) ? stored.count : null;
}

export async function saveCandidateCount(userId: string, count: number, profileVersion: number | null): Promise<void> {
  try { await AsyncStorage.setItem(keyOf(userId), profileVersion === null ? String(count) : `${count}@${profileVersion}`); } catch { /* read fresh next launch */ }
}

/** Logout and account deletion: every member's count on this device. */
export async function clearCandidateCounts(): Promise<void> {
  try {
    const keys = (await AsyncStorage.getAllKeys()).filter(key => key.startsWith(PREFIX));
    if (keys.length) await AsyncStorage.multiRemove(keys);
  } catch { /* nothing more to do on this device */ }
}
