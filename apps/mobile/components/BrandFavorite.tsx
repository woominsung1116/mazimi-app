import React, { useRef } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { fig } from "@/constants/theme";
import { api, ApiRequestError, type ProgramBrand } from "@/lib/api";
import { useAuthStore } from "@/store/auth";
import { useLoginPrompt } from "./LoginPromptDialog";
import { useMemberAction } from "./MemberAction";
import { FigmaIcon } from "./FigmaUI";
import { MiniBenefit } from "./Discovery";
import Text from "./Text";
import Tappable from "./Tappable";

type Brand = Pick<ProgramBrand, "id" | "name">;
export function BrandFavorite({ brand, listing = false }: { brand: Brand; listing?: boolean }) {
  const router = useRouter();
  const login = useLoginPrompt();
  const owner = useAuthStore(state => state.user?.id);
  const client = useQueryClient();
  const key = ["brand-favorite", owner, brand.id];
  const guard = useRef(false);
  const state = useQuery({
    queryKey: key, queryFn: () => api.getBrandFavorite(brand.id), enabled: !!owner, retry: false,
  });
  const active = state.data?.favorite ?? false;
  const change = useMutation({
    mutationFn: (value: boolean) => api.setBrandFavorite(brand.id, value),
    onSuccess: data => {
      if (useAuthStore.getState().user?.id !== owner) return;
      client.setQueryData(key, data);
      member.say(data.favorite ? "브랜드를 즐겨찾기에 추가했어요. 알림 설정은 그대로예요." : "브랜드 즐겨찾기를 해제했어요.");
    },
    onError: () => {
      if (useAuthStore.getState().user?.id !== owner) return;
      void state.refetch();
      member.say("브랜드 즐겨찾기를 변경하지 못했어요. 다시 시도해 주세요.");
    },
    onSettled: () => { guard.current = false; },
  });
  const member = useMemberAction({ favorite: {
    ready: !!owner && !state.isPending,
    run: () => {
      if (guard.current || !owner || useAuthStore.getState().user?.id !== owner) return;
      if (!state.data || state.isError) { void state.refetch(); return; }
      guard.current = true;
      change.mutate(!active);
    },
  } });
  const loading = change.isPending || member.waiting === "favorite" || (!!owner && state.isPending);
  const label = loading ? "확인 중" : state.isError ? "다시 확인" : active ? "즐겨찾기 해제" : "브랜드 즐겨찾기";
  const unsupported = state.error instanceof ApiRequestError && [404, 405].includes(state.error.status);
  return <View>
    <View style={s.row}>
      {listing ? <View style={s.info}>
        <Text style={s.title}>브랜드 즐겨찾기</Text><Text style={s.subtitle}>알림 설정은 바뀌지 않아요.</Text>
      </View> : <Tappable accessibilityRole="button" accessibilityLabel={`${brand.name}의 다른 혜택 보기`} style={s.link}
        onPress={() => router.push({ pathname: "/brand-benefits", params: { id: brand.id } })}>
        <View style={s.info}><Text style={s.title} numberOfLines={2}>{brand.name}</Text><Text style={s.subtitle}>다른 혜택 보기</Text></View>
        <FigmaIcon name="arrow" size={13} color={C.gray99} />
      </Tappable>}
      {!unsupported && <Tappable accessibilityRole="button" accessibilityState={{ selected: active, disabled: loading }}
        disabled={loading} style={[s.favorite, active && s.active]} onPress={() => member.run("favorite", () => login.prompt("로그인하면 이 브랜드를 즐겨찾기에 추가할 수 있어요."))}>
        <FigmaIcon name={active ? "checkCircle" : "bookmarkMono"} color={active ? C.deepGreen : C.gray66} size={17} />
        <Text style={[s.label, active && s.activeText]}>{label}</Text>
      </Tappable>}
    </View>
    {login.dialog}{member.toastElement}
  </View>;
}

export function OtherBrandBenefits({ brand, exclude }: { brand: Brand; exclude: string }) {
  const list = useQuery({
    queryKey: ["programs", "brand-more", brand.id], queryFn: ({ signal }) => api.getPrograms({ brand_id: brand.id, per_page: 3 }, signal),
  });
  const rows = list.data?.items.filter(item => item.id !== exclude).slice(0, 2);
  if (!rows?.length) return null;
  return <View style={s.others}>
    <Text style={s.heading}>{brand.name}의 다른 혜택</Text>
    {rows.map(item => <MiniBenefit item={item} key={item.id} />)}
  </View>;
}
const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  row: { flexDirection: "row", gap: 12, alignItems: "center", paddingVertical: 13, borderTopWidth: 1, borderBottomWidth: 1, borderColor: C.grayF1 },
  link: { flex: 1, flexDirection: "row", alignItems: "center", gap: 6, minHeight: 44 },
  info: { flex: 1, gap: 2 },
  title: { ...T.bold14, color: C.black },
  subtitle: { ...T.body12, color: C.gray66 },
  favorite: { flexDirection: "row", alignItems: "center", justifyContent: "center", paddingHorizontal: 12, minHeight: 40, gap: 5, borderRadius: 12, borderColor: C.grayE8, borderWidth: 1 },
  active: { backgroundColor: C.secondary8, borderColor: C.secondary32 },
  label: { ...T.semibold12, color: C.gray66 }, activeText: { color: C.deepGreen },
  others: { paddingHorizontal: 16, paddingTop: 22, paddingBottom: 10, borderTopWidth: 1, borderTopColor: C.grayF1 },
  heading: { ...T.bold16, color: C.black, marginBottom: 4 },
});
