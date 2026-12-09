import React from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import Text from "@/components/Text";
import NonMemberState from "@/components/NonMemberState";
import { ScreenHeader, ui } from "@/components/FigmaUI";
import { fig } from "@/constants/theme";
import { useAuthStore } from "@/store/auth";

const providerLabel = (provider: string | undefined) => provider === "kakao" ? "카카오" : provider === "google" ? "Google" : provider === "apple" ? "Apple" : "알 수 없음";

/** 연결된 로그인 수단 (계정 관리 172:724, no frame of its own): the one provider this account signs in with. */
export default function LoginMethodsScreen() {
  const user = useAuthStore(s => s.user);
  return <View style={ui.screen}><ScreenHeader title="연결된 로그인 수단" left />
    {!user ? <NonMemberState /> : <ScrollView contentContainerStyle={ui.accountContent}>
      <View style={ui.mintCard} accessible accessibilityLabel={`${providerLabel(user.provider)}, 연결됨`}>
        <View style={ui.mintCardRow}><Text style={s.label}>{providerLabel(user.provider)}</Text><Text style={s.linked}>연결됨</Text></View>
      </View>
    </ScrollView>}
  </View>;
}

const s = StyleSheet.create({
  label: { ...fig.text.body13, color: fig.color.ink },
  linked: { ...fig.text.bold13, color: fig.color.deepGreen },
});
