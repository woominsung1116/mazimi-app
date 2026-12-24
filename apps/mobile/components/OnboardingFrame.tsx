import React, { useCallback, useEffect, useState } from "react";
import { ActivityIndicator, KeyboardAvoidingView, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useFocusEffect, useRouter } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Text from "./Text";
import { FigmaIcon, ui } from "./FigmaUI";
import { colors, fig } from "@/constants/theme";
import { useGuest } from "@/lib/guest";
import { SessionErrorState, useSessionProblem } from "./SessionProblem";
import { bottomGap } from "@/lib/bottomGap";
import { createStepLock } from "@/lib/stepLock";

/** `onBlocked`: called when the person taps 다음 while `disabled` (to show why). Without it a disabled button ignores taps. */
/** `error`: why the last save failed, above the button that was pressed. */
/** `onSkip`: the header's 건너뛰기 (166:1518), only on a step whose every field is optional. */
export default function OnboardingFrame({ title, description, children, next, disabled = false, label = "다음", busy = false, onBlocked, onSkip, error = "" }: { title: string; description: string; children: React.ReactNode; next: () => void; disabled?: boolean; label?: string; busy?: boolean; onBlocked?: () => void; onSkip?: () => void; error?: string }) {
  const insets = useSafeAreaInsets();
  const router = useRouter();
  // 조건 입력은 회원만 한다. 비회원이 링크로 들어오면 로그인 화면으로 보낸다
  // 저장된 로그인이 있는데 서버에 닿지 못했으면 로그인 화면이 아니라 다시 시도를 보여 준다
  const { isGuest } = useGuest();
  const sessionProblem = useSessionProblem();
  const [lock] = useState(createStepLock);
  useFocusEffect(useCallback(() => lock.arrive(performance.now()), [lock]));
  const step = (go: () => void) => { if (lock.tap(performance.now())) go(); };
  useEffect(() => { if (isGuest) router.replace("/login"); }, [isGuest, router]);
  if (isGuest) return <View style={styles.root} />;
  if (sessionProblem) return <View style={[styles.root, { paddingTop: insets.top }]}><SessionErrorState /></View>;
  return <KeyboardAvoidingView behavior="padding" style={[styles.root, { paddingTop: insets.top }]}>
    <View style={styles.header}><Pressable accessibilityRole="button" accessibilityLabel="뒤로 가기" onPress={() => router.canGoBack() ? router.back() : router.replace("/login")} style={ui.iconButton}><FigmaIcon name="back" size={24} color={fig.color.secondary} /></Pressable>{onSkip && <Pressable accessibilityRole="button" accessibilityLabel="건너뛰기" disabled={busy} onPress={() => step(onSkip)} style={styles.skip}><Text style={styles.skipText}>건너뛰기</Text></Pressable>}</View>
    <ScrollView keyboardShouldPersistTaps="handled" showsVerticalScrollIndicator={false} contentContainerStyle={styles.content}>
      <View style={{ gap: 4 }}><Text style={onboardingStyle.title}>{title}</Text><Text style={onboardingStyle.description}>{description}</Text></View>
      {children}
    </ScrollView>
    <View style={[styles.footer, { paddingBottom: footerBottom(insets.bottom) }]}>
      <SaveError text={error} />
      <Pressable accessibilityRole="button" accessibilityState={{ disabled: disabled || busy, busy }} disabled={busy || (disabled && !onBlocked)} onPress={disabled ? onBlocked : () => step(next)} style={({ pressed }) => [styles.button, (disabled || busy) && styles.disabled, pressed && !disabled && styles.pressed]}>{busy ? <ActivityIndicator color={fig.color.white} /> : <Text style={styles.buttonText}>{label}</Text>}</Pressable>
    </View>
  </KeyboardAvoidingView>;
}
/** The reason a save failed, beside its button (the footer never scrolls away). */
export function SaveError({ text }: { text: string }) {
  return text ? <Text accessibilityRole="alert" style={styles.saveError}>{text}</Text> : null;
}
export function OnboardingNote({ children }: { children: React.ReactNode }) {
  return <View style={styles.note}><FigmaIcon name="info" size={12} color={fig.color.skyblue} /><Text style={onboardingStyle.note}>{children}</Text></View>;
}
// Figma 08 소득 정보 166:1514: back header 166:1515, content 166:1520, footer 166:1595 and button 166:1596
// (one footer for every step); 12 학업·취업·군 복무 166:1719: field 173:743, label 173:742.
/** The footer's bottom padding: 28 (166:1595) or the home indicator, whichever is taller. */
export const footerBottom = (inset: number) => bottomGap(inset, 28);
const C = fig.color, K = fig.component, T = fig.text;
const styles = StyleSheet.create({
  root: { flex: 1, backgroundColor: C.white },
  header: { height: K.header.height, backgroundColor: C.white, borderBottomWidth: 1, borderBottomColor: K.headerLine.back, paddingHorizontal: 4, flexDirection: "row", justifyContent: "space-between", alignItems: "center" },
  skip: { justifyContent: "center", minHeight: 44, paddingHorizontal: 12 }, skipText: { ...T.bold14, color: C.secondary }, // 166:1519
  content: { paddingHorizontal: 16, paddingTop: 24, gap: 24, paddingBottom: 32 },
  footer: { paddingHorizontal: 16, paddingTop: 16, backgroundColor: C.white },
  saveError: { ...T.body12, color: C.orange, marginBottom: 8 },
  button: { height: K.button.height, borderRadius: K.button.radius, backgroundColor: C.primary, alignItems: "center", justifyContent: "center" },
  buttonText: { ...T.bold16, color: C.white }, // 166:1597
  disabled: { backgroundColor: C.disabled },
  pressed: { backgroundColor: C.secondary },
  note: { flexDirection: "row", alignItems: "center", gap: 4, backgroundColor: C.secondary4, borderRadius: 16, paddingVertical: 8, paddingLeft: 16, paddingRight: 12 }, // guide box 166:1544
});
/** The footer and button (166:1595), for a step without the frame's back header (회원가입을 환영합니다). */
export const onboardingFooter = { bar: styles.footer, button: styles.button, text: styles.buttonText };
export const onboardingStyle = StyleSheet.create({
  title: { ...T.bold20Tight, color: C.ink }, // 173:717
  description: { ...T.body14, color: C.gray66 }, // 166:1524
  input: { height: 44, borderRadius: 12, backgroundColor: C.chipFill, paddingHorizontal: 12, ...T.body13, fontFamily: "Pretendard", color: C.ink }, // field 173:743
  note: { flexShrink: 1, ...T.meta12, color: C.gray66 }, // 166:1550
  label: { ...T.bold14, color: C.ink }, // 173:742
  error: { ...T.body13, color: C.black },
  // Chips 173:720 / 173:725
  option: { minHeight: 42, borderRadius: 8, backgroundColor: C.chipFill, paddingHorizontal: 12, paddingVertical: 8, justifyContent: "center", borderWidth: 1, borderColor: C.chipLine },
  selected: { borderColor: C.charcoal, backgroundColor: C.charcoal },
  optionText: { ...T.body12, color: C.ink, textAlign: "center" }, optionTextSelected: { ...T.bold12, color: C.white },
});
