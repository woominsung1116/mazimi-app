import React from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { openExternal } from "@/lib/openExternalUrl";
import Text from "./Text";
import { FigmaSelect } from "./FigmaUI";
import { FieldLabel, GuideBox, GuideLink, IncomeBracketSelect } from "./ConditionFields";
import { fig } from "@/constants/theme";
import { INCOME_MEDIAN_BANDS, MEDIAN_INCOME_TABLE_URL, OPTIONAL_COPY as T, INCOME_QUESTION_ENABLED, PROFILE_CONDITION_QUESTIONS_ENABLED, type OptionalAnswers } from "@/lib/optionalAnswers";

// 선택 안 함 is how a question is skipped: it saves the same null the old 건너뛰기 did.
const yesNo = (yes: string, no: string) => [{ label: "선택 안 함", value: "" }, { label: yes, value: "yes" }, { label: no, value: "no" }];
const childOptions = [{ label: "선택 안 함", value: "" }, ...[0, 1, 2, 3, 4, 5].map(n => ({ label: n === 5 ? "5명 이상" : `${n}명`, value: String(n) }))];
const flag = (value: boolean | null | undefined) => value === true ? "yes" : value === false ? "no" : "";
const bandRows = Array.from({ length: Math.ceil(INCOME_MEDIAN_BANDS.length / 2) }, (_, i) => INCOME_MEDIAN_BANDS.slice(i * 2, i * 2 + 2));

/**
 * 무주택 / 혼인·자녀 (`household`, PROFILE_CONDITION_QUESTIONS_ENABLED) and 소득 구간
 * (`income`, INCOME_QUESTION_ENABLED): each optional. Figma 08 소득 정보 draws 소득 구간 as a
 * two-column chip grid (173:718) with the 기준 중위소득 guide box (166:1575); the household
 * questions keep the input pickers. `part` splits them between screens. Nothing when both are off.
 */
export default function OptionalConditions({ value, onChange, household = PROFILE_CONDITION_QUESTIONS_ENABLED, income = INCOME_QUESTION_ENABLED, part = "all" }: { value: OptionalAnswers; onChange: (next: OptionalAnswers) => void; household?: boolean; income?: boolean; part?: "all" | "income" | "household" }) {
  const showHousehold = household && part !== "income";
  const showIncome = income && part !== "household";
  if (!showHousehold && !showIncome) return null;
  const set = (patch: Partial<OptionalAnswers>) => onChange({ ...value, ...patch });
  const married = value.marital_status === "married";
  const band = value.income_median_band;
  return <View style={styles.wrap}>
    {showHousehold && <>
      <Text style={styles.note}>{T.intro}</Text>
      <FigmaSelect label={T.homelessTitle} accessibilityLabel={`${T.homelessTitle} 선택`} options={yesNo(T.homelessYes, T.homelessNo)} value={flag(value.homeless_household)} onSelect={v => set({ homeless_household: v === "" ? null : v === "yes" })} />
      <Text style={styles.note}>{T.homelessHelp}</Text>
      <FigmaSelect label={T.maritalTitle} accessibilityLabel={`${T.maritalTitle} 선택`} options={[{ label: "선택 안 함", value: "" }, { label: T.unmarried, value: "unmarried" }, { label: T.married, value: "married" }]} value={value.marital_status ?? ""} onSelect={v => set(v === "" ? { marital_status: null, newlywed: null, children_count: null } : v === "married" ? { marital_status: "married" } : { marital_status: "unmarried", newlywed: null })} />
      <Text style={styles.note}>{T.maritalHelp}</Text>
      {married && <FigmaSelect label={T.newlyweds} accessibilityLabel={T.newlyweds} options={yesNo("예", "아니요")} value={flag(value.newlywed)} onSelect={v => set({ newlywed: v === "" ? null : v === "yes" })} />}
      <FigmaSelect label={T.childrenTitle} accessibilityLabel="자녀 수 선택" options={childOptions} value={value.children_count == null ? "" : String(value.children_count)} onSelect={v => set({ children_count: v === "" ? null : Number(v) })} />
    </>}
    {showIncome && <View style={styles.income}>
      <FieldLabel title={T.incomeTitle} hint={T.incomeHint} onClear={band ? () => set({ income_median_band: null }) : undefined} />
      <View accessibilityRole="radiogroup" accessibilityLabel="기준 중위소득 구간 선택" style={styles.grid}>
        {bandRows.map(row => <View key={row[0].value} style={styles.row}>{row.map(option => {
          const checked = band === option.value;
          return <Pressable key={option.value} accessibilityRole="radio" accessibilityLabel={option.label} accessibilityState={{ checked }} hitSlop={{ top: 1, bottom: 1 }} onPress={() => set({ income_median_band: option.value })} style={[styles.chip, checked && styles.chipOn]}>
            <Text style={[styles.chipText, checked && styles.chipTextOn]} numberOfLines={1}>{option.label}</Text>
          </Pressable>;
        })}</View>)}
      </View>
      <View style={styles.guideMargin}><GuideBox>
        <GuideLink label={T.incomeLink} accessibilityLabel={T.incomeLink} onPress={() => void openExternal(MEDIAN_INCOME_TABLE_URL, { source: 'other', linkKind: 'other' }).catch(() => undefined)} />
      </GuideBox></View>
    </View>}
  </View>;
}

/** Figma 08 소득 정보 (166:1520): 학자금 지원구간, the divider (180:896), then 소득 구간. Onboarding and 내 정보 수정 both draw this. */
export function IncomeFields({ bracket, onBracket, optional, onOptional }: { bracket: number | null; onBracket: (value: number | null) => void; optional: OptionalAnswers; onOptional: (next: OptionalAnswers) => void }) {
  return <View>
    <IncomeBracketSelect value={bracket} onChange={onBracket} />
    {INCOME_QUESTION_ENABLED && <><View style={styles.divider} /><OptionalConditions part="income" value={optional} onChange={onOptional} /></>}
  </View>;
}

const C = fig.color;
const styles = StyleSheet.create({
  wrap: { gap: 16 },
  note: { flexShrink: 1, ...fig.text.meta12, color: C.gray66 },
  income: { gap: 15 },
  grid: { gap: 10 },
  row: { flexDirection: "row", gap: 10 },
  chip: { flex: 1, height: 42, borderRadius: 8, borderWidth: 1, borderColor: C.chipLine, backgroundColor: C.chipFill, alignItems: "center", justifyContent: "center", paddingHorizontal: 4 }, // 173:720
  chipOn: { borderColor: C.charcoal, backgroundColor: C.charcoal }, // 173:725
  chipText: { ...fig.text.body12, color: C.ink },
  chipTextOn: { ...fig.text.bold12, color: C.white },
  guideMargin: { paddingTop: 12 },
  divider: { height: 1, backgroundColor: C.divider, marginTop: 38, marginBottom: 15 }, // 180:896
});
