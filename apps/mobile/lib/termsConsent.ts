// 필수 약관 동의(만 14세 이상, 이용약관, 개인정보 처리 안내)는 계정마다 서버에 남긴다
// (GET/PUT /api/v1/my/terms-consent). 소셜 로그인 뒤 서버에 현재 버전의 동의가 없으면
// 동의 화면(app/consent.tsx)을 보이고, 동의하기 전에는 앱 안으로 들이지 않는다(app/_layout.tsx).
import type { Href } from "expo-router";
import { API_BASE_URL } from "./apiBaseUrl";
import { api, ApiRequestError } from "./api";
import { takeFirstSignup } from "./firstSignup";
import { signOut } from "./session";
import { PRIVACY_VERSION, TERMS_VERSION, useConsentStore, type TermsConsentCheck } from "@/store/consent";

export const TERMS_CONSENT_PATH = "/api/v1/my/terms-consent";
const TIMEOUT_MS = 15_000;

export interface TermsConsent {
  required: boolean;
  terms_version: string;
  privacy_version: string;
  agreed_at: string | null;
}

/** The answer of GET or PUT: 404 is a server without this API; anything unreadable is a failure. */
export function checkOf(status: number, body: unknown): TermsConsentCheck {
  if (status === 404) return "unsupported";
  if (status < 200 || status >= 300) return "failed";
  const required = (body as { required?: unknown } | null)?.required;
  return required === false ? "agreed" : required === true ? "required" : "failed";
}

/** Asks the server for `token`'s account, also with a token not stored yet (right after login). Never throws. */
export async function readTermsConsent(token: string): Promise<TermsConsentCheck> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), TIMEOUT_MS);
  try {
    const response = await fetch(`${API_BASE_URL}${TERMS_CONSENT_PATH}`, { headers: { Authorization: `Bearer ${token}` }, signal: controller.signal });
    let body: unknown = null;
    try { body = await response.json(); } catch { /* a gateway page is a failure */ }
    return checkOf(response.status, body);
  } catch { return "failed"; }
  finally { clearTimeout(timer); }
}

export type ConsentGate = "pass" | "consent" | "wait";

/**
 * Whether a signed-in account may use the app.
 * agreed: pass. required: the consent screen. unsupported (an older server): the device record, as before.
 * failed: an agreement the server confirmed on this device passes; otherwise the consent screen, whose
 * 동의하고 시작하기 asks again. Not asked yet: a confirmed agreement passes, anything else waits for the answer.
 */
export function consentGate({ check, confirmed, deviceAgreed }: { check?: TermsConsentCheck; confirmed: boolean; deviceAgreed: boolean }): ConsentGate {
  if (check === "agreed") return "pass";
  if (check === "required") return "consent";
  if (check === "unsupported") return deviceAgreed ? "pass" : "consent";
  if (check === "failed") return confirmed ? "pass" : "consent";
  return confirmed ? "pass" : "wait";
}

/**
 * 동의하고 시작하기: records the current versions for the signed-in account. An older server without the
 * API (404) gets the device record, as before. False when it could not be saved.
 */
export async function agreeTermsConsent(userId: string): Promise<boolean> {
  const store = useConsentStore.getState();
  try {
    const saved = await api.saveTermsConsent({ terms_version: TERMS_VERSION, privacy_version: PRIVACY_VERSION, over_14: true });
    if (saved.required !== false) return false;
    await store.setAccountCheck(userId, "agreed");
    return true;
  } catch (error) {
    if (!(error instanceof ApiRequestError) || error.status !== 404) return false;
    await store.agreeRequired();
    await store.setAccountCheck(userId, "unsupported");
    return true;
  }
}

/**
 * 동의하지 않고 로그아웃 (and Android back) on the consent screen. A new account (login answered `is_new`,
 * lib/firstSignup.ts) never agreed, so 회원 탈퇴's API deletes it before the sign-out; a member only signs out.
 * A failed or slow deletion still signs out: the worker deletes an account that never agreed 7 days after
 * sign-up (crates/worker/src/privacy_retention.rs).
 */
export async function leaveWithoutConsent(): Promise<void> {
  if (takeFirstSignup()) {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<void>(resolve => { timer = setTimeout(resolve, TIMEOUT_MS); });
    await Promise.race([api.deleteAccount().catch(() => {}), timeout]);
    clearTimeout(timer);
  }
  await signOut();
}

// Where the login was going when the consent screen came first. In memory: after a relaunch the
// consent screen sends a new account to onboarding and a member home.
let afterConsent: Href | null = null;
export function rememberAfterConsent(href: Href | null): void { afterConsent = href; }
export function takeAfterConsent(): Href | null {
  const href = afterConsent;
  afterConsent = null;
  return href;
}
