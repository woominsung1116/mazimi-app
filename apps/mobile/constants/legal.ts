/**
 * 이용약관과 개인정보처리방침이 함께 보여 주는 운영자 정보(약관법 제3조, 개인정보 보호법 제30조
 * 제1항 제6호, 제31조). 운영자 결정 2026-12-09. 빈 값의 줄은 화면에 나오지 않는다(legalRows).
 */
export const OPERATOR = {
  /** 운영 주체: 법인이면 상호, 개인이면 대표자 이름 */
  name: "이정서",
  representative: "이정서",
  address: "",
  /** 문의와 권리 행사를 받는 이메일과 전화번호 */
  email: "mazimizimi@gmail.com",
  phone: "",
  /** 개인정보 보호책임자 이름(소상공인이면 대표자) */
  privacyOfficer: "박태정",
};

/** The rows that have a value, in order: an empty value shows no row (never a placeholder). */
export function legalRows(rows: [label: string, value: string][]): [string, string][] {
  return rows.flatMap(([label, value]) => (value.trim() ? [[label, value.trim()] as [string, string]] : []));
}

/**
 * 개인정보처리방침의 이 버전과 시행일(crates/core/src/privacy_policy.rs EFFECTIVE_DATE,
 * scripts/check-event-queue.cjs가 확인). 시행일은 변경 안내에만 쓴다.
 * 공고일부터 시행일 전까지 방침 화면 맨 위에 변경 안내(변경 전·후 비교)를 보인다(제16조: 권리에 중요한 변경은 30일 전).
 * 동의 화면의 재동의는 store/consent.ts PRIVACY_VERSION이 따로 정한다.
 */
export const PRIVACY_POLICY = { version: "2026-12-09", effective: "2027-01-09" } as const;

/** AI 비서 대화 12개월 보관이 시작되는 날: 이날 전에 시작한 대화는 30일. 방침이 다시 바뀌어도
 * 옮기지 않는다(crates/core/src/privacy_policy.rs ASSISTANT_12_MONTH_RETENTION_FROM). */
export const ASSISTANT_12_MONTH_RETENTION_FROM = "2027-01-09";

/** 앱 이용 기록을 모으기 시작하는 날(00:00 KST). 방침이 다시 바뀌어도 옮기지 않는다
 * (crates/core/src/privacy_policy.rs BEHAVIOR_EVENTS_FROM). 이날 전에는 앱이 기록을 쌓지도 보내지도 않는다. */
export const BEHAVIOR_EVENTS_FROM = "2027-01-09";

export function behaviorEventsStarted(now: Date = new Date()): boolean {
  return now.getTime() >= Date.parse(`${BEHAVIOR_EVENTS_FROM}T00:00:00+09:00`);
}

/** "2026-12-17" → "2026년 12월 17일" */
export function koreanDate(iso: string): string {
  const [y, m, d] = iso.split("-").map(Number);
  return `${y}년 ${m}월 ${d}일`;
}

/** True before the policy's 시행일 (00:00 KST). */
export function privacyPolicyPending(now: Date = new Date()): boolean {
  return now.getTime() < Date.parse(`${PRIVACY_POLICY.effective}T00:00:00+09:00`);
}
