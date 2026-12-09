import React,{useState} from "react";
import { takeFirstSignup } from "@/lib/firstSignup";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQueryClient } from "@tanstack/react-query";
import Text from "@/components/Text";
import OnboardingFrame,{onboardingStyle as s} from "@/components/OnboardingFrame";
import { useOnboardingStore,getBirthYear } from "@/store/onboarding";
import { useAuthStore } from "@/store/auth";
import { saveConditions, validNickname } from "@/lib/conditions";
import { validBirthDate } from "@/lib/birthDate";
import { IncomeFields } from "@/components/OptionalConditions";
import { EMPTY_OPTIONAL_ANSWERS } from "@/lib/optionalAnswers";
import { takePendingApplication } from "@/lib/pendingApplication";
import { takeLoginReturn } from "@/lib/navigation";
import { findRegion } from "@/constants/regions";
export default function Income(){const router=useRouter();const {mode}=useLocalSearchParams<{mode?:string}>();const client=useQueryClient();const user=useAuthStore(s=>s.user);const local=useOnboardingStore();const [busy,setBusy]=useState(false);const [error,setError]=useState("");
const save = async () => {
  if (busy) return;
  setBusy(true); setError("");
  try {
    const birthYear = local.birthYear || getBirthYear(local.age);
    // Send the user back to the step that owns the invalid value.
    const step = !validNickname(local.nickname) ? "" : !findRegion(local.region) ? "/step1" : !validBirthDate(local.birthDate) ? "/step2" : null;
    if (step !== null) { router.replace(mode === "edit" ? `/onboarding${step}?mode=edit` : `/onboarding${step}`); return; }
    if (!await saveConditions(client, user?.id, { ...local, birthYear })) { router.replace(mode === "edit" ? "/onboarding/step1?mode=edit" : "/onboarding/step1"); return; }
    // Saved: the first-sign-up mark is used here or dropped, never left for a later edit.
    const firstSignup = takeFirstSignup();
    // 수정 모드는 온보딩 5단계를 닫고 진입했던 화면으로 돌아간다
    if (mode === "edit" && router.canDismiss()) { router.dismiss(5); return; }
    const next = (user ? await takePendingApplication() : null) ?? takeLoginReturn() ?? "/(tabs)";
    // Only a real first sign-up (login's is_new) sees 회원가입을 환영합니다 (28023:1751), once.
    // (A pending application's href object goes straight on.)
    if (firstSignup && typeof next === "string") router.replace({ pathname: "/onboarding/welcome", params: { next } }); else router.replace(next);
  } catch { setError("정보를 저장하지 못했어요. 연결을 확인하고 다시 시도해 주세요."); }
  finally { setBusy(false); }
};
// Figma 08 소득 정보 166:1514. Every field is optional, so the header offers 건너뛰기; it saves what is filled, like the button.
return <OnboardingFrame title="소득 정보를 알려주세요" description="입력하면 더 정확한 혜택 추천이 가능합니다." next={()=>void save()} onSkip={()=>void save()} busy={busy} label="맞춤 혜택 보기">
<View style={{ marginTop: 6 }}><IncomeFields bracket={local.incomeBracket} onBracket={local.setIncomeBracket} optional={local.optional ?? EMPTY_OPTIONAL_ANSWERS} onOptional={local.setOptional} /></View>
{!!error&&<Text style={s.error}>{error}</Text>}</OnboardingFrame>}
