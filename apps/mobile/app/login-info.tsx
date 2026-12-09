import React from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import Text from "@/components/Text";
import NonMemberState from "@/components/NonMemberState";
import { ScreenHeader, ui } from "@/components/FigmaUI";
import { fig } from "@/constants/theme";
import { useAuthStore } from "@/store/auth";

/** Sign-in provider as the login screen names it. */
const providerLabel = (provider: string | undefined) => provider === "kakao" ? "카카오" : provider === "google" ? "Google" : provider === "apple" ? "Apple" : "알 수 없음";

/** 로그인 정보 (계정 관리 172:721, no frame of its own): read only, in the 대학 인증 card style. */
export default function LoginInfoScreen() {
  const user = useAuthStore(s => s.user);
  return <View style={ui.screen}><ScreenHeader title="로그인 정보" left />
    {!user ? <NonMemberState /> : <ScrollView contentContainerStyle={ui.accountContent}>
      <View style={ui.mintCard}>
        {([["닉네임", user.nickname || "마지미 회원"], ["로그인 수단", providerLabel(user.provider)]] as const).map(([label, value]) => <View key={label} style={ui.mintCardRow} accessible accessibilityLabel={`${label}, ${value}`}><Text style={s.label}>{label}</Text><Text style={s.value} numberOfLines={1}>{value}</Text></View>)}
      </View>
    </ScrollView>}
  </View>;
}

const s = StyleSheet.create({
  label: { ...fig.text.body13, color: fig.color.ink },
  value: { flexShrink: 1, ...fig.text.body13, color: fig.color.slate },
});
