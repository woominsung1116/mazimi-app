import React, { useState } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import { notify } from "@/lib/notify";
import NonMemberState from "@/components/NonMemberState";
import { useMemberState } from "@/lib/guest";
import { useRouter } from "expo-router";
import { useIsFocused } from "@react-navigation/native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import Text from "@/components/Text";
import { FigmaToggle, FigmaIcon, ScreenHeader, ui } from "@/components/FigmaUI";
import { fig } from "@/constants/theme";
import { api, type NotificationPreferences } from "@/lib/api";
import { useAuthStore } from "@/store/auth";
import { useVaultDocuments } from "@/lib/vault";
import { PROFILE_LOAD_ERROR, profileStateOf } from "@/lib/useBenefitProfile";
import LockedSection from "@/components/LockedSection";
import { checkPushAfterTurningOn } from "@/lib/pushNotice";
import { replanReminders } from "@/lib/vaultReminders";
import { AI_TRAINING_SETTING, settingsDecision } from "@/lib/aiTrainingConsent";
import AiTrainingConsentDialog, { aiTrainingConsentKey } from "@/components/AiTrainingConsentDialog";
import { districtName, findRegion, hasDistrictChoice } from "@/constants/regions";
import Constants from "expo-constants";
import * as Updates from "expo-updates";

const appVersion = Constants.expoConfig?.version ?? "1.0.0";
// 팀원끼리 APK를 돌려 쓸 때 어떤 빌드와 업데이트인지 확인할 수 있게 한다
const versionDetail = () => [`버전 ${appVersion}`, Updates.updateId ? `업데이트 ${Updates.updateId.slice(0, 8)}` : "기본 번들", Updates.channel ? `채널 ${Updates.channel}` : null].filter(Boolean).join("\n");

