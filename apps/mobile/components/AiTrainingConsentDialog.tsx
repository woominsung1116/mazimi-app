import React, { useState } from "react";
import { Image, Modal, Pressable, StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useIsFocused } from "@react-navigation/native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import Text from "./Text";
import Tappable from "./Tappable";
import { FigmaIcon, LinkLabel } from "./FigmaUI";
import { fig } from "@/constants/theme";
import { CATEGORY_STYLE } from "@/constants/categoryStyle";
import { api } from "@/lib/api";
import { notify } from "@/lib/notify";
import { AI_TRAINING_SETTING_PLACE, popupDecision, promptOnEntry, type PopupChoice } from "@/lib/aiTrainingConsent";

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
  const open = promptOnEntry(consent.data, conversationStarted, handled);
  return <AiTrainingConsentDialog visible={open && focused} onChoose={choose} onDetail={() => router.push("/ai-training-consent")} />;
}

// The .fig pop-up (34068:5410, as components/ConfirmDialog): header with close, body, buttons;
// the 비서 image as on its home banner. Buttons stack: primary, then outline, then the text button.
export default function AiTrainingConsentDialog({ visible, onChoose, onDetail }: { visible: boolean; onChoose: (choice: PopupChoice) => void; onDetail: () => void }) {
  const close = () => onChoose("close");
  return <Modal visible={visible} transparent animationType="fade" onRequestClose={close} statusBarTranslucent>
    <View style={s.backdrop}>
      <Pressable style={StyleSheet.absoluteFill} onPress={close} accessibilityLabel="닫기" />
      <View style={s.card} accessibilityViewIsModal accessibilityRole="alert">
        <View style={s.header}>
          <View style={s.headerSide} />
          <Text style={s.title} accessibilityRole="header">더 똑똑해지는 마지미 비서</Text>
          <Tappable accessibilityRole="button" accessibilityLabel="닫기" hitSlop={14} onPress={close} style={s.headerSide}><FigmaIcon name="close" size={16} color={fig.color.black} /></Tappable>
        </View>
        <View style={s.body}>
          <Image source={CATEGORY_STYLE.agent.image} style={s.icon} resizeMode="contain" accessibilityElementsHidden importantForAccessibility="no" />
          <Text style={s.message}>더 정확한 혜택 추천을 위해 대화 내용을 AI 비서 모델 학습에 활용해도 될까요?</Text>
          <Text style={s.note}>동의하지 않아도 모든 기능을 이용할 수 있으며, {AI_TRAINING_SETTING_PLACE}에서 언제든 변경할 수 있어요.</Text>
          <Tappable accessibilityRole="link" onPress={onDetail} style={s.detail}><LinkLabel>개인정보 활용 상세 안내</LinkLabel></Tappable>
        </View>
        <View style={s.buttons}>
          <Tappable accessibilityRole="button" onPress={() => onChoose("allow")} style={[s.button, s.primary]} feedback="opacity"><Text style={s.primaryText}>허용하기</Text></Tappable>
          <Tappable accessibilityRole="button" onPress={() => onChoose("later")} style={[s.button, s.outline]}><Text style={s.outlineText}>나중에 결정하기</Text></Tappable>
          <Tappable accessibilityRole="button" onPress={() => onChoose("deny")} style={s.deny}><Text style={s.denyText}>허용하지 않기</Text></Tappable>
        </View>
      </View>
    </View>
  </Modal>;
}

// Geometry and type of ConfirmDialog (pop_up 34068:5410); the deny text is Gray66 (6.6:1 on white) in a 44pt target.
const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  backdrop: { flex: 1, backgroundColor: C.overlay, alignItems: "center", justifyContent: "center", padding: 24 },
  card: { width: 300, maxWidth: "100%", backgroundColor: C.white, borderRadius: 12, overflow: "hidden" },
  header: { flexDirection: "row", alignItems: "center", paddingVertical: 12, paddingHorizontal: 20, minHeight: 44 },
  headerSide: { width: 16, height: 16, alignItems: "center", justifyContent: "center" },
  title: { flex: 1, ...T.bold14, color: C.black, textAlign: "center", marginHorizontal: 10 },
  body: { paddingVertical: 8, paddingHorizontal: 24, alignItems: "center", gap: 8 },
  icon: { width: 48, height: 48 },
  message: { ...T.body13, color: C.gray66, textAlign: "center" },
  note: { ...T.body12, color: C.gray66, textAlign: "center" },
  detail: { minHeight: 44, justifyContent: "center", paddingHorizontal: 8 },
  buttons: { gap: 8, paddingTop: 12, paddingHorizontal: 16, paddingBottom: 8 },
  button: { minHeight: 44, borderRadius: 8, alignItems: "center", justifyContent: "center" },
  primary: { backgroundColor: C.primary },
  primaryText: { ...T.bold12, color: C.white },
  outline: { backgroundColor: C.secondary4, borderWidth: 1, borderColor: C.secondary8 },
  outlineText: { ...T.bold12, color: C.gray66 },
  deny: { minHeight: 44, alignItems: "center", justifyContent: "center" },
  denyText: { ...T.body12, color: C.gray66 },
});
