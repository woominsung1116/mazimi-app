import React from "react";
import { ActivityIndicator, ScrollView, StyleSheet, View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";
import { MiniBenefit, useNearby } from "@/components/Discovery";
import { EmptyState, ScreenHeader, ui } from "@/components/FigmaUI";
import Text from "@/components/Text";
import Tappable from "@/components/Tappable";
import { api, displayTitle, type ApiProgram, type ProfileInput } from "@/lib/api";
import { discoverable, topicFor } from "@/lib/discovery";
import { useBenefitProfile, useProfileStatus } from "@/lib/useBenefitProfile";
import { useAuthStore } from "@/store/auth";
import { findRegion } from "@/constants/regions";
import { fig } from "@/constants/theme";
import { conditionStatusLabel, type ConditionStatus } from "@/lib/verifiedSections";

const progress = <ActivityIndicator style={{ paddingVertical: 40 }} color={fig.color.primary} accessibilityLabel="다른 혜택 조건 확인 중" />;

function Alternatives({ program, profile, userId }: { program: ApiProgram; profile: ProfileInput; userId: string }) {
  const router = useRouter();
  const filters = { region: profile.region_code, district: profile.city_code || undefined, status: "open", sort: "deadline" };
  const topic = topicFor(displayTitle(program));
  const similar = useNearby(displayTitle(program), { filters }, [program.id]);
  const field = useQuery({
    queryKey: ["programs", "same-field", userId, filters, program.field_category],
    queryFn: ({ signal }) => api.getPrograms({ ...filters, field: program.field_category!, per_page: 32 }, signal),
    enabled: !topic && !!program.field_category, retry: 1,
  });
  const items = topic ? similar.items : (field.data?.items ?? []).filter(item => item.id !== program.id && item.field_category === program.field_category && discoverable(item));
  const ids = items.map(item => item.id);
  // Do not briefly present an unchecked or failed row while the support API
  // is still loading, or when a different profile's cache was invalidated.
  const check = useQuery({
    queryKey: ["recommend", "alternatives", userId, profile, ids],
    queryFn: () => api.getConditionStatuses(ids), enabled: ids.length > 0 && !similar.loading, retry: 1,
  });
  const status = new Map(check.data?.items.map(row => [row.program_id, row.condition_status]));
  const loading = similar.loading || field.isLoading || (ids.length > 0 && check.isPending);
  if (loading) return progress;
  if (similar.error || field.isError || check.isError || ids.some(id => !status.has(id))) {
    return <EmptyState title="다른 혜택의 조건을 확인하지 못했어요" description="연결을 확인한 뒤 다시 시도해 주세요." action="다시 시도" onAction={() => {
      if (similar.error) similar.retry();
      if (field.isError) void field.refetch();
      if (ids.length) void check.refetch();
    }} />;
  }
  const matches = items.filter(p => status.get(p.id)?.status !== "failed").sort((a, b) =>
    Number(status.get(b.id)?.status === "all_met") - Number(status.get(a.id)?.status === "all_met"));
  const label = topic?.label || program.field_label;
  const region = findRegion(profile.region_code)?.label;
  return <View style={s.body}>
    <View style={s.row}>
      {label ? <Text style={s.tag}>{label}</Text> : null}
      {region ? <Text style={[s.tag, { color: C.gray66, backgroundColor: C.grayF7 }]}>{region}</Text> : null}
    </View>
    {!matches.length ? <EmptyState title="조건에 맞는 다른 혜택을 아직 찾지 못했어요" description="확인한 조건이 맞지 않는 혜택은 제외했어요." action="탐색에서 다시 찾기" onAction={() => router.push("/(tabs)/explore")} /> :
      <><Text style={s.heading}>비슷한 혜택 {matches.length}건</Text>
        <Text style={s.text}>조건이 맞지 않는 혜택은 제외했어요. 최종 자격은 각 공고에서 확인해 주세요.</Text>
        {matches.map(item => <View key={item.id} style={s.card}>
          <MiniBenefit item={item} note={checkLabel(status.get(item.id))} />
        </View>)}
      </>}
    <Tappable style={ui.outlineButton} accessibilityRole="button" onPress={() => router.canGoBack() ? router.back() : router.replace(`/programs/${program.id}`)}>
      <Text style={ui.outlineButtonText}>기존 혜택으로 돌아가기</Text>
    </Tappable>
  </View>;
}

function checkLabel(status?: ConditionStatus) {
  if (status?.status === "all_met") return `확인한 조건 ${conditionStatusLabel(status)} · 공고 확인`;
  if (status?.status === "partial") return `${conditionStatusLabel(status)} · 남은 조건 확인 필요`;
  return "확인 필요 · 공고에서 신청 조건을 확인해 주세요";
}
export default function SimilarBenefits() {
  const { programId } = useLocalSearchParams<{ programId: string }>();
  const userId = useAuthStore(s => s.user?.id);
  const profile = useProfileStatus();
  const saved = useBenefitProfile();
  const source = useQuery({ queryKey: ["program", programId], queryFn: () => api.getProgram(programId), enabled: !!programId && !!userId });
  return <View style={ui.screen}>
    <ScreenHeader title="비슷한 혜택" back />
    <ScrollView contentContainerStyle={ui.content}>
      {source.isLoading || profile.state === "loading" ? progress : userId && source.data && profile.state === "found" && saved ?
        <Alternatives key={userId} program={source.data} profile={saved} userId={userId} /> :
        <EmptyState title="혜택과 내 조건을 먼저 확인해 주세요" description="기존 혜택에서 자격 조건을 확인한 뒤 다시 열어 주세요." />}
    </ScrollView>
  </View>;
}
const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  body: { paddingTop: 20, gap: 12 },
  heading: { ...T.bold20, color: C.black },
  text: { ...T.body13, color: C.gray66 },
  row: { flexDirection: "row", gap: 6 },
  tag: { ...T.semibold12, color: "#087B56", backgroundColor: C.secondary8, paddingHorizontal: 10, paddingVertical: 4, borderRadius: 14, overflow: "hidden" },
  card: { paddingHorizontal: 15, borderColor: C.grayF1, borderWidth: 1, borderRadius: 16 },
});
