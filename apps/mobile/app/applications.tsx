import React, { useState } from "react";
import { RefreshControl, ScrollView, StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { LinearGradient } from "expo-linear-gradient";
import Text from "@/components/Text";
import Tappable from "@/components/Tappable";
import { CategoryIcon, Dropdown, EmptyState, FigmaIcon, ScreenHeader, ui } from "@/components/FigmaUI";
import UndoToast, { useUndoToast } from "@/components/UndoToast";
import NonMemberState from "@/components/NonMemberState";
import { CATEGORY_STYLE, type CategoryCode } from "@/constants/categoryStyle";
import { FIELD_LABELS, PROVIDER_TABS } from "@/constants/fields";
import { fig } from "@/constants/theme";
import { api, type ApplicationDetail, type ApplicationListResponse } from "@/lib/api";
import { deadlineLabel } from "@/lib/deadline";
import { documentStatus } from "@/lib/detailStatus";
import { notify } from "@/lib/notify";
import { useVaultDocuments, type StoredDocument } from "@/lib/vault";
import { useAuthStore } from "@/store/auth";
import { bottomGap } from "@/lib/bottomGap";

// 신청 중: the statuses home's resume prompt treats as in progress. 신청 완료: every other record but 관심
// (applied, waiting, received, and abandoned, which is also finished).
const IN_PROGRESS = new Set(["planning", "applying", "submission_unconfirmed"]);
type Tab = "progress" | "done";
type Sort = "latest" | "stage" | "documents";
const SORTS = [{ label: "최신순", value: "latest" }, { label: "진행 단계순", value: "stage" }, { label: "서류 준비율순", value: "documents" }];
// Further along first (crates/core application_procedure labels)
const STAGE_ORDER = ["신청", "서류 준비", "자격 확인", "발견"];

/** Figma 07 신청 이력 166:1451, 23 정렬 175:956, 22 편집 175:890. The status label comes from the server. */
export default function ApplicationsScreen() {
  const router = useRouter(); const user = useAuthStore(s => s.user); const client = useQueryClient();
  const insets = useSafeAreaInsets();
  const query = useQuery({ queryKey: ["applications", user?.id], queryFn: api.getMyApplications, enabled: !!user });
  const vault = useVaultDocuments();
  const [tab, setTab] = useState<Tab>("progress");
  const [sort, setSort] = useState<Sort>("latest");
  const [editing, setEditing] = useState(false);
  const toast = useUndoToast();
  // A hidden record leaves the list at once; the server also drops it from every count.
  const key = ["applications", user?.id];
  const hide = useMutation({
    mutationFn: ({ id, hidden }: { id: string; hidden: boolean }) => api.setApplicationHidden(id, hidden),
    onMutate: async ({ id, hidden }) => {
      if (!hidden) return {};
      await client.cancelQueries({ queryKey: key });
      const previous = client.getQueryData<ApplicationListResponse>(key);
      client.setQueryData<ApplicationListResponse>(key, old => old && { ...old, total: Math.max(0, old.total - 1), items: old.items.filter(item => item.program_id !== id) });
      return { previous };
    },
    onError: (_error, _vars, context) => { if (context?.previous) client.setQueryData(key, context.previous); notify("신청 이력을 바꾸지 못했어요", "잠시 후 다시 시도해 주세요."); },
    onSettled: () => { void client.invalidateQueries({ queryKey: key }); },
  });
  const remove = (item: ApplicationDetail) => {
    hide.mutate({ id: item.program_id, hidden: true });
    toast.show({ text: "신청 이력에서 숨겼어요", undo: () => hide.mutate({ id: item.program_id, hidden: false }) });
  };

  const records = (query.data?.items ?? []).filter(item => item.display_status !== "interested");
  const groups = { progress: records.filter(item => IN_PROGRESS.has(item.display_status)), done: records.filter(item => !IN_PROGRESS.has(item.display_status)) };
  const cards = groups[tab].map(item => ({ item, docs: readiness(item, vault) }));
  const shown = (item: ApplicationDetail) => Date.parse(item.applied_at ?? item.updated_at) || 0;
  const stage = (item: ApplicationDetail) => { const i = STAGE_ORDER.indexOf(item.stage_label ?? ""); return i < 0 ? STAGE_ORDER.length : i; };
  const ratio = (docs: Readiness) => docs.ready === null ? -1 : docs.ready / docs.total;
  const sorted = [...cards].sort((a, b) => (sort === "stage" ? stage(a.item) - stage(b.item) : sort === "documents" ? ratio(b.docs) - ratio(a.docs) : 0) || shown(b.item) - shown(a.item));

  return <View style={ui.screen}><ScreenHeader title="신청 이력" back />
    {!!user && <View style={a.tabs}>{([["progress", "신청 중"], ["done", "신청 완료"]] as const).map(([value, label]) => { const selected = tab === value; return <Tappable key={value} accessibilityRole="tab" accessibilityState={{ selected }} accessibilityLabel={!query.data ? label : `${label} ${groups[value].length}건`} onPress={() => setTab(value)} style={[a.tab, selected && a.tabSelected]}><Text style={selected ? a.tabTextSelected : a.tabText}>{!query.data ? label : `${label} ${groups[value].length}`}</Text></Tappable>; })}</View>}
    {!!user && records.length > 0 && <View style={a.toolbar}>
      <Dropdown accessibilityLabel="정렬" accessibilityValue={{ text: SORTS.find(o => o.value === sort)?.label ?? "" }} options={SORTS} value={sort} onSelect={value => setSort(value as Sort)} style={a.sort}><Text style={a.sortText}>{SORTS.find(o => o.value === sort)?.label}</Text><FigmaIcon name="arrow" size={12} color={fig.color.primary} rotate={90} /></Dropdown>
      <Tappable accessibilityRole="button" accessibilityState={{ selected: editing }} onPress={() => setEditing(e => !e)} style={a.edit}><Text style={a.editText}>{editing ? "완료" : "편집"}</Text></Tappable>
    </View>}
    <ScrollView contentContainerStyle={a.list} refreshControl={<RefreshControl refreshing={query.isRefetching} onRefresh={() => { if (user) void query.refetch(); }} />}>
      {sorted.map(({ item, docs }) => <ApplicationCard key={item.program_id} item={item} docs={docs} done={tab === "done"} editing={editing} onOpen={() => router.push(`/application/${item.program_id}`)} onHide={() => remove(item)} />)}
      {!user ? <NonMemberState title="로그인하고 신청 이력을 모아보세요" /> : query.isLoading ? <EmptyState loading title="신청 이력을 불러오고 있어요" /> : !sorted.length && <EmptyState title={query.isError ? "신청 이력을 불러오지 못했어요" : !records.length ? "아직 신청 이력이 없어요" : tab === "progress" ? "신청 중인 혜택이 없어요" : "신청을 마친 혜택이 없어요"} action={query.isError ? "다시 시도" : "혜택 탐색하기"} onAction={() => { if (query.isError) void query.refetch(); else router.push("/explore"); }} />}
    </ScrollView>
    <UndoToast toast={toast.toast} onHide={toast.hide} style={{ bottom: bottomGap(insets.bottom, 12) + 12 }} />
  </View>;
}

type Readiness = { label: string; ready: number | null; total: number };
/** "n/m 준비" against this device's vault, the detail page's rule (lib/detailStatus); 공고 확인 when no paper can be matched. */
function readiness(item: ApplicationDetail, vault: StoredDocument[]): Readiness {
  const names = item.required_documents ?? [];
  const status = documentStatus(names.map(name => ({ name })), vault);
  return status.count ? { label: status.count, ready: status.rows.filter(row => row.mark === "pass").length, total: names.length } : { label: "공고 확인", ready: null, total: names.length };
}

const isCategory = (code: string | null | undefined): code is CategoryCode => !!code && code in CATEGORY_STYLE;
function categoryLabel(code: CategoryCode): string | null {
  if (code.startsWith("corporate")) return "기업혜택";
  if (code === "campus") return "대학";
  return PROVIDER_TABS.find(tab => tab.value === code)?.label ?? (FIELD_LABELS as Record<string, string>)[code] ?? null;
}

function stageColors(label: string): { backgroundColor: string; color: string } {
  if (label === "자격 확인") return { backgroundColor: fig.color.stageCheck, color: fig.color.stageCheckText };
  if (label === "서류 준비") return { backgroundColor: fig.color.stagePrep, color: fig.color.stagePrepText };
  return { backgroundColor: fig.color.badgeGray, color: fig.color.gray66 };
}

function ApplicationCard({ item, docs, done, editing, onOpen, onHide }: { item: ApplicationDetail; docs: Readiness; done: boolean; editing: boolean; onOpen: () => void; onHide: () => void }) {
  const code = isCategory(item.category) ? item.category : "default";
  const style = CATEGORY_STYLE[code];
  const chip = code === "default" ? null : categoryLabel(code);
  // 신청 완료 cards say where the record ended (신청 완료, 결과 대기, 포기); 신청 중 cards the current step.
  const stageLabel = (done ? item.display_label : item.stage_label ?? item.display_label) || item.display_label;
  const place = item.region_label ?? item.provider_name;
  // 숨기기 버튼은 카드 밖: 카드 안에 두면 iOS VoiceOver가 카드 하나로 묶어 닿지 못한다
  return <View><Tappable accessibilityRole="button" accessibilityLabel={`${item.program_title}, ${stageLabel}`} onPress={onOpen} style={[ui.benefitCard, { marginBottom: 0 }]}>
    <View style={a.top}>
      <View style={a.head}>
        <CategoryIcon style={style} />
        <View style={{ flex: 1, gap: 2 }}>
          <View style={ui.cardTitleRow}><Text style={a.title} numberOfLines={2}>{item.program_title}</Text>{chip && <View style={[a.badge, { backgroundColor: style.tile }]}><Text style={[a.badgeText, { color: style.accent }]}>{chip}</Text></View>}</View>
          <View style={a.meta}>{place ? <Text style={a.metaText} numberOfLines={1}>{place}</Text> : null}{item.deadline ? <Text style={a.metaText}>{deadlineLabel({ effective_deadline: item.deadline, application_start_at: item.application_start_at, program_status: item.program_status })}</Text> : null}</View>
        </View>
      </View>
    </View>
    <View style={a.footer}>
      <View style={[a.cell, { paddingLeft: 0 }]}><Text style={a.cellLabel}>진행 단계</Text><View style={[a.badge, { backgroundColor: stageColors(stageLabel).backgroundColor }]}><Text style={[a.badgeText, { color: stageColors(stageLabel).color }]}>{stageLabel}</Text></View></View>
      <View style={a.dividerBox}><LinearGradient colors={[fig.color.white, fig.color.unread, fig.color.white]} style={{ width: 1, flex: 1 }} /></View>
      <View style={a.cell}><Text style={a.cellLabel}>서류</Text><View style={[a.badge, { backgroundColor: fig.color.badgeGray }]}><Text style={[a.badgeText, { color: fig.color.gray66 }]}>{docs.label}</Text></View></View>
    </View>
  </Tappable>
    {editing && <Tappable accessibilityRole="button" accessibilityLabel={`${item.program_title} 신청 이력에서 숨기기`} hitSlop={6} onPress={onHide} style={a.hide}><FigmaIcon name="close" size={14} color={fig.color.closeGray} /></Tappable>}
  </View>;
}

// 166:1458 tabs, 173:714 sort and edit row, 166:1464 card
const a = StyleSheet.create({
  tabs: { height: 49, flexDirection: "row", borderBottomWidth: 1, borderBottomColor: fig.color.grayF1, backgroundColor: fig.color.white },
  tab: { flex: 1, minHeight: 48, paddingHorizontal: 4, alignItems: "center", justifyContent: "center", borderBottomWidth: 2, borderBottomColor: "transparent" },
  tabSelected: { borderBottomColor: fig.color.navy },
  tabText: { ...fig.text.body14Loose, color: fig.color.gray66 }, tabTextSelected: { ...fig.text.bold14Loose, color: fig.color.black },
  toolbar: { height: 44, flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingHorizontal: 16 },
  sort: { flexDirection: "row", alignItems: "center", gap: 5, minHeight: 44 }, sortText: { ...fig.text.body12, color: fig.color.ink },
  edit: { minHeight: 44, minWidth: 44, alignItems: "flex-end", justifyContent: "center" }, editText: { ...fig.text.bold14, color: fig.color.ink },
  list: { paddingTop: 16, paddingHorizontal: 16, paddingBottom: 32, gap: 12 },
  top: { paddingBottom: 12, borderBottomWidth: 1, borderBottomColor: fig.color.badgeGray },
  head: { flexDirection: "row", alignItems: "flex-start", gap: 12 },
  title: { flex: 1, ...fig.text.bold15Loose, color: fig.color.title },
  badge: { borderRadius: 8, paddingHorizontal: 8, paddingVertical: 4, alignSelf: "flex-start" },
  badgeText: { ...fig.text.bold11 },
  meta: { flexDirection: "row", alignItems: "center", gap: 6 }, metaText: { flexShrink: 1, ...fig.text.body12, color: fig.color.gray66 },
  footer: { flexDirection: "row", alignItems: "center", minHeight: 44 },
  cell: { flex: 1, flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 4, paddingVertical: 4, paddingHorizontal: 12 },
  cellLabel: { ...fig.text.bold12Tight, color: fig.color.title },
  dividerBox: { alignSelf: "stretch", paddingVertical: 6 },
  hide: { position: "absolute", top: -2, right: 1, width: 32, height: 32, alignItems: "center", justifyContent: "center" },
});
