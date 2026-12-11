import React, { useEffect, useState } from "react";
import { BackHandler, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Text from "@/components/Text";
import BrandBackdrop from "@/components/BrandBackdrop";
import { FigmaIcon, ui } from "@/components/FigmaUI";
import { useAuthStore } from "@/store/auth";
import { agreeTermsConsent, leaveWithoutConsent, takeAfterConsent } from "@/lib/termsConsent";
import { colors, fig } from "@/constants/theme";

/** Figma 32002:906 (검토안 243:1194, 243:1269), after a social login whose account has no agreement to the
 * current versions on the server. The age check and the two required agreements are recorded for the account
 * (lib/termsConsent.ts); until then app/_layout.tsx keeps the account on this screen. Back signs out, and a
 * new account is deleted first. Sensitive document consent stays separate at the point of upload. */
export default function ConsentGateScreen() {
  const router = useRouter();
  const insets = useSafeAreaInsets();
  const user = useAuthStore(s => s.user);
  const [terms, setTerms] = useState(false);
  const [privacy, setPrivacy] = useState(false);
  const [over14, setOver14] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const all = over14 && terms && privacy;
  async function agree() {
    if (!all || busy || !user) return;
    setBusy(true); setError("");
    if (!await agreeTermsConsent(user.id)) {
      setError("동의를 저장하지 못했어요. 연결을 확인하고 다시 눌러 주세요.");
      setBusy(false);
      return;
    }
    // Where the login was going; after a relaunch a new account goes to onboarding, a member home.
    router.replace(takeAfterConsent() ?? (user.profile_complete === false ? "/onboarding" : "/(tabs)"));
  }
  // Leaving without agreeing ends the session: a member stays out of the app until it agrees, a new account is deleted.
  async function leave() {
    if (busy) return;
    setBusy(true);
    takeAfterConsent();
    await leaveWithoutConsent();
    router.replace("/login");
  }
  useEffect(() => {
    const sub = BackHandler.addEventListener("hardwareBackPress", () => { void leave(); return true; });
    return () => sub.remove();
  });
  const agreement = (label: string, checked: boolean, toggle: () => void, route?: "/terms" | "/privacy-policy", required = !!route) => (
    <View style={[styles.row, !required && styles.all]}>
      <Pressable accessibilityRole="checkbox" accessibilityLabel={label} accessibilityState={{ checked }} onPress={toggle} style={styles.check}>
        <FigmaIcon name="checkCircle" size={24} color={checked ? fig.color.primary : fig.color.grayE1} />
        <Text style={[styles.label, !required && styles.labelAll]}>{label}{required && <Text style={{ color: colors.textMuted }}> (필수)</Text>}</Text>
      </Pressable>
      {route && <Pressable accessibilityRole="link" accessibilityLabel={`${label} 보기`} onPress={() => router.push(route)} style={ui.iconButton}><View style={{ opacity: 0.24 }}><FigmaIcon name="arrow" size={16} color={fig.color.deepGray} /></View></Pressable>}
    </View>
  );
  return <View style={[styles.root, { paddingTop: insets.top }]}>
    <BrandBackdrop />
    {/* The back control of 로그인 (166:1598) on the same backdrop: not agreeing returns to login, signed out. */}
    <View style={styles.header}><Pressable accessibilityRole="button" accessibilityLabel="동의하지 않고 로그아웃" disabled={busy} onPress={() => void leave()} style={ui.iconButton}><FigmaIcon name="back" size={20} color={fig.color.white} /></Pressable></View>
    <View style={{ flex: 1 }} />
    <View style={[styles.sheet, { paddingBottom: Math.max(insets.bottom, 16), maxHeight: "90%" }]}>
      <View style={styles.handle} />
      <ScrollView showsVerticalScrollIndicator={false} contentContainerStyle={styles.content}>
        <Text style={styles.title}>약관 동의</Text>
        <Text style={styles.description}>서비스 이용을 위해 약관에 동의해 주세요</Text>
        {agreement("모두 확인하고 동의합니다.", all, () => { setOver14(!all); setTerms(!all); setPrivacy(!all); })}
        <View style={styles.divider} />
        {agreement("만 14세 이상입니다", over14, () => setOver14(!over14), undefined, true)}
        {agreement("이용약관 동의", terms, () => setTerms(!terms), "/terms")}
        {agreement("개인정보 처리 안내 확인", privacy, () => setPrivacy(!privacy), "/privacy-policy")}
        <Text style={styles.note}>건강보험 등 민감정보 서류는 업로드할 때 별도로 동의를 받아요.</Text>
        {!!error && <Text accessibilityRole="alert" style={styles.error}>{error}</Text>}
      </ScrollView>
      <View style={styles.actions}>
        <Pressable accessibilityRole="button" accessibilityLabel="동의하고 시작하기" accessibilityState={{ disabled: !all || busy }} disabled={!all || busy} onPress={() => void agree()} style={[ui.primaryButton, styles.button, styles.agree, (!all || busy) && { backgroundColor: fig.color.disabled }]}><Text style={styles.buttonText}>{busy ? "시작 중…" : "동의하고 시작하기"}</Text></Pressable>
      </View>
    </View>
  </View>;
}
// Figma 32002:1000: sheet, rows 32002:1007 / 32002:1013. Title, description and button text in the review page's
// roles (title 173:717, description 166:1524, button 166:1597). One 동의하고 시작하기 button and the bold 전체 동의 row
// with a line under it follow 마지미ui비교_로그인_약관동의.html.
const styles = StyleSheet.create({
  root: { flex: 1, backgroundColor: colors.loginBackground },
  header: { height: 56, paddingHorizontal: 4, flexDirection: "row", alignItems: "center" },
  sheet: { backgroundColor: fig.color.white, borderTopLeftRadius: fig.component.sheet.radius, borderTopRightRadius: fig.component.sheet.radius, borderWidth: 1, borderColor: fig.color.grayF1 },
  handle: { width: fig.component.sheet.handleWidth, height: fig.component.sheet.handleHeight, borderRadius: 100, backgroundColor: fig.color.grayE8, alignSelf: "center", marginTop: 12, marginBottom: 12 },
  content: { paddingHorizontal: 16 },
  title: { ...fig.text.bold20Tight, color: fig.color.ink },
  description: { ...fig.text.body14, color: fig.color.gray66, marginTop: 4, marginBottom: 20 },
  row: { minHeight: 48, flexDirection: "row", alignItems: "center", paddingLeft: 12, borderRadius: 8 },
  all: { backgroundColor: fig.color.secondary4 },
  check: { flex: 1, minHeight: 48, flexDirection: "row", alignItems: "center", gap: 8 },
  label: { flex: 1, ...fig.text.body13, color: fig.color.black }, labelAll: { fontWeight: "700" },
  divider: { height: 1, backgroundColor: fig.color.grayF1, marginTop: 8 },
  note: { ...fig.text.body11, color: fig.color.deepGray, paddingVertical: 8, paddingHorizontal: 12 },
  error: { ...fig.text.body13, color: colors.error, paddingHorizontal: 12, paddingBottom: 8 },
  actions: { flexDirection: "row", gap: 8, paddingHorizontal: 16, paddingVertical: 8, backgroundColor: fig.color.white96, boxShadow: fig.shadow.bar },
  button: { flex: 1, boxShadow: "0px 5px 10px 0px #1A1A1A1A" },
  agree: { backgroundColor: fig.color.black },
  buttonText: { ...fig.text.bold16, color: fig.color.white },
});
