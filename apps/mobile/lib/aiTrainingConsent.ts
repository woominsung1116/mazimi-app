// AI 비서 대화 학습 동의 (policy decision 2026-12-09 §3). The server keeps the
// account's state and decides whether to ask (`ask`: undecided, a deferral three
// months old, or a grant on an older text); the app only picks the moment.

/** The consent text this build shows (popup, settings, components/AiTrainingConsentDialog).
 * Bump with the text, together with the server's assistant_training_consent_version(). */
export const AI_TRAINING_CONSENT_VERSION = 1;

export type AiTrainingConsentStatus = "granted" | "denied" | "deferred" | "withdrawn";

export interface AiTrainingConsent {
  status: AiTrainingConsentStatus | null;
  version: number | null;
  decided_at: string | null;
  current_version: number;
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

/** The settings toggle: on grants, off withdraws. */
export function settingsDecision(on: boolean): AiTrainingConsentDecision {
  return { status: on ? "granted" : "withdrawn", version: AI_TRAINING_CONSENT_VERSION, source: "settings" };
}

/**
 * Show the popup on this assistant entry: the server asks, the conversation has not
 * started (never mid-conversation), and it was not already answered or closed on this entry.
 */
export function promptOnEntry(consent: Pick<AiTrainingConsent, "ask"> | undefined, conversationStarted: boolean, handledThisEntry: boolean): boolean {
  return !!consent?.ask && !conversationStarted && !handledThisEntry;
}
