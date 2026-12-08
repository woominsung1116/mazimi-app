import React, { useState } from "react";
import { useLocalSearchParams, useRouter } from "expo-router";
import OnboardingFrame from "@/components/OnboardingFrame";
import BirthDatePicker from "@/components/BirthDatePicker";
import { useOnboardingStore } from "@/store/onboarding";
import { birthDateProblem } from "@/lib/birthDate";
import { useUnderAgeDeletion } from "@/lib/accountDeletion";

// 나이 대신 생년월일을 받는다. 나이는 해마다 바뀌고, 만 나이로 판정하는 혜택이 있다 (피드백 F2.5)
export default function BirthDate() {
  const router = useRouter();
  const { mode } = useLocalSearchParams<{ mode?: string }>();
  const { birthDate, birthYear, setBirthDate } = useOnboardingStore();
  const [showError, setShowError] = useState(false);
  const problem = birthDateProblem(birthDate);
  // 만 14세 미만으로 확인되면 계정을 지운다 (조건 입력은 회원만 한다)
  const underAge = useUnderAgeDeletion();
  return <OnboardingFrame title="생년월일을 알려주세요" description="만 나이로 혜택 자격을 정확히 판정해요." disabled={problem !== null} busy={underAge.busy} onBlocked={() => { setShowError(true); if (problem === "too_young") underAge.offer(); }} next={() => router.push(mode === "edit" ? "/onboarding/school?mode=edit" : "/onboarding/school")}>
    <BirthDatePicker value={birthDate} onChange={setBirthDate} fallbackYear={birthYear || null} showError={showError} />
  </OnboardingFrame>;
}
