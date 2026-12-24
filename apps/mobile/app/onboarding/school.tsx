import React from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import Text from "@/components/Text";
import OnboardingFrame, { onboardingStyle as s } from "@/components/OnboardingFrame";
import SchoolPicker from "@/components/SchoolPicker";
import EnrollmentPicker from "@/components/EnrollmentPicker";
import { WorkAndServiceFields } from "@/components/ConditionFields";
import OptionalConditions from "@/components/OptionalConditions";
import { useOnboardingStore } from "@/store/onboarding";
import { hasSchool, toEmploymentCode, toEnrollmentCode } from "@/lib/profileCodes";
import { EMPTY_OPTIONAL_ANSWERS } from "@/lib/optionalAnswers";
import { findRegion } from "@/constants/regions";

/** Figma 12 학업·취업·군 복무 (166:1719): 학적 cards, then 취업 상태 and 군 복무 상태 (173:740). */
export default function School() {
  const router = useRouter();
  const { mode } = useLocalSearchParams<{ mode?: string }>();
  const local = useOnboardingStore();
  const { region, enrollmentStatus: stored, chooseEnrollment, schoolName, setSchoolName, schoolType } = local;
  // A draft persisted by an older build may still hold a Korean label.
  const enrollmentStatus = toEnrollmentCode(stored) ?? "";
  return <OnboardingFrame title="현재 상태를 알려주세요" description="정확한 추천을 위해 선택해 주세요" next={() => router.push(mode === "edit" ? "/onboarding/step3?mode=edit" : "/onboarding/step3")}>
    <EnrollmentPicker value={{ status: enrollmentStatus, schoolType }} onChange={next => chooseEnrollment(next.status, next.schoolType)} />
    {hasSchool(enrollmentStatus) && <View style={{ gap: 12 }}><Text style={s.label}>대학 (선택)</Text><SchoolPicker value={schoolName} onChange={setSchoolName} homeRegion={findRegion(region)?.code} /></View>}
    <View style={{ marginTop: 16 }}>
      <WorkAndServiceFields employment={toEmploymentCode(local.employmentStatus) ?? ""} military={local.militaryStatus} onEmployment={local.setEmploymentStatus} onMilitary={local.setMilitaryStatus} />
    </View>
    <OptionalConditions part="household" value={local.optional ?? EMPTY_OPTIONAL_ANSWERS} onChange={local.setOptional} />
  </OnboardingFrame>;
}