export default function ProfileScreen() {
  const router = useRouter();
  const user = useAuthStore(s => s.user);
  // Only a guest sees the guest view; a restoring member sees loading, an unconfirmed one the retry state.
  const memberState = useMemberState();
  const client = useQueryClient();
  const profile = useQuery({ queryKey: ["profile", "me", user?.id], queryFn: api.getProfile, enabled: !!user });
  const saved = useQuery({ queryKey: ["saved", user?.id], queryFn: api.getSaved, enabled: !!user });
  const applications = useQuery({ queryKey: ["applications", user?.id], queryFn: api.getMyApplications, enabled: !!user });
  const preferences = useQuery({ queryKey: ["notification-preferences", user?.id], queryFn: api.getNotificationPreferences, enabled: !!user });
  const documents = useVaultDocuments();
  const update = useMutation({ mutationFn: api.saveNotificationPreferences, onSuccess: data => client.setQueryData(["notification-preferences", user?.id], data), onError: () => notify("설정을 저장하지 못했어요", "연결을 확인하고 다시 시도해 주세요.") });
  // AI 비서 학습 데이터 활용: the account's 학습 동의, changeable any time (policy decision 2026-12-09 §3.2).
  // Turning it on shows the same consent popup and grants only on 허용하기 (any other answer leaves it
  // as it was); turning it off withdraws at once.
  const consent = useQuery({ queryKey: aiTrainingConsentKey(user?.id), queryFn: ({ signal }) => api.getAiTrainingConsent(signal), enabled: !!user });
  const saveConsent = useMutation({ mutationFn: api.saveAiTrainingConsent, onSuccess: data => client.setQueryData(aiTrainingConsentKey(user?.id), data), onError: () => notify("설정을 저장하지 못했어요", "연결을 확인하고 다시 시도해 주세요.") });
  const [askConsent, setAskConsent] = useState(false);
  const focused = useIsFocused();
  const p = profile.data?.profile;
  const residence = p ? [findRegion(p.region_code ?? "")?.label, hasDistrictChoice(p.region_code ?? "") && districtName(p.region_code ?? "", p.city_code)].filter(Boolean).join(" ") : "";
  const conditionCount = p ? [p.birth_year, p.region_code, p.enrollment_status, p.employment_status, p.income_bracket].filter(v => v != null && v !== "").length : 0;
  // Only a read that answered "no conditions" says so; a failed one offers the retry.
  const profileState = profileStateOf(profile);
  // 서버에 조건이 없으면 처음 입력하는 단계별 온보딩으로 보낸다
  const edit = () => router.push(profileState === "none" ? "/onboarding?mode=edit" : "/profile-edit");
  // A setting that could not be read is neither on nor off.
  const setting = (label: string, query: { isError: boolean; data?: unknown; refetch: () => unknown }, toggle: React.ReactNode) => <View key={label} style={[s.row, s.toggleRow]}><Text style={s.label}>{label}</Text>{query.isError && !query.data ? <Pressable accessibilityRole="button" accessibilityLabel={`${label}, 설정을 불러오지 못했어요. 다시 시도`} hitSlop={12} onPress={() => void query.refetch()}><Text style={ui.muted}>다시 시도</Text></Pressable> : toggle}</View>;
  // Figma rows 166:1397 (chevron, GrayF7 line), 166:1389 / 173:710 (내 정보: no line) and 166:1422 (버전 정보: value, no chevron).
  const row = (label: string, onPress: () => void, value?: string, version = false, line = true) => <Pressable key={label} accessibilityRole="button" style={({ pressed }) => [s.row, !line && s.noLine, pressed && s.pressed]} onPress={onPress}><Text style={s.label}>{label}</Text>{value && <Text style={version ? s.version : ui.muted}>{value}</Text>}{!version && <FigmaIcon name="arrow" size={16} color={fig.color.grayE8} />}</Pressable>;
  return <View style={ui.screen}><ScreenHeader /><ScrollView showsVerticalScrollIndicator={false} contentContainerStyle={{ paddingBottom: 24 }}>
    {user ? <View style={s.profile}>
      {/* 179:900: enough for recommendations (4+ conditions), else the same row asks for more and opens 내 정보 수정 */}
      {profileState === "loading" ? <View style={s.status} /> : profileState === "error" ? <Pressable accessibilityRole="button" onPress={() => void profile.refetch()} hitSlop={{ top: 13, bottom: 13 }} style={s.status}><View style={s.statusOpen} /><Text style={[s.statusText, { color: fig.color.deepGray }]}>{PROFILE_LOAD_ERROR}</Text></Pressable> : conditionCount >= 4 ? <View style={s.status}><View style={s.statusDone}><FigmaIcon name="check" size={12} color={fig.color.white} /></View><Text style={[s.statusText, { color: fig.color.deepGreen }]}>추천에 필요한 정보 입력 완료</Text></View>
        : <Pressable accessibilityRole="button" onPress={edit} hitSlop={{ top: 13, bottom: 13 }} style={s.status}><View style={s.statusOpen} /><Text style={[s.statusText, { color: fig.color.deepGray }]}>추천에 필요한 정보를 더 입력해 주세요</Text></Pressable>}
      <Pressable onPress={edit} style={[ui.row, { marginTop: 4, marginBottom: 16 }]} accessibilityRole="button"><Text style={s.hello}>안녕하세요, <Text style={s.name}>{p?.nickname || "마지미 회원"} 님</Text></Text><View style={s.setting}><FigmaIcon name="setting" size={10} color={fig.color.deepGray} /></View></Pressable>
      <View style={s.stats}>{[{ label: "관심 혜택", count: saved.data?.items.length, path: "/manage?from=profile" }, { label: "신청 이력", count: applications.data?.total, path: "/applications" }, { label: "서류 보관함", count: documents.length, path: "/vault" }].map((item, i) => <Pressable key={item.label} onPress={() => router.push(item.path as "/manage")} style={s.stat} accessibilityRole="button"><Text style={[s.count, i === 0 && { color: fig.color.secondary }]}>{item.count ?? "—"}</Text><Text style={s.statLabel}>{item.label}</Text></Pressable>).flatMap((cell, i) => i ? [<View key={`d${i}`} style={s.statDivider} />, cell] : [cell])}</View>
    </View> : memberState !== "guest" ? <NonMemberState /> : <View style={s.profile}>
      {/* 비회원에게 임시 이름(익명 번호 등)을 붙이지 않는다. 기기에 남기는 정보도 없다 */}
      <Text style={s.greeting}>안녕하세요, 마지미예요</Text>
      <Text style={[ui.muted, { marginTop: 4, marginBottom: 16 }]}>로그인하면 관심 혜택과 신청 이력, 내 서류를 모아볼 수 있어요.</Text>
      <LockedSection message="관심 혜택 · 신청 이력 · 서류 보관함" minHeight={150}>
        <View style={[s.stats, { borderWidth: 0 }]}>{["관심 혜택", "신청 이력", "서류 보관함"].map((label, i) => <View key={label} style={[s.stat, i > 0 && { borderLeftWidth: 1, borderLeftColor: fig.color.grayF1 }]}><Text style={s.count}>—</Text><Text style={s.statLabel}>{label}</Text></View>)}</View>
      </LockedSection>
    </View>}
    <View style={s.divider} />
    {/* 166:1386 내 정보: 내 정보 수정 and 계정 관리 (로그인, 동의, 로그아웃과 회원 탈퇴) */}
    {user ? <View style={s.section}><Text style={s.heading}>내 정보</Text>{row("내 정보 수정", edit, residence || undefined, false, false)}{row("계정 관리", () => router.push("/account-settings"), undefined, false, false)}</View>
      : null}
    {/* 166:1401 설정: the alert toggles and AI 비서 학습 데이터 활용 (no line), members only.
        새 혜택 알림 (migration 20261208000003) and 내 정보 변경 알림 are not offered: nothing sends them. */}
    {user && <View style={s.section}><Text style={s.heading}>설정</Text>
      {([{ key: "deadline", label: "마감 임박 알림" }] as const).map(item => setting(item.label, preferences, <FigmaToggle accessibilityLabel={item.label} value={preferences.data?.[item.key] ?? false} disabled={!preferences.data || update.isPending} onValueChange={value => { if (preferences.data) update.mutate({ ...preferences.data, [item.key]: value } as NotificationPreferences, { onSuccess: () => { if (value) void checkPushAfterTurningOn(); replanReminders(user.id, null); } }); }} />))}
      {setting(AI_TRAINING_SETTING, consent, <FigmaToggle accessibilityLabel={AI_TRAINING_SETTING} value={consent.data?.training ?? false} disabled={!consent.data?.available || saveConsent.isPending} onValueChange={value => value ? setAskConsent(true) : saveConsent.mutate(settingsDecision(false))} />)}
    </View>}
    {/* 166:1394 고객 센터: FAQ. 문의하기 waits for a real support channel (help: none runs today). */}
    <View style={s.section}><Text style={s.heading}>고객 센터</Text>{row("자주 묻는 질문", () => router.push("/help"))}</View>
    {/* 166:1419 약관 및 정책: 버전 정보, 약관. */}
    <View style={s.section}><Text style={s.heading}>약관 및 정책</Text>{row("버전 정보", () => notify("마지미", versionDetail()), `v ${appVersion}`, true)}
      {row("이용약관", () => router.push("/terms"))}{row("개인정보처리방침", () => router.push("/privacy-policy"))}
    </View>
    {user && <AiTrainingConsentDialog visible={askConsent && focused} onChoose={choice => { setAskConsent(false); if (choice === "allow") saveConsent.mutate(settingsDecision(true)); }} onDetail={() => router.push("/ai-training-consent")} />}
  </ScrollView></View>;
}
// Figma 05 마이페이지 166:1359
// Figma rows 32026:3609: 20px text, 12px to the GrayF7 line, 12px to the next row. The 12px above
// the text is padding (not margin) so each row is a 44px target; the heading gives up the same 12px.
const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  profile: { paddingHorizontal: 16, paddingTop: 24 },
  status: { minHeight: 18, flexDirection: "row", alignItems: "center", gap: 5, alignSelf: "flex-start" }, // 179:900
  statusDone: { width: 14, height: 14, borderRadius: 7, padding: 2, backgroundColor: C.deepGreen, alignItems: "center", justifyContent: "center" },
  statusOpen: { width: 14, height: 14, borderRadius: 7, borderWidth: 1, borderColor: C.deepGray },
  statusText: { ...T.bold12 },
  hello: { ...T.bold18, fontWeight: "300", color: C.deepGray }, name: { fontWeight: "700", color: C.black },
  setting: { width: 18, height: 18, borderRadius: 10, padding: 4, backgroundColor: C.secondary4, borderWidth: 1, borderColor: C.secondary4, alignItems: "center", justifyContent: "center" }, // 166:1370
  stats: { minHeight: 68, borderRadius: 16, borderWidth: 1, borderColor: C.secondary4, backgroundColor: C.secondary4, flexDirection: "row", alignItems: "center", boxShadow: "inset 0px 1px 1px 0px #FFFFFF33" }, // 32026:3576
  stat: { flex: 1, alignItems: "center", gap: 4, paddingVertical: 10, paddingHorizontal: 16 }, statDivider: { width: 1, height: 16, backgroundColor: C.grayF1 },
  count: { ...T.bold16, color: C.black }, statLabel: { ...T.body11, color: C.deepGray },
  divider: { height: 4, backgroundColor: C.grayF7, marginTop: 16 }, // bottom stroke of 32026:3564
  section: { paddingTop: 16 }, heading: { paddingHorizontal: 16, ...T.bold16, color: C.black, marginBottom: 4 },
  row: { minHeight: 44, flexDirection: "row", alignItems: "center", paddingHorizontal: 16, paddingVertical: 12, gap: 8, borderBottomWidth: 1, borderBottomColor: C.grayF7 },
  label: { flex: 1, ...T.body13, color: C.black }, version: { ...T.body13, color: C.gray67 }, pressed: { backgroundColor: C.secondary4 },
  toggleRow: { borderBottomWidth: 0 }, noLine: { borderBottomWidth: 0 },
  greeting: { ...T.bold18, color: C.black },
});
