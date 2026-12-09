import React from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import Text from "@/components/Text";
import Tappable from "@/components/Tappable";
import { EmptyState, FigmaIcon, ui } from "@/components/FigmaUI";
import NonMemberState from "@/components/NonMemberState";
import { aiTrainingConsentKey } from "@/components/AiTrainingConsentDialog";
import { fig } from "@/constants/theme";
import { api } from "@/lib/api";
import { notify } from "@/lib/notify";
import { AI_TRAINING_SETTING, settingsDecision, settingsStatusLabel } from "@/lib/aiTrainingConsent";
import { useAuthStore } from "@/store/auth";

// 18 AI 학습 동의 설정 (172:797), opened from 마이페이지 > 계정 관리. The buttons save at once
// (owner decision 2026-12-10: follow the frame). Before the training starts the server neither
// asks nor records a choice, so the buttons stay off until `available`.
export default function AiTrainingSettingsScreen() {
  const user = useAuthStore(s => s.user);
  return <View style={ui.screen}>
    <Header />
    {user ? <Settings key={user.id} userId={user.id} /> : <NonMemberState />}
  </View>;
}

/** 상단 헤더 172:798: back chevron and a left-aligned title. */
function Header() {
  const router = useRouter();
  const insets = useSafeAreaInsets();
  return <View style={[s.header, { paddingTop: insets.top, height: 55 + insets.top }]}>
    <Tappable accessibilityRole="button" accessibilityLabel="뒤로 가기" onPress={() => router.canGoBack() ? router.back() : router.replace("/(tabs)/profile")} style={s.back}>
      <FigmaIcon name="arrow" size={20} color={C.deepGreen} rotate={180} />
    </Tappable>
    <Text style={s.headerTitle} accessibilityRole="header">{AI_TRAINING_SETTING}</Text>
  </View>;
}

function Settings({ userId }: { userId: string }) {
  const router = useRouter();
  const client = useQueryClient();
  const consent = useQuery({ queryKey: aiTrainingConsentKey(userId), queryFn: ({ signal }) => api.getAiTrainingConsent(signal) });
  const save = useMutation({
    mutationFn: api.saveAiTrainingConsent,
    onSuccess: data => client.setQueryData(aiTrainingConsentKey(userId), data),
    onError: () => notify("설정을 저장하지 못했어요", "연결을 확인하고 다시 시도해 주세요."),
  });
  if (consent.isError) return <EmptyState title="설정을 불러오지 못했어요" action="다시 시도" onAction={() => void consent.refetch()} />;
  const data = consent.data;
  // A grant on an older text is asked again and not used: shown as undecided.
  const shown = data?.training ? "granted" : data?.status === "granted" ? null : data?.status ?? null;
  const allowed = shown === "granted";
  const refused = shown === "denied" || shown === "withdrawn";
  const disabled = !data?.available || save.isPending;
  const choose = (allow: boolean) => { if (data) save.mutate(settingsDecision(allow, data.status)); };
  return <ScrollView contentContainerStyle={s.content}>
    <Text style={s.section} accessibilityRole="header">대화의 학습 활용</Text>
    <Text style={s.description}>AI 학습 및 서비스 개선에 내 대화를 활용할지 선택할 수 있어요.</Text>
    <View style={s.statusCard}>
      <View style={s.statusRow}>
        <Text style={s.statusLabel}>현재 상태</Text>
        {data ? <Text style={s.statusValue}>{settingsStatusLabel(shown)}</Text> : null}
      </View>
    </View>
    <View style={s.choices} accessibilityRole="radiogroup" accessibilityLabel="대화의 학습 활용">
      <Tappable accessibilityRole="radio" accessibilityState={{ checked: allowed, disabled }} disabled={disabled} onPress={() => choose(true)} style={[s.choice, allowed && s.choiceOn]}>
        <Text style={[s.choiceText, allowed && s.choiceTextOn]}>허용하기</Text>
      </Tappable>
      <Tappable accessibilityRole="radio" accessibilityState={{ checked: refused, disabled }} disabled={disabled} onPress={() => choose(false)} style={[s.choice, refused && s.choiceOn]}>
        <Text style={[s.choiceText, refused && s.choiceTextOn]}>허용하지 않기</Text>
      </Tappable>
    </View>
    {data ? <Text style={s.helper}>{allowed ? "대화를 학습에 사용해요. 언제든 허용하지 않기로 바꿀 수 있어요." : "대화를 학습에 사용하지 않아요."}</Text> : null}
    <Tappable accessibilityRole="link" onPress={() => router.push("/ai-training-consent")} style={s.detail}>
      <Text style={s.detailText}>개인정보 활용 상세 안내</Text>
    </Tappable>
  </ScrollView>;
}

const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  header: { flexDirection: "row", alignItems: "center", gap: 11, paddingHorizontal: 16, backgroundColor: C.white, borderBottomWidth: 1, borderBottomColor: C.mintLine },
  back: { width: 44, height: 44, marginLeft: -12, marginRight: -22, alignItems: "center", justifyContent: "center" },
  headerTitle: { ...T.bold17, color: C.ink },
  content: { paddingTop: 19, paddingHorizontal: 16, paddingBottom: 18, gap: 15 },
  section: { ...T.bold17, color: C.ink },
  description: { ...T.body13, color: C.slate },
  statusCard: { backgroundColor: C.mintFill, borderRadius: 14, paddingHorizontal: 14, paddingVertical: 13 },
  statusRow: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingVertical: 10 },
  statusLabel: { ...T.body13, color: C.ink },
  statusValue: { ...T.bold13, color: C.deepGreen },
  choices: { flexDirection: "row", gap: 9 },
  choice: { flex: 1, height: 46, borderRadius: 11, borderWidth: 1, borderColor: C.mintLine, backgroundColor: C.white, alignItems: "center", justifyContent: "center" },
  choiceOn: { borderColor: C.deepGreen },
  choiceText: { ...T.bold14, color: C.ink },
  choiceTextOn: { color: C.deepGreen },
  helper: { ...T.body12, color: C.slate },
  detail: { alignSelf: "flex-start", minHeight: 44, marginVertical: -13, justifyContent: "center" },
  detailText: { ...T.body12, color: C.deepGreen },
});
