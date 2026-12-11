/**
 * store/consent.ts — 법적 동의 상태 관리
 *
 * 두 종류의 동의를 분리 관리한다 (개인정보보호법 23조 "끼워팔기 금지" 대응):
 *
 *  1. 필수 동의 — 만 14세 확인, 이용약관, 개인정보 처리 안내. 계정마다 서버에 남긴다
 *                   (GET/PUT /api/v1/my/terms-consent, lib/termsConsent.ts). 소셜 로그인 뒤
 *                   서버에 현재 버전의 동의가 없으면 app/_layout.tsx가 그 계정을 동의 화면
 *                   (app/consent.tsx) 밖으로 내보내지 않는다. 이 저장소에는 이번 실행에서
 *                   서버가 답한 결과(accountCheck)와, 이 기기에서 서버가 동의를 확인한 마지막
 *                   계정(account)을 둔다. 기기 기록(required)은 이 API가 없는 예전 서버에서만 쓴다.
 *  2. healthInsurance — 서류보관함에서 건강보험 자격득실확인서를 업로드하려 할 때만
 *                   요구되는 민감정보 별도 선택동의. 거부해도 다른 서류 보관 기능은
 *                   정상 동작해야 하므로 필수 동의와 완전히 독립적으로 저장한다.
 *
 * 버전 관리: 각 동의 기록에 정책 버전 문자열을 함께 저장한다. 정책 내용이 개정되어
 * 버전 상수가 올라가면 서버와 이 저장소의 기록이 모두 현재 버전과 달라져 재동의를 받는다.
 *
 * started: 이 기기에서 첫 화면(로그인)을 지나갔는지. 처음 켠 앱은 로그인 화면부터 보인다.
 */

import { create } from "zustand";
import AsyncStorage from "@react-native-async-storage/async-storage";

// ---------------------------------------------------------------------------
// Consent versions. Bump one only when a change of that document needs the
// user to agree again; a notice-only change of the privacy policy moves
// constants/legal.ts PRIVACY_POLICY (its version and 시행일), not this.
// The API's routes::terms_consent holds the same strings; bump both together.
// ---------------------------------------------------------------------------

export const TERMS_VERSION = "2026-12-08";
export const PRIVACY_VERSION = "2026-12-08";
export const HEALTH_INSURANCE_CONSENT_VERSION = "2026-12-08";

const CONSENT_STORAGE_KEY = "mazimi_consent_v1";

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

interface RequiredConsentRecord {
  termsAgreed: boolean;
  privacyAgreed: boolean;
  agreedAt: string | null;
  termsVersion: string | null;
  privacyVersion: string | null;
}

interface HealthInsuranceConsentRecord {
  agreed: boolean;
  agreedAt: string | null;
  version: string | null;
}

/** The account whose current-version agreement the server last confirmed on this device. */
interface AccountConsentRecord {
  userId: string;
  termsVersion: string;
  privacyVersion: string;
}

/** The server's answer for an account: agreed or required; unsupported is an older server
 * without the API (404); failed means it could not be asked (connection, server error). */
export type TermsConsentCheck = "agreed" | "required" | "unsupported" | "failed";

interface PersistedConsent {
  required: RequiredConsentRecord;
  healthInsurance: HealthInsuranceConsentRecord;
  started?: boolean;
  account?: AccountConsentRecord | null;
}

const EMPTY_REQUIRED: RequiredConsentRecord = {
  termsAgreed: false,
  privacyAgreed: false,
  agreedAt: null,
  termsVersion: null,
  privacyVersion: null,
};

const EMPTY_HEALTH_INSURANCE: HealthInsuranceConsentRecord = {
  agreed: false,
  agreedAt: null,
  version: null,
};

interface ConsentState {
  /** true once the AsyncStorage read on app start has resolved (avoids a false "not agreed" flash) */
  isLoaded: boolean;
  required: RequiredConsentRecord;
  healthInsurance: HealthInsuranceConsentRecord;
  /** The first screen (login) was left on this device by signing in or browsing as a guest. */
  started: boolean;
  account: AccountConsentRecord | null;
  /** The server's answer this launch, for the signed-in account it was asked about. */
  accountCheck: { userId: string; check: TermsConsentCheck } | null;

