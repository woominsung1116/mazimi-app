import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import NonMemberState from "@/components/NonMemberState";
import CampusVerificationForm from "@/components/CampusVerificationForm";
import { ScreenHeader, ui } from "@/components/FigmaUI";
import { useAuthStore } from "@/store/auth";

/** Figma 17 학교 변경 및 재인증 172:779: the request returns to 대학 인증 (15), which shows it as 확인 중. */
export default function CampusChangeScreen() {
  const router = useRouter();
  const user = useAuthStore(s => s.user);
  return <View style={ui.screen}><ScreenHeader title="학교 변경" left />
    {!user ? <NonMemberState /> : <CampusVerificationForm title="새 학교를 인증해 주세요" description="인증하면 대학생 대상 혜택과 소속 대학의 혜택을 확인하고 신청할 수 있어요." onDone={() => router.canGoBack() ? router.back() : router.replace("/campus-verification")} />}
  </View>;
}
