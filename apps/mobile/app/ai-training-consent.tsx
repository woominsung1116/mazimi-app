import React from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import Text, { ReadingText } from "@/components/Text";
import { BulletRow, ScreenHeader, ui } from "@/components/FigmaUI";
import { fig } from "@/constants/theme";
import { AI_TRAINING_SETTING_PLACE, TRAINING_FILE_PLACE, TRAINING_FILE_REMOVAL } from "@/lib/aiTrainingConsent";

// 개인정보 활용 상세 안내 for AI 비서 대화 학습 동의 (policy decision 2026-12-09 §3.3), opened from
// the consent popup. Items follow what the export prints (crates/api/src/training_export.rs: FIELDS,
// masking with assistant_provider::redact_question); its tests hold these statements to the output.
const SECTIONS: { title: string; items: string[] }[] = [
  { title: "처리 목적", items: ["AI 비서 모델 학습: 비서의 AI 모델을 다시 학습시켜 요청을 더 정확히 이해하게 하는 데 씁니다.", "답변 품질 점검과 오류 분석: 비서가 틀리게 답하거나 처리하지 못한 대화를 찾아 고치는 데 씁니다. 이 두 가지 목적 밖으로는 쓰지 않습니다."] },
  {
    title: "처리 항목",
    items: [
      "동의한 뒤에 나눈 AI 비서 대화만 씁니다. 동의 전 대화는 쓰지 않습니다.",
      "요청 문장(최대 300자): 저장할 때 이메일 주소, 링크, 여섯 자리 이상 이어진 숫자(전화번호, 주민등록번호, 계좌번호 등), 아이디, 비밀번호, 인증번호 뒤의 값을 가립니다.",
      "비서의 처리 방식과 계획, 보여 준 카드 종류와 결과, 답변 앞부분 300자, 보고 있던 혜택이 있었는지와 고른 혜택 수, 처리 시각과 걸린 시간",
      "계획과 답변 속 문장도 요청 문장과 같은 방식으로 가립니다. 비서가 프로필 변경으로 처리한 요청은 요청 문장과 답변, 바꾼 값을 빼고 바꾼 항목 이름만 씁니다.",
      "회원 번호는 내보낼 때마다 다른 임의 번호로 바꿉니다. 프로필, 보관 서류, 계정 정보는 포함하지 않습니다.",
    ],
  },
  { title: "보유 기간", items: [`학습 자료 파일은 운영자가 ${TRAINING_FILE_PLACE}에만 보관하고 다른 곳에 복사하지 않으며, 만든 날부터 12개월이 지난 파일은 ${TRAINING_FILE_REMOVAL} 삭제합니다. 대화 기록 자체의 보관 기간은 개인정보처리방침 제3조를 따릅니다.`] },
  { title: "동의를 거부할 권리", items: ["동의하지 않아도 AI 비서의 모든 기능을 똑같이 이용할 수 있으며, 불이익은 없습니다."] },
  {
    title: "철회 방법",
    items: [
      `${AI_TRAINING_SETTING_PLACE}을 끄면 그때부터 대화를 학습에 쓰지 않고, 이미 만든 학습 자료 파일에서도 ${TRAINING_FILE_REMOVAL} 지웁니다. 대화를 지우거나 회원 탈퇴해도 같습니다.`,
      "이미 학습을 마친 AI 모델에서는 반영된 내용을 지우지 못할 수 있습니다.",
    ],
  },
  { title: "외부 AI 업체", items: ["AI 비서는 운영자가 직접 운영하는 비공개 모델을 쓰며, 대화 내용을 외부 AI 업체에 보내지 않습니다. 외부 업체의 자체 학습에도 쓰이지 않습니다."] },
];

export default function AiTrainingConsentScreen() {
  return <View style={ui.screen}>
    <ScreenHeader title="개인정보 활용 상세 안내" back />
    <ScrollView contentContainerStyle={[ui.content, s.content]}><ReadingText>
      {SECTIONS.map(section => <View key={section.title} style={s.section}>
        <Text style={s.heading} accessibilityRole="header">{section.title}</Text>
        {section.items.map(item => <BulletRow key={item} style={s.item}>{item}</BulletRow>)}
      </View>)}
    </ReadingText></ScrollView>
  </View>;
}

const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  content: { paddingTop: 16, gap: 20 },
  section: { gap: 8 },
  heading: { ...T.bold14, color: C.black },
  item: { ...T.body13, color: C.gray66 },
});
