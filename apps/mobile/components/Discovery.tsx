import React from "react";
import { ActivityIndicator, StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQueries } from "@tanstack/react-query";
import { fig } from "@/constants/theme";
import { categoryStyleOf } from "@/constants/categoryStyle";
import { api, displayTitle, type ApiProgram } from "@/lib/api";
import { noteDetailEntry } from "@/lib/analytics";
import { nearby, suggestions, topicFor } from "@/lib/discovery";
import { CategoryIcon, deadlineLabel, EmptyState, FigmaIcon, ui } from "./FigmaUI";
import MetaLine from "./MetaLine";
import Text from "./Text";
import Tappable from "./Tappable";

type Choose = (text: string) => void;
type Filters = NonNullable<Parameters<typeof api.getPrograms>[0]>;
type Scope = { filters: Filters; school?: { school: string; enrollmentStatus: string } };

export function SearchChoices({ text, items, waiting, error, retry, choose }: {
  text: string; items: ApiProgram[]; waiting: boolean; error: boolean; retry: () => void; choose: Choose;
}) {
  const query = text.trim();
  if (!query) return <Text style={[ui.muted, { paddingVertical: 20 }]}>찾고 싶은 혜택이나 기업명을 입력해 주세요.</Text>;
  if (waiting) return <ActivityIndicator style={s.loader} color={C.primary} accessibilityLabel="추천 검색어 찾는 중" />;
  if (error) return <EmptyState title="추천 검색어를 불러오지 못했어요" description="인터넷 연결을 확인한 후 다시 시도해 주세요." action="다시 시도" onAction={retry} />;
  const rows = suggestions(query, items);
  return <View style={s.choices}>
    <Text style={s.caption}>추천 검색어</Text>
    {rows.length ? rows.map(row => {
      const index = row.text.toLowerCase().indexOf(query.toLowerCase());
      return <Tappable key={row.text} style={s.choice} accessibilityRole="button" onPress={() => choose(row.text)}>
        <View style={s.icon}><FigmaIcon name={row.kind === "목적" ? "repeat" : "searchMono"} size={16} color={C.gray66} /></View>
        <Text numberOfLines={2} style={s.label}>{index < 0 ? row.text : <>{row.text.slice(0, index)}<Text style={s.match}>{row.text.slice(index, index + query.length)}</Text>{row.text.slice(index + query.length)}</>}</Text>
        <Text style={s.caption}>{row.kind}</Text><FigmaIcon name="arrow" size={13} rotate={-45} color={C.gray99} />
      </Tappable>;
    }) : <EmptyState title="추천 검색어가 없어요" description="입력한 단어로 직접 검색해 보세요." />}
    <Tappable style={s.choice} accessibilityRole="button" onPress={() => choose(query)}>
      <View style={s.icon}><FigmaIcon name="searchMono" color={C.primary} /></View>
      <Text style={s.label} numberOfLines={2}>‘{query}’ 검색</Text><FigmaIcon name="arrow" size={15} color={C.primary} />
    </Tappable>
  </View>;
}

// Every secondary lookup keeps the current district, category and campus.
// Results are never added to the main list's total or its page cursor.
export function useNearby(text: string, { filters, school }: Scope, excluded: string[]) {
  const topic = topicFor(text);
  const pages = useQueries({ queries: (topic?.queries ?? []).map(q => {
    const scope = { ...filters, q, page: 1, per_page: 16 };
    return {
      queryKey: ["programs", "nearby", scope, school],
      queryFn: ({ signal }: { signal: AbortSignal }) => school
        ? api.getCampusPrograms(school.school, school.enrollmentStatus, q, 1, signal)
        : api.getPrograms(scope, signal),
      retry: 1, staleTime: 30_000,
    };
  }) });
  return {
    ...nearby(text, pages.map(p => p.data?.items ?? []), new Set(excluded)), topic,
    loading: pages.some(p => p.isLoading), error: pages.some(p => p.isError || p.isPaused),
    retry: () => { for (const page of pages) void page.refetch(); },
  };
}

export function MiniBenefit({ item, note, onOpen }: { item: ApiProgram; note?: string; onOpen?: () => void }) {
  const router = useRouter();
  return <Tappable accessibilityRole="button" style={s.mini} onPress={() => {
    onOpen?.();
    noteDetailEntry("recommendation", item.id);
    router.push(`/programs/${item.id}`);
  }}>
    <CategoryIcon style={categoryStyleOf(item)} />
    <View style={s.miniBody}>
      <Text numberOfLines={2} style={s.miniTitle}>{displayTitle(item)}</Text>
      <MetaLine provider={item.provider_name || item.company_name} date={deadlineLabel(item)} separator={"\u00a0·\u00a0"} style={s.caption} />
      {note ? <Text style={s.note}>{note}</Text> : null}
    </View>
    <FigmaIcon name="arrow" size={14} color={C.gray99} />
  </Tappable>;
}

export function RelatedBenefits({ filters, school, text, items, choose }: Scope & { text: string; items: ApiProgram[]; choose: Choose }) {
  const related = useNearby(text, { filters, school }, items.map(p => p.id));
  if (!related.topic || !related.terms.length && (!items.length || !related.items.length)) return null;
  return <View style={s.related}>
    <Text style={s.heading}>{items.length ? "이런 혜택도 찾아보세요" : "다른 검색어로 찾아보세요"}</Text>
    {items.length ? <Text style={s.caption}>{related.topic.label}에 도움이 되는 혜택이에요.</Text> : null}
    {items.length && related.items.length ? <View style={s.list}>{related.items.slice(0, 2).map(p => <MiniBenefit item={p} key={p.id} />)}</View> : null}
    <View style={s.chips}>{related.terms.map(t => <Tappable accessibilityRole="button" style={s.chip} key={t} onPress={() => choose(t)}>
      <FigmaIcon name="searchMono" size={14} color={C.gray66} /><Text style={s.term}>{t}</Text>
    </Tappable>)}</View>
  </View>;
}

const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  loader: { paddingVertical: 32 },
  choices: { paddingTop: 6, gap: 6 },
  choice: { minHeight: 54, paddingVertical: 8, flexDirection: "row", alignItems: "center", gap: 10, borderBottomWidth: 1, borderBottomColor: C.grayF1 },
  icon: { width: 32, height: 32, alignItems: "center", justifyContent: "center", borderRadius: 16, backgroundColor: C.grayF7 },
  label: { flex: 1, ...T.body14, color: C.black },
  match: { ...T.bold14, color: C.primary },
  caption: { ...T.body12, color: C.deepGray },
  related: { marginTop: 12, paddingTop: 22, borderTopWidth: 1, borderTopColor: C.grayF1, gap: 6, paddingBottom: 12 },
  heading: { ...T.bold16, color: C.black },
  list: { marginTop: 8, paddingHorizontal: 14, borderWidth: 1, borderColor: C.grayF1, borderRadius: 16 },
  mini: { flexDirection: "row", alignItems: "center", gap: 10, paddingVertical: 13, minHeight: 66 },
  miniBody: { flex: 1, gap: 3 },
  miniTitle: { ...T.bold14, color: C.black },
  note: { ...T.semibold12, color: "#087B56" },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: 8, marginTop: 6 },
  chip: { flexDirection: "row", alignItems: "center", minHeight: 38, paddingHorizontal: 12, borderRadius: 20, backgroundColor: C.grayF7, gap: 6 },
  term: { ...T.semibold12, color: C.gray66 },
});
