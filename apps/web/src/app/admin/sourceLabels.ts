export const listSources = [
  { key: "youth_center", job: "daily:youth", label: "온통청년" },
  { key: "gov_benefits", job: "daily:government", label: "정부24" },
  { key: "scholarship", job: "daily:scholarship", label: "한국장학재단" },
  { key: "national_welfare", job: "daily:national_welfare", label: "복지로 · 중앙부처" },
  { key: "local_welfare", job: "daily:local_welfare", label: "복지로 · 지자체" },
  { key: "corporate_official", label: "기업 공식" },
  { key: "corporate_feed", label: "기업 제휴" },
  { key: "government_official", label: "기관 공식" },
  { key: "university_official", label: "대학 공식" },
  { key: "manual", label: "직접 등록" },
] as const;

export function sourceLabel(key: string) {
  return listSources.find(source => source.key === key)?.label;
}

export const lifecycleLabels = {
  published: "공개 중",
  upcoming: "접수 예정",
  review: "출처 검토",
  hidden: "비공개",
  archived: "마감·보관",
  merged: "중복 통합",
} as const;
