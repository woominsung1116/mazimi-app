// AI 비서 대화 학습 동의 (policy decision 2026-12-09 §3). The server keeps the
// account's state and decides whether to ask (`ask`: undecided, a deferral three
// months old, or a grant on an older text); the app only picks the moment.

/** The consent text this build shows (popup, settings, components/AiTrainingConsentDialog).
 * Bump with the text, together with the server's assistant_training_consent_version(). */
export const AI_TRAINING_CONSENT_VERSION = 1;

/** The setting screen (app/ai-training-settings.tsx), and the one way every text names where it is
 * (마지미 UI 검토안 18: 마이페이지 > 계정 관리). */
export const AI_TRAINING_SETTING = "AI 비서 학습 데이터 활용";
export const AI_TRAINING_SETTING_PLACE = `마이페이지 > 계정 관리의 ${AI_TRAINING_SETTING}`;

/** Where the training files are and when a member's lines or an expired file leave them: only what
 * scripts/agent-usage-export.sh guarantees (train-prep prunes before every use; nothing else is promised). */
export const TRAINING_FILE_PLACE = "학습에 쓰는 운영자 기기의 정해진 작업 폴더";
export const TRAINING_FILE_REMOVAL = "다음 학습에 쓰기 전에";

export type AiTrainingConsentStatus = "granted" | "denied" | "deferred" | "withdrawn";

export interface AiTrainingConsent {
  status: AiTrainingConsentStatus | null;
  version: number | null;
  decided_at: string | null;
  current_version: number;
  /** The settings toggle can be used: the policy that discloses the training is in effect.
   * Before it the server neither asks nor records a choice. */
  available: boolean;
  /** New conversations are used for training (the settings toggle). */
  training: boolean;
  /** Ask on this assistant entry. */
  ask: boolean;
}

export interface AiTrainingConsentDecision { status: AiTrainingConsentStatus; version: number; source: "popup" | "settings" }

/** 허용하기, 나중에 결정하기, 허용하지 않기, or closing the popup (= 나중에 결정하기). */
export type PopupChoice = "allow" | "later" | "deny" | "close";

const POPUP_STATUS: Record<PopupChoice, AiTrainingConsentStatus> = { allow: "granted", later: "deferred", close: "deferred", deny: "denied" };

export function popupDecision(choice: PopupChoice): AiTrainingConsentDecision {
  return { status: POPUP_STATUS[choice], version: AI_TRAINING_CONSENT_VERSION, source: "popup" };
}

/** A choice on the settings screen: 허용하기 grants; 허용하지 않기 withdraws a grant and denies anything
 * else (the server takes `withdrawn` only over a grant). `current` defaults to a grant (a toggle that is on). */
export function settingsDecision(allow: boolean, current: AiTrainingConsentStatus | null = "granted"): AiTrainingConsentDecision {
  return { status: allow ? "granted" : current === "granted" ? "withdrawn" : "denied", version: AI_TRAINING_CONSENT_VERSION, source: "settings" };
}

/** 현재 상태 on the settings screen. */
export function settingsStatusLabel(status: AiTrainingConsentStatus | null | undefined): string {
  return status === "granted" ? "허용" : status === "denied" || status === "withdrawn" ? "허용 안 함" : "미결정";
}

/**
 * Show the popup on this assistant entry: the server asks, the conversation has not
 * started (never mid-conversation), and it was not already answered or closed on this entry.
 */
export function promptOnEntry(consent: Pick<AiTrainingConsent, "ask"> | undefined, conversationStarted: boolean, handledThisEntry: boolean): boolean {
  return !!consent?.ask && !conversationStarted && !handledThisEntry;
}
