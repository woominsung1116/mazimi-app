import React, { useEffect, useRef, useState } from "react";
import { KeyboardAvoidingView, Pressable, ScrollView, StyleSheet, View } from "react-native";
import TextInput from "@/components/TextInput";
import { useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Text from "@/components/Text";
import { EmptyState, ScreenHeader, ui } from "@/components/FigmaUI";
import { footerBottom, onboardingFooter, SaveError, onboardingStyle as s } from "@/components/OnboardingFrame";
import RegionField from "@/components/RegionField";
import SchoolPicker from "@/components/SchoolPicker";
import { FieldLabel, WorkAndServiceFields } from "@/components/ConditionFields";
import EnrollmentPicker from "@/components/EnrollmentPicker";
import { api, ApiRequestError } from "@/lib/api";
import { apiErrorText } from "@/lib/errorCopy";
import { NICKNAME_MAX, saveConditions, validNickname, type ConditionDraft } from "@/lib/conditions";
import { BIRTH_DATE_HINTS, birthDateProblem, birthDateSave } from "@/lib/birthDate";
import { useUnderAgeDeletion } from "@/lib/accountDeletion";
import BirthDatePicker from "@/components/BirthDatePicker";
import { hasSchool, pickEnrollment, toEmploymentCode, toEnrollmentCode, toMilitaryCode } from "@/lib/profileCodes";
import { goBack } from "@/lib/navigation";
import { findRegion } from "@/constants/regions";
import OptionalConditions, { IncomeFields } from "@/components/OptionalConditions";
import { savedOptionalAnswers } from "@/lib/optionalAnswers";
import { fig } from "@/constants/theme";
import { getBirthYear, useOnboardingStore } from "@/store/onboarding";
import { useAuthStore } from "@/store/auth";
import { useIsGuest } from "@/lib/guest";
import { SessionErrorState, useSessionProblem } from "@/components/SessionProblem";

/** 저장된 조건을 한 화면에서 바로 고친다. 처음 입력하는 사람은 단계별 온보딩을 쓴다 */
export default function ProfileEdit() {
  const router = useRouter();
  const insets = useSafeAreaInsets();
  const client = useQueryClient();
  const user = useAuthStore(st => st.user);
  const restoring = useAuthStore(st => st.isLoading);
  const profile = useQuery({
    queryKey: ["profile", "me", user?.id], queryFn: api.getProfile, enabled: !!user,
    retry: (count, error) => !(error instanceof ApiRequestError && error.status === 404) && count < 2,
  });
  const notFound = profile.error instanceof ApiRequestError && profile.error.status === 404;
  // Changed only through functional updaters so updates in one batch compose.
  const [draft, setDraft] = useState<ConditionDraft | null>(null);
  const [birthDate, setBirthDate] = useState("");
  const [birthDateTouched, setBirthDateTouched] = useState(false);
  const [schoolType, setSchoolType] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const initialized = useRef(false);
  const underAge = useUnderAgeDeletion();
  // 조건은 회원만 저장한다. 비회원이 링크로 들어오면 로그인 화면으로 보낸다.
  // 저장된 로그인이 있는데 서버에 닿지 못한 회원(sessionProblem)은 비회원이 아니다
  const guest = useIsGuest();
  const sessionProblem = useSessionProblem();
  useEffect(() => { if (guest) router.replace("/login"); }, [guest, router]);
  useEffect(() => {
    // 세션 복원 중에는 회원인지 알 수 없어 기기 값으로 채우지 않는다
    if (initialized.current || restoring || !user) return;
    if (!profile.data && !notFound) return;
    initialized.current = true;
    const p = profile.data?.profile;
    const local = useOnboardingStore.getState();
    const next: ConditionDraft = p
      ? { nickname: p?.nickname ?? "", region: p?.region_code ?? "", cityCode: p?.city_code ?? "", birthYear: p?.birth_year ?? 0, enrollmentStatus: toEnrollmentCode(p?.enrollment_status) ?? "", schoolName: p?.school_name ?? "", employmentStatus: toEmploymentCode(p?.employment_status) ?? "", militaryStatus: toMilitaryCode(p?.military_status) ?? "", incomeBracket: p?.income_bracket ?? null, optional: savedOptionalAnswers(p), replaceOptional: true }
      : { nickname: local.nickname, region: local.region, cityCode: local.cityCode, birthYear: local.birthYear || getBirthYear(local.age), enrollmentStatus: toEnrollmentCode(local.enrollmentStatus) ?? "", schoolName: local.schoolName, employmentStatus: toEmploymentCode(local.employmentStatus) ?? "", militaryStatus: toMilitaryCode(local.militaryStatus) ?? "", incomeBracket: local.incomeBracket, optional: savedOptionalAnswers(local.optional), replaceOptional: true };
    setDraft(next);
    // 출생연도만 저장된 회원은 연도를 미리 골라 둔 채 월·일을 고르게 한다
    setBirthDate(p?.birth_date ?? "");
    setSchoolType(p?.school_type ?? "");
  }, [user, restoring, profile.data, notFound]);

  if (guest) return <View style={ui.screen} />;
  if (sessionProblem) return <View style={ui.screen}><ScreenHeader title="내 정보 수정" back /><SessionErrorState /></View>;
  if (!draft) return <View style={ui.screen}><ScreenHeader title="내 정보 수정" back /><EmptyState loading={!profile.isError} title={profile.isError ? "저장된 정보를 불러오지 못했어요" : "저장된 정보를 불러오고 있어요"} action={profile.isError ? "다시 시도" : undefined} onAction={() => void profile.refetch()} /></View>;

  const set = (patch: Partial<ConditionDraft>) => setDraft(current => current && { ...current, ...patch });
  // 출생연도만 저장된 회원도 저장을 막지 않는다. 생년월일을 건드렸을 때만 끝까지 고르게 한다 (M5)
  const dob = birthDateSave({ birthDate, storedYear: draft.birthYear, touched: birthDateTouched });
  // 닉네임은 필수다 (비우면 서버가 기존 닉네임을 그대로 두기도 한다)
  const nicknameMissing = !validNickname(draft.nickname);
  const canSave = dob.ok && !!findRegion(draft.region) && !nicknameMissing && !busy;
  // 만 14세 미만으로 확인되면 저장 대신 계정 삭제를 묻는다
  const tooYoung = birthDateProblem(birthDate) === "too_young" && !busy && !underAge.busy;
  const save = async () => {
    if (!canSave) return;
    setBusy(true); setError("");
    try { if (await saveConditions(client, user?.id, { ...draft, birthYear: dob.birthYear, birthDate: dob.birthDate, schoolType })) goBack(router); }
    catch (e) { setError(`정보를 저장하지 못했어요. ${apiErrorText(e)}`); }
    finally { setBusy(false); }
  };
  return <KeyboardAvoidingView behavior="padding" style={ui.screen}>
    <ScreenHeader title="내 정보 수정" back />
    <ScrollView keyboardShouldPersistTaps="handled" showsVerticalScrollIndicator={false} contentContainerStyle={styles.content}>
      <View style={styles.field}><FieldLabel title="닉네임" /><TextInput value={draft.nickname} onChangeText={nickname => set({ nickname })} placeholder="닉네임을 입력해 주세요" placeholderTextColor={fig.color.inkMuted} accessibilityLabel="닉네임 (필수)" maxLength={NICKNAME_MAX} style={[s.input, nicknameMissing && { borderWidth: 1, borderColor: fig.color.orange }]} />
        {nicknameMissing && <Text accessibilityRole="alert" style={styles.error}>닉네임을 입력해 주세요. (1–{NICKNAME_MAX}자)</Text>}</View>
      <View style={styles.field}><FieldLabel title="거주지역" /><RegionField region={draft.region} cityCode={draft.cityCode} onChange={(region, cityCode) => set({ region, cityCode })} /></View>
      <View style={styles.field}><FieldLabel title="생년월일" /><BirthDatePicker value={birthDate} onChange={value => { setBirthDate(value); setBirthDateTouched(true); }} fallbackYear={draft.birthYear || null} showError={dob.showError} />
        {dob.hint && <Text style={styles.hint}>{BIRTH_DATE_HINTS[dob.hint]}</Text>}</View>
      <View style={styles.field}><FieldLabel title="학적 상태" />
        <EnrollmentPicker compact value={{ status: draft.enrollmentStatus, schoolType }} onChange={next => { setSchoolType(next.schoolType); setDraft(current => current && pickEnrollment(current, next.status)); }} />
      </View>
      {hasSchool(draft.enrollmentStatus) && <View style={styles.field}><FieldLabel title="대학" hint="(선택)" /><SchoolPicker value={draft.schoolName} onChange={schoolName => set({ schoolName })} homeRegion={findRegion(draft.region)?.code} /></View>}
      <WorkAndServiceFields employment={draft.employmentStatus} military={draft.militaryStatus ?? ""} onEmployment={employmentStatus => set({ employmentStatus })} onMilitary={militaryStatus => set({ militaryStatus })} labelStyle={styles.label} />
      {/* The same sections as onboarding 08 소득 정보 (166:1520) */}
      <IncomeFields bracket={draft.incomeBracket} onBracket={incomeBracket => set({ incomeBracket })} optional={draft.optional ?? savedOptionalAnswers(null)} onOptional={optional => set({ optional })} />
      <OptionalConditions part="household" value={draft.optional ?? savedOptionalAnswers(null)} onChange={optional => set({ optional })} />
    </ScrollView>
    <View style={[onboardingFooter.bar, { paddingBottom: footerBottom(insets.bottom) }]}>
      <SaveError text={error} />
      <Pressable accessibilityRole="button" accessibilityState={{ disabled: !canSave }} disabled={!canSave && !tooYoung} onPress={() => tooYoung ? underAge.offer() : void save()} style={[onboardingFooter.button, !canSave && { backgroundColor: fig.color.disabled }]}><Text style={onboardingFooter.text}>{busy ? "저장 중…" : "저장"}</Text></Pressable>
    </View>
  </KeyboardAvoidingView>;
}
// Labels, fields and chips in the roles of the review page: section label 166:1527, field 173:743, 08 소득 정보 166:1520.
const styles = StyleSheet.create({
  content: { paddingHorizontal: 16, paddingTop: 24, paddingBottom: 32, gap: 28 },
  field: { gap: 10 },
  label: { ...fig.text.bold15, color: fig.color.black },
  error: { ...fig.text.body12, color: fig.color.orange },
  hint: { ...fig.text.body12, color: fig.color.inkMuted },
});
