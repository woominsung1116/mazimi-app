import React from "react";
import { ActivityIndicator, ScrollView, View } from "react-native";
import { useLocalSearchParams } from "expo-router";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { BenefitCard, EmptyState, ScreenHeader, ui } from "@/components/FigmaUI";
import { BrandFavorite } from "@/components/BrandFavorite";
import Text from "@/components/Text";
import Tappable from "@/components/Tappable";
import { fig } from "@/constants/theme";
import { api } from "@/lib/api";
import { useBenefitProfile } from "@/lib/useBenefitProfile";
import { useConditionStatuses } from "@/lib/catalogue";
import { statusEligibility } from "@/lib/verifiedSections";
import { useAuthStore } from "@/store/auth";

export default function BrandBenefits() {
  const { id } = useLocalSearchParams<{ id: string }>();
  const profile = useBenefitProfile();
  const owner = useAuthStore(s => s.user?.id);
  const brand = useQuery({ queryKey: ["brand", id], queryFn: () => api.getBrand(id), enabled: !!id, retry: false });
  const list = useInfiniteQuery({
    queryKey: ["programs", "brand", id, owner], initialPageParam: 1,
    queryFn: ({ pageParam, signal }) => api.getPrograms({ brand_id: id, page: pageParam, sort: "deadline" }, signal),
    getNextPageParam: last => last.has_next ? last.page + 1 : undefined, enabled: !!id,
  });
  const items = [...new Map(list.data?.pages.flatMap(p => p.items).map(p => [p.id, p])).values()];
  const checks = useConditionStatuses(profile, items.map(p => p.id));
  return <View style={ui.screen}>
    <ScreenHeader title="브랜드 혜택" back />
    <ScrollView contentContainerStyle={[ui.content, { paddingTop: 18 }]}>
      {brand.isLoading || list.isLoading ? <ActivityIndicator color={fig.color.primary} /> :
        !brand.data || !list.data ? <EmptyState title="브랜드 혜택을 불러오지 못했어요" action="다시 시도" onAction={() => { void brand.refetch(); void list.refetch(); }} /> :
        <>
          <Text style={[fig.text.bold20, { color: fig.color.black, marginBottom: 12 }]}>{brand.data.name}</Text>
          <BrandFavorite brand={brand.data} listing />
          <Text style={[fig.text.bold12, { marginVertical: 14 }]}>공개 혜택 {list.data.pages[0].total}건</Text>
          {items.map(item => <BenefitCard key={item.id} program={item} eligibility={statusEligibility(checks?.statuses.get(item.id)?.condition_status)} />)}
          {!items.length && <EmptyState title="지금은 공개된 혜택이 없어요" />}
          {list.hasNextPage && <Tappable accessibilityRole="button" style={ui.outlineButton} disabled={list.isFetchingNextPage} onPress={() => void list.fetchNextPage()}>
            <Text style={ui.outlineButtonText}>{list.isFetchingNextPage ? "확인 중" : list.isFetchNextPageError ? "다시 시도" : "혜택 더 보기"}</Text>
          </Tappable>}
        </>}
    </ScrollView>
  </View>;
}
