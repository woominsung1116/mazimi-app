import React from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import Text from "@/components/Text";
import Tappable from "@/components/Tappable";
import NonMemberState from "@/components/NonMemberState";
import { ScreenHeader, ui } from "@/components/FigmaUI";
import { OPERATOR, legalRows } from "@/constants/legal";
import { fig } from "@/constants/theme";
import { notify } from "@/lib/notify";
import { openExternal } from "@/lib/openExternalUrl";
import { useAuthStore } from "@/store/auth";

/** 내 데이터 관련 요청 (계정 관리 172:734, no frame of its own): the rights of 개인정보처리방침 제11조 and the 제14조 contact. */
export default function DataRequestsScreen() {
  const user = useAuthStore(s => s.user);
  const mail = () => openExternal(`mailto:${OPERATOR.email}?subject=${encodeURIComponent("내 데이터 관련 요청")}`, { source: "other", linkKind: "other" }).catch(() => notify("메일 앱을 열지 못했어요", OPERATOR.email));
  return <View style={ui.screen}><ScreenHeader title="내 데이터 관련 요청" left />
    {!user ? <NonMemberState /> : <ScrollView contentContainerStyle={ui.accountContent}>
      <Text style={ui.pageDescription}>내 개인정보의 열람, 정정, 삭제, 처리 정지를 요청할 수 있어요. 아래 연락처로 요청하면 본인 확인 후 10일 안에 처리하고 결과를 알려드려요.</Text>
      <Text style={ui.accountSection} accessibilityRole="header">개인정보 보호책임자</Text>
      <View style={ui.mintCard}>
        {legalRows([["이름", OPERATOR.privacyOfficer], ["전화번호", OPERATOR.phone], ["이메일", OPERATOR.email]]).map(([label, value]) => <View key={label} style={ui.mintCardRow} accessible accessibilityLabel={`${label}, ${value}`}><Text style={s.label}>{label}</Text><Text style={s.value} selectable>{value}</Text></View>)}
      </View>
      {!!OPERATOR.email && <Tappable accessibilityRole="link" accessibilityLabel={`이메일로 요청하기, ${OPERATOR.email}`} onPress={() => void mail()} style={ui.outlineAction}><Text style={ui.outlineActionText}>이메일로 요청하기</Text></Tappable>}
    </ScrollView>}
  </View>;
}

const s = StyleSheet.create({
  label: { ...fig.text.body13, color: fig.color.ink },
  value: { flexShrink: 1, ...fig.text.body13, color: fig.color.slate },
});