  loadConsent: () => Promise<void>;
  markStarted: () => Promise<void>;
  /** Keeps the server's answer for `userId`; an agreement is remembered on this device. */
  setAccountCheck: (userId: string, check: TermsConsentCheck) => Promise<void>;
  /** Forgets the account record (sign-out). */
  clearAccount: () => Promise<void>;
  /** The server confirmed on this device that `userId` agreed to the current versions. */
  accountConfirmed: (userId: string) => boolean;
  /** Device-only record of the required items, used only with a server without the account API. */
  agreeRequired: () => Promise<void>;
  /** Records the separate, independent sensitive-info (건강보험) consent. */
  agreeHealthInsurance: () => Promise<void>;

  /** Device record: both required items agreed AND the stored versions match the current ones. */
  hasRequiredConsent: () => boolean;
  /** True only if health-insurance consent is agreed AND matches the current version. */
  hasHealthInsuranceConsent: () => boolean;
}

async function persist(next: Pick<ConsentState, "required" | "healthInsurance" | "started" | "account">) {
  const payload: PersistedConsent = {
    required: next.required,
    healthInsurance: next.healthInsurance,
    started: next.started,
    account: next.account,
  };
  try {
    await AsyncStorage.setItem(CONSENT_STORAGE_KEY, JSON.stringify(payload));
  } catch {
    // Best-effort — if persistence fails the in-memory state still reflects
    // the user's choice for this session; it will simply re-prompt next launch.
  }
}

export const useConsentStore = create<ConsentState>((set, get) => ({
  isLoaded: false,
  required: EMPTY_REQUIRED,
  healthInsurance: EMPTY_HEALTH_INSURANCE,
  started: false,
  account: null,
  accountCheck: null,

  loadConsent: async () => {
    try {
      const raw = await AsyncStorage.getItem(CONSENT_STORAGE_KEY);
      if (raw) {
        const parsed = JSON.parse(raw) as Partial<PersistedConsent>;
        set({
          required: { ...EMPTY_REQUIRED, ...parsed.required },
          healthInsurance: { ...EMPTY_HEALTH_INSURANCE, ...parsed.healthInsurance },
          // A device that agreed on the former first-launch consent screen has been through the start.
          started: parsed.started ?? parsed.required?.termsAgreed === true,
          account: parsed.account ?? null,
          isLoaded: true,
        });
        return;
      }
    } catch {
      // Corrupt or unreadable — fall through and treat as "not yet agreed"
    }
    set({ isLoaded: true });
  },

  agreeRequired: async () => {
    const required: RequiredConsentRecord = {
      termsAgreed: true,
      privacyAgreed: true,
      agreedAt: new Date().toISOString(),
      termsVersion: TERMS_VERSION,
      privacyVersion: PRIVACY_VERSION,
    };
    set({ required });
    await persist(get());
  },

  markStarted: async () => {
    if (get().started) return;
    set({ started: true });
    await persist(get());
  },

  setAccountCheck: async (userId, check) => {
    const { account } = get();
    if (check === "agreed") {
      set({ accountCheck: { userId, check }, account: { userId, termsVersion: TERMS_VERSION, privacyVersion: PRIVACY_VERSION } });
      await persist(get());
    } else if (check === "required" && account?.userId === userId) {
      set({ accountCheck: { userId, check }, account: null });
      await persist(get());
    } else {
      set({ accountCheck: { userId, check } });
    }
  },

  clearAccount: async () => {
    set({ accountCheck: null, account: null });
    await persist(get());
  },

  accountConfirmed: (userId) => {
    const { account } = get();
    return account?.userId === userId && account.termsVersion === TERMS_VERSION && account.privacyVersion === PRIVACY_VERSION;
  },

  agreeHealthInsurance: async () => {
    const healthInsurance: HealthInsuranceConsentRecord = {
      agreed: true,
      agreedAt: new Date().toISOString(),
      version: HEALTH_INSURANCE_CONSENT_VERSION,
    };
    set({ healthInsurance });
    await persist(get());
  },

  hasRequiredConsent: () => {
    const { required } = get();
    return (
      required.termsAgreed &&
      required.privacyAgreed &&
      required.termsVersion === TERMS_VERSION &&
      required.privacyVersion === PRIVACY_VERSION
    );
  },

  hasHealthInsuranceConsent: () => {
    const { healthInsurance } = get();
    return (
      healthInsurance.agreed && healthInsurance.version === HEALTH_INSURANCE_CONSENT_VERSION
    );
  },
}));
