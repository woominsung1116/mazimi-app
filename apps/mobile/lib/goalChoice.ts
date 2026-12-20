// Deliberately narrow. Requests with amounts, a test name, a concrete action
// or a programme context continue through the normal routing and safeguards.
export function needsStudyPurpose(text: string) {
  return /^(?:나에게맞는|내가받을수있는|나한테맞는)?(?:영어|어학)(?:공부|학습)?(?:관련|할때|를위한)?(?:혜택|지원|지원금|할인)(?:을|를)?(?:좀)?(?:알려줘|찾아줘|추천해줘|있어|있나요|찾아주세요|알려주세요|추천해주세요)?[.?!]*$/.test(text.replace(/\s/g, ""));
}

export const studyPurposes = [
  { label: "시험 준비", goal: "어학시험 응시료와 토익 시험 준비 혜택을 찾아줘", icon: "document" },
  { label: "회화", goal: "영어 회화 강의 혜택을 찾아줘", icon: "repeat" },
  { label: "유학 준비", goal: "유학 준비와 교환학생 장학금을 찾아줘", icon: "pin" },
] as const;
export type StudyPurpose = typeof studyPurposes[number];
