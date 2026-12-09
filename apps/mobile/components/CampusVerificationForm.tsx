import React, { useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import Text from "./Text";
import Tappable from "./Tappable";
import SchoolPicker from "./SchoolPicker";
import { ui } from "./FigmaUI";
import { fig } from "@/constants/theme";
import { api, type CampusSchoolType } from "@/lib/api";
import { notify } from "@/lib/notify";
import { useAuthStore } from "@/store/auth";

export const campusVerificationKey = (userId: string | undefined) => ["campus-verification", userId];

// EnrollmentPicker's 과정 choices (school_type university | graduate)
const SCHOOL_TYPES: { label: string; value: CampusSchoolType }[] = [{ label: "대학 (전문대 포함)", value: "university" }, { label: "대학원", value: "graduate" }];

/** 16 대학 인증 입력 172:759 and 17 학교 변경 및 재인증 172:779: school, course, 인증 시작 (a request the operator reviews). */
export default function CampusVerificationForm({ title, description, onDone, later = false }: { title: string; description: string; onDone: () => void; later?: boolean }) {
  const router = useRouter();
  const user = useAuthStore(s => s.user);
  const client = useQueryClient();
  const [school, setSchool] = useState("");
  const [type, setType] = useState<CampusSchoolType | "">("");
  const start = useMutation({
    mutationFn: () => api.requestCampusVerification(school, type as CampusSchoolType),
    onSuccess: data => { client.setQueryData(campusVerificationKey(user?.id), data); onDone(); },
    onError: () => notify("인증을 요청하지 못했어요", "잠시 후 다시 시도해 주세요."),
  });
  const ready = !!school && !!type && !start.isPending;
  return <ScrollView contentContainerStyle={ui.accountContent} keyboardShouldPersistTaps="handled">
    <Text style={ui.pageTitle} accessibilityRole="header">{title}</Text>
    <Text style={ui.pageDescription}>{description}</Text>
    <Text style={ui.fieldLabel}>대학 이름</Text>
    <SchoolPicker value={school} onChange={setSchool} field={open => <Tappable accessibilityRole="button" accessibilityLabel={school ? `대학 이름, ${school}` : "학교 이름 검색"} onPress={open} style={f.search}><Text style={[f.searchText, !!school && { color: fig.color.ink }]} numberOfLines={1}>{school || "학교 이름 검색"}</Text></Tappable>} />
    <Text style={ui.fieldLabel}>교육 과정</Text>
    <View style={f.choices} accessibilityRole="radiogroup" accessibilityLabel="교육 과정">
      {SCHOOL_TYPES.map(option => { const selected = type === option.value; return <Tappable key={option.value} accessibilityRole="radio" accessibilityState={{ checked: selected }} onPress={() => setType(option.value)} style={[ui.outlineAction, f.choice, selected && f.choiceSelected]}><Text style={[ui.outlineActionText, selected && { color: fig.color.deepGreen }]}>{option.label}</Text></Tappable>; })}
    </View>
    <Tappable accessibilityRole="button" accessibilityState={{ disabled: !ready, busy: start.isPending }} disabled={!ready} onPress={() => start.mutate()} style={[ui.primaryAction, !ready && f.disabled]}><Text style={ui.primaryActionText}>인증 시작</Text></Tappable>
    {later && <Tappable accessibilityRole="button" onPress={() => router.canGoBack() ? router.back() : router.replace("/account-settings")} style={ui.outlineAction}><Text style={ui.outlineActionText}>나중에 인증하기</Text></Tappable>}
  </ScrollView>;
}

// 172:767 search field, 172:770 course buttons
const f = StyleSheet.create({
  search: { minHeight: 46, borderRadius: 14, backgroundColor: fig.color.mintFill, paddingHorizontal: 14, paddingVertical: 13, justifyContent: "center" },
  searchText: { ...fig.text.body13, color: fig.color.slate },
  choices: { flexDirection: "row", gap: 9 },
  choice: { flex: 1 },
  choiceSelected: { borderColor: fig.color.deepGreen },
  disabled: { backgroundColor: fig.color.grayE1, borderColor: fig.color.grayE1 },
});
