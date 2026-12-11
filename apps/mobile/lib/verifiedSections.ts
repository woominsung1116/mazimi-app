import type { RecommendationItem, RecommendationResult } from "./api";

// "조건 확인됨" / "확인 필요" (plan "verified conditions"). `verified` is the
// only field an eligibility claim may rest on, and only while the server's
// `verified_section_enabled` flag is on. With the flag off nothing changes:
// cards keep the `eligibility_status` wording and the list stays one list.

export type CardStatus = "verified" | "pass" | "unknown";

/** What a recommendation card says about eligibility. */
export function cardStatus(item: Pick<RecommendationItem, "verified" | "eligibility_status">, sectionEnabled: boolean): CardStatus {
  if (sectionEnabled) return item.verified === true ? "verified" : "unknown";
  return item.eligibility_status === "pass" ? "pass" : "unknown";
}

/** The server's card status (mazimi_core ConditionStatus, rule 2026-12-09). */
export type ConditionStatus =
  | { status: "all_met" | "partial"; met: number; total: number }
  | { status: "failed" | "none" };

/** What a card's 자격 상태 cell shows: the line, and its tone ("verified" only for 조건 확인됨). */
export interface CardEligibility {
  tone: "verified" | "met" | "open";
  label: string;
}

/** The card badge's copy table of the server's status: short enough for one line at 360dp
 * (web and server keep the longer wording). */
export function conditionStatusLabel(status: ConditionStatus): string {
  switch (status.status) {
    case "all_met": return "모두 충족";
    case "failed": return "미충족";
    case "partial": return `${status.met}/${status.total} 충족`;
    case "none": return "직접 확인";
  }
}

/** A card with no status from the server (a guest, statuses still loading). */
export const UNCHECKED_ELIGIBILITY: CardEligibility = { tone: "open", label: conditionStatusLabel({ status: "none" }) };

/** Wording of a server older than condition_status. */
const LEGACY_LABEL: Record<CardStatus, string> = { verified: "조건 확인됨", pass: "일부 맞음", unknown: "확인 필요" };

/** A card's 자격 상태 from a server status alone (the explore list's rows). */
export function statusEligibility(status: ConditionStatus | undefined): CardEligibility | undefined {
  if (!status) return undefined;
  return { tone: status.status === "all_met" ? "met" : "open", label: conditionStatusLabel(status) };
}

/** A recommendation card's 자격 상태: the server's status line; 조건 확인됨 keeps its highlight. */
export function cardEligibility(item: Pick<RecommendationItem, "verified" | "eligibility_status" | "condition_status">, sectionEnabled: boolean): CardEligibility {
  const status = cardStatus(item, sectionEnabled);
  const tone = status === "verified" ? "verified" : status === "pass" || item.condition_status?.status === "all_met" ? "met" : "open";
  return { tone, label: item.condition_status ? conditionStatusLabel(item.condition_status) : LEGACY_LABEL[status] };
}

/** A saved row's card from its status (useConditionStatuses): 조건 확인됨 keeps its highlight while the
 * server sorts those first; a hidden row shows its own failed status, never a default. */
export function savedStatusEligibility(entry: { condition_status: ConditionStatus; verified: boolean } | undefined, sectionEnabled: boolean): CardEligibility | undefined {
  if (!entry) return undefined;
  if (entry.verified && sectionEnabled) return { tone: "verified", label: conditionStatusLabel(entry.condition_status) };
  return statusEligibility(entry.condition_status);
}

export interface Sections<T> {
  verified: T[];
  needsCheck: T[];
}

/** The two sections, in server order within each; null while the flag is off. */
export function verifiedSections<T extends Pick<RecommendationItem, "verified">>(
  result: Pick<RecommendationResult, "verified_section_enabled">,
  items: T[],
): Sections<T> | null {
  if (result.verified_section_enabled !== true) return null;
  return {
    verified: items.filter(item => item.verified === true),
    needsCheck: items.filter(item => item.verified !== true),
  };
}
