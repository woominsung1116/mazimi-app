/**
 * 이용약관과 개인정보처리방침이 함께 보여 주는 운영자 정보.
 * 출시 전에 모두 채운다(약관법 제3조, 개인정보 보호법 제30조 제1항 제6호, 제31조).
 * 빈 값은 화면에 "준비 중"으로 보인다.
 */
export const OPERATOR = {
  /** 운영 주체: 법인이면 상호, 개인이면 대표자 이름 */
  name: "",
  representative: "",
  address: "",
  /** 문의와 권리 행사를 받는 이메일과 전화번호 */
  email: "",
  phone: "",
  /** 개인정보 보호책임자 이름(소상공인이면 대표자) */
  privacyOfficer: "",
};

export function legalValue(value: string): string {
  return value.trim() || "준비 중";
}
