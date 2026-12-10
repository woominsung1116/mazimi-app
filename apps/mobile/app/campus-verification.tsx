import React from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import Text from "@/components/Text";
import NonMemberState from "@/components/NonMemberState";
import CampusVerificationForm, { campusVerificationKey } from "@/components/CampusVerificationForm";
import { EmptyState, MenuRow, ScreenHeader, ui } from "@/components/FigmaUI";
import { fig } from "@/constants/theme";
import { api, type CampusSchoolType } from "@/lib/api";
import { useAuthStore } from "@/store/auth";

const typeLabel = (type: CampusSchoolType) => type === "graduate" ? "대학원" : "대학";

/** Figma 15 대학 인증 및 상태 172:740; with no school yet, 16 대학 인증 입력 172:759. A rejected request (not in the design) is named until the next request. */
export default function CampusVerificationScreen() {
  const router = useRouter();
  const user = useAuthStore(s => s.user);
  const status = useQuery({ queryKey: campusVerificationKey(user?.id), queryFn: api.getCampusVerification, enabled: !!user });
  const verified = status.data?.verified, pending = status.data?.pending, rejected = status.data?.rejected;
  return <View style={ui.screen}><ScreenHeader title="대학 인증" left />
    {!user ? <NonMemberState /> : !status.data ? <EmptyState loading={status.isLoading} title={status.isError ? "대학 인증 정보를 불러오지 못했어요" : "정보를 불러오고 있어요"} action={status.isError ? "다시 시도" : undefined} onAction={() => void status.refetch()} />
      : !verified && !pending ? <CampusVerificationForm later title="학교를 인증해 주세요" description={rejected ? `${rejected.school_name} 인증 요청은 확인되지 않았어요. 학교 이름과 교육 과정을 확인하고 다시 요청해 주세요.` : "대학을 인증하면 대학생 대상 혜택과 소속 대학에서 제공하는 혜택을 확인하고 신청할 수 있어요."} onDone={() => {}} />
      : <ScrollView contentContainerStyle={ui.accountContent}>
        {verified && <View style={ui.mintCard} accessible accessibilityLabel={`${verified.school_name}, ${typeLabel(verified.school_type)}, 인증 완료`}>
          <View style={ui.mintCardRow}><Text style={s.school}>{verified.school_name}</Text><Text style={s.done}>인증 완료</Text></View>
          <Text style={ui.mintCardCaption}>{typeLabel(verified.school_type)}</Text>
        </View>}
        <MenuRow label="학교 변경 및 재인증" onPress={() => router.push("/campus-change")} />
        {pending && <View style={ui.mintCard} accessible accessibilityLabel={`${verified ? "새 학교 인증 요청" : "학교 인증 요청"}, ${pending.school_name}, 확인 중`}>
          <Text style={s.cardTitle}>{verified ? "새 학교 인증 요청" : "학교 인증 요청"}</Text>
          <View style={ui.mintCardRow}><Text style={s.school}>{pending.school_name}</Text><Text style={s.checking}>확인 중</Text></View>
          <Text style={ui.mintCardCaption}>{verified ? "확인이 끝나면 새 학교 정보가 반영돼요." : "확인이 끝나면 학교 정보가 반영돼요."}</Text>
        </View>}
        {rejected && <View style={ui.mintCard} accessible accessibilityLabel={`새 학교 인증 요청, ${rejected.school_name}, 확인되지 않음`}>
          <Text style={s.cardTitle}>새 학교 인증 요청</Text>
          <View style={ui.mintCardRow}><Text style={s.school}>{rejected.school_name}</Text><Text style={s.checking}>확인되지 않음</Text></View>
          <Text style={ui.mintCardCaption}>학교 이름과 교육 과정을 확인하고 다시 요청해 주세요.</Text>
        </View>}
      </ScrollView>}
  </View>;
}

// 172:745 verified card, 172:753 pending card
const s = StyleSheet.create({
  school: { flexShrink: 1, ...fig.text.body13, color: fig.color.ink },
  done: { ...fig.text.bold13, color: fig.color.deepGreen }, checking: { ...fig.text.body13, color: fig.color.slate },
  cardTitle: { ...fig.text.bold14, color: fig.color.ink },
});
