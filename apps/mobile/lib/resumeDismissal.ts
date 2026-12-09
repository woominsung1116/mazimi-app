import AsyncStorage from "@react-native-async-storage/async-storage";

/** 이어 신청 팝업의 "다시 보지 않기": per member, the programme ids not to suggest again on this device. */
const keyOf = (userId: string) => `mazimi_resume_dismissed_v1:${userId}`;

export async function readResumeDismissed(userId: string): Promise<string[]> {
  try {
    const value = JSON.parse((await AsyncStorage.getItem(keyOf(userId))) ?? "[]");
    return Array.isArray(value) ? value.filter((id): id is string => typeof id === "string") : [];
  } catch { return []; }
}

export async function dismissResume(userId: string, programId: string): Promise<void> {
  try {
    const ids = await readResumeDismissed(userId);
    if (!ids.includes(programId)) await AsyncStorage.setItem(keyOf(userId), JSON.stringify([...ids, programId]));
  } catch { /* shown again next launch */ }
}
