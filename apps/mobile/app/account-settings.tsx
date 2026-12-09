import React from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import Text from "@/components/Text";
import Tappable from "@/components/Tappable";
import NonMemberState from "@/components/NonMemberState";
import { MenuRow, ScreenHeader, ui } from "@/components/FigmaUI";
import { campusVerificationKey } from "@/components/CampusVerificationForm";
import { fig } from "@/constants/theme";
import { AI_TRAINING_SETTING } from "@/lib/aiTrainingConsent";
import { api } from "@/lib/api";
import { signOut } from "@/lib/session";
import { useAuthStore } from "@/store/auth";

/** Figma 14 계정 관리 172:710: 대학 인증 card, 로그인 및 보안, 개인정보 및 동의, 로그아웃, 회원 탈퇴. */
export default function AccountSettingsScreen() {
  const router = useRouter();
  const user = useAuthStore(s => s.user);
  const client = useQueryClient();
  const campus = useQuery({ queryKey: campusVerificationKey(user?.id), queryFn: api.getCampusVerification, enabled: !!user });
  const verified = campus.data?.verified, pending = campus.data?.pending;
  const status = verified ? "인증 완료" : pending ? "확인 중" : campus.data ? "인증하기" : "";
  const school = verified?.school_name ?? pending?.school_name;
  return <View style={ui.screen}><ScreenHeader title="계정 관리" left />
    {!user ? <NonMemberState /> : <ScrollView contentContainerStyle={ui.accountContent}>
      <Tappable accessibilityRole="button" accessibilityLabel={["대학 인증", status, school].filter(Boolean).join(", ")} onPress={() => router.push("/campus-verification")} style={ui.mintCard}>
        <View style={ui.mintCardRow}><Text style={s.cardLabel}>대학 인증</Text>{status ? <Text style={pending && !verified ? s.checking : s.status}>{status}</Text> : null}</View>
        {school ? <Text style={ui.mintCardCaption}>{school}</Text> : null}
      </Tappable>
      <Text style={ui.accountSection} accessibilityRole="header">로그인 및 보안</Text>
      <MenuRow label="로그인 정보" onPress={() => router.push("/login-info")} />
      <MenuRow label="연결된 로그인 수단" onPress={() => router.push("/login-methods")} />
      <Text style={ui.accountSection} accessibilityRole="header">개인정보 및 동의</Text>
      <MenuRow label={AI_TRAINING_SETTING} onPress={() => router.push("/ai-training-settings")} />
      <MenuRow label="개인정보 활용 안내" onPress={() => router.push("/privacy-policy")} />
      <MenuRow label="내 데이터 관련 요청" onPress={() => router.push("/data-requests")} />
      <Tappable accessibilityRole="button" onPress={async () => { await signOut(); client.clear(); router.replace("/profile"); }} style={ui.outlineAction}><Text style={ui.outlineActionText}>로그아웃</Text></Tappable>
      <Tappable accessibilityRole="button" onPress={() => router.push("/account")} style={s.leave}><Text style={s.leaveText}>회원 탈퇴</Text></Tappable>
    </ScrollView>}
  </View>;
}

// 172:715 card, 172:739 회원 탈퇴
const s = StyleSheet.create({
  cardLabel: { ...fig.text.body13, color: fig.color.ink },
  status: { ...fig.text.bold13, color: fig.color.deepGreen }, checking: { ...fig.text.body13, color: fig.color.slate },
  leave: { minHeight: 44, justifyContent: "center", alignSelf: "flex-start" },
  leaveText: { ...fig.text.bold13, color: fig.color.danger },
});
