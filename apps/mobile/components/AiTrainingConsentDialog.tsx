import React, { useState } from "react";
import { Image, Pressable, StyleSheet, View } from "react-native";
import Modal from "./Modal";
import { useRouter } from "expo-router";
import { useIsFocused } from "@react-navigation/native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import Text from "./Text";
import Tappable from "./Tappable";
import { fig } from "@/constants/theme";
import { CATEGORY_STYLE } from "@/constants/categoryStyle";
import { api } from "@/lib/api";
import { notify } from "@/lib/notify";
import { usePopupTurn } from "@/lib/popups";
import { popupDecision, promptOnEntry, type PopupChoice } from "@/lib/aiTrainingConsent";

export const aiTrainingConsentKey = (userId: string | undefined) => ["ai-training-consent", userId] as const;

/**
 * AI 비서 대화 학습 동의 on an assistant entry (policy decision 2026-12-09 §3.1), never at
 * launch or mid-conversation. While another screen (the detail screen) is on top the popup
 * steps aside and comes back undecided.
 */
export function useAiTrainingConsentPrompt(userId: string, conversationStarted: boolean): React.JSX.Element {
  const router = useRouter();
  const client = useQueryClient();
  const consent = useQuery({ queryKey: aiTrainingConsentKey(userId), queryFn: ({ signal }) => api.getAiTrainingConsent(signal), retry: false });
  const [handled, setHandled] = useState(false);
  const focused = useIsFocused();
  const save = useMutation({ mutationFn: api.saveAiTrainingConsent, onSuccess: data => client.setQueryData(aiTrainingConsentKey(userId), data) });
  const choose = (choice: PopupChoice) => {
    setHandled(true);
    save.mutate(popupDecision(choice), { onError: () => { if (choice !== "close") notify("설정을 저장하지 못했어요", "연결을 확인하고 다시 시도해 주세요."); } });
  };
  const open = usePopupTurn(promptOnEntry(consent.data, conversationStarted, handled) && focused);
  return <AiTrainingConsentDialog visible={open} onChoose={choose} onDetail={() => router.push("/ai-training-consent")} />;
}

// 21 AI 학습 동의 팝업 (popup 174:949): illustration, title, body, detail link, then the buttons stacked.
// No close button: the backdrop and back close it (= 나중에 결정하기).
export default function AiTrainingConsentDialog({ visible, onChoose, onDetail }: { visible: boolean; onChoose: (choice: PopupChoice) => void; onDetail: () => void }) {
  const close = () => onChoose("close");
  return <Modal visible={visible} transparent animationType="fade" onRequestClose={close} statusBarTranslucent>
    <View style={s.backdrop}>
      <Pressable style={StyleSheet.absoluteFill} onPress={close} accessibilityLabel="닫기" />
      <View style={s.card} accessibilityViewIsModal accessibilityRole="alert">
        <Image source={CATEGORY_STYLE.agent.image} style={s.icon} resizeMode="contain" accessibilityElementsHidden importantForAccessibility="no" />
        <Text style={s.title} accessibilityRole="header">더 똑똑해지는 마지미 비서</Text>
        <Text style={s.message}>더 정확한 혜택 추천을 위해 대화 내용을{"\n"}AI 학습 및 서비스 개선에 활용해도 될까요?</Text>
        <Tappable accessibilityRole="link" onPress={onDetail} style={s.detail}><Text style={s.detailText}>개인정보 활용 상세 안내</Text></Tappable>
        <Tappable accessibilityRole="button" onPress={() => onChoose("allow")} style={[s.button, s.primary]} feedback="opacity"><Text style={s.primaryText}>허용하기</Text></Tappable>
        <Tappable accessibilityRole="button" onPress={() => onChoose("later")} style={[s.button, s.outline]}><Text style={s.outlineText}>나중에 결정하기</Text></Tappable>
        <Tappable accessibilityRole="button" onPress={() => onChoose("deny")} style={s.deny}><Text style={s.denyText}>허용하지 않기</Text></Tappable>
      </View>
    </View>
  </Modal>;
}

// Figma buttons are 39 tall: drawn 44 for the touch target. The link and 허용하지 않기 (29) keep
// their drawn spacing with negative margins around a 44pt box.
const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  backdrop: { flex: 1, backgroundColor: C.dimConsent, alignItems: "center", justifyContent: "center", padding: 24 },
  card: { width: 322, maxWidth: "100%", backgroundColor: C.white, borderRadius: 21, paddingTop: 23, paddingHorizontal: 20, paddingBottom: 18, gap: 15, alignItems: "center" },
  icon: { width: 64, height: 64 },
  title: { ...T.bold18Tight, color: "#000000", textAlign: "center", alignSelf: "stretch" },
  message: { ...T.body12, color: C.slate, textAlign: "center", alignSelf: "stretch" },
  detail: { minHeight: 44, marginVertical: -13, justifyContent: "center", paddingHorizontal: 8 },
  detailText: { ...T.body12, color: C.deepGreen, textAlign: "center" },
  button: { height: 44, alignSelf: "stretch", borderRadius: 11, borderWidth: 1, alignItems: "center", justifyContent: "center" },
  primary: { backgroundColor: C.primary, borderColor: C.primary },
  primaryText: { ...T.bold14, color: C.white },
  outline: { backgroundColor: C.white, borderColor: C.mintLine },
  outlineText: { ...T.bold14, color: C.ink },
  deny: { minHeight: 44, marginVertical: -8, alignSelf: "stretch", alignItems: "center", justifyContent: "center" },
  denyText: { ...T.body11, color: C.slate },
});
