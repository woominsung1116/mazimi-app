import React, { useEffect, useState } from "react";
import { StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";
import Text from "./Text";
import Tappable from "./Tappable";
import { Dropdown, FigmaIcon } from "./FigmaUI";
import { colors, fig } from "@/constants/theme";
import { daysInMonth, formatVaultDate, INCOMPLETE_DATE, parseVaultDate, yearRange } from "@/lib/vaultDates";

type Parts = { year: number | null; month: number | null; day: number | null };
const partsOf = (value: string, initialYear?: number | null): Parts => parseVaultDate(value) ?? { year: initialYear ?? null, month: null, day: null };

/**
 * 연·월·일 드롭다운 날짜 선택 (네이티브 모듈 없음). 보관함의 발급일·유효기간과 생년월일(BirthDatePicker)이 같이 쓴다.
 * `value`는 "YYYY-MM-DD", 덜 골랐으면 INCOMPLETE_DATE, 비웠으면 "". 밖에서 온 완성된 날짜만 따라가고, 지우기는 `onClear`로 한다.
 * `invalid`: "all"은 세 칸 모두, "missing"은 아직 안 고른 칸만 오류로 표시한다. 오류 칸은 테두리와 함께 "확인 필요"로 읽힌다.
 */
export default function DateSelect({ label, value, onChange, fromYear, toYear, invalid = false, onClear, initialYear, selectStyle }: {
  label: string; value: string; onChange: (value: string) => void; fromYear: number; toYear: number;
  invalid?: false | "all" | "missing"; onClear?: () => void; initialYear?: number | null; selectStyle?: StyleProp<ViewStyle>;
}) {
  const [parts, setParts] = useState<Parts>(() => partsOf(value, initialYear));
  // 밖에서 완성된 날짜가 오면 (저장된 프로필을 불러오면) 따라간다
  useEffect(() => { if (parseVaultDate(value)) setParts(partsOf(value)); }, [value]);
  const update = (patch: Partial<Parts>) => {
    const next = { ...parts, ...patch };
    // 2월 30일처럼 없는 날이 되면 그 달의 마지막 날로 맞춘다
    if (next.year && next.month && next.day) next.day = Math.min(next.day, daysInMonth(next.year, next.month));
    setParts(next);
    onChange(next.year && next.month && next.day ? formatVaultDate({ year: next.year, month: next.month, day: next.day }) : INCOMPLETE_DATE);
  };
  const years = yearRange(fromYear, toYear).map(y => ({ label: `${y}년`, value: String(y) }));
  const months = Array.from({ length: 12 }, (_, i) => ({ label: `${i + 1}월`, value: String(i + 1) }));
  const dayCount = parts.year && parts.month ? daysInMonth(parts.year, parts.month) : 31;
  const days = Array.from({ length: dayCount }, (_, i) => ({ label: `${i + 1}일`, value: String(i + 1) }));
  const touched = !!(parts.year || parts.month || parts.day);
  const field = (name: string, options: { label: string; value: string }[], current: number | null, key: keyof Parts, unit: string) => {
    const bad = invalid === "all" || (invalid === "missing" && !current);
    return <Dropdown accessibilityLabel={`${label} ${name} 선택`} accessibilityValue={{ text: `${current ? `${current}${unit}` : "선택 안 함"}${bad ? ", 확인 필요" : ""}` }} options={options} value={current ? String(current) : ""} onSelect={v => update({ [key]: Number(v) })} style={[styles.select, selectStyle, bad && styles.invalid]}>
      <Text style={[styles.value, !current && styles.placeholder]}>{current ? `${current}${unit}` : name}</Text>
      <View style={{ transform: [{ rotate: "90deg" }] }}><FigmaIcon name="arrow" color="#8894A1" /></View>
    </Dropdown>;
  };
  return <View style={styles.row} accessibilityLabel={label}>
    <View style={{ flex: 1.4 }}>{field("연도", years, parts.year, "year", "년")}</View>
    <View style={{ flex: 1 }}>{field("월", months, parts.month, "month", "월")}</View>
    <View style={{ flex: 1 }}>{field("일", days, parts.day, "day", "일")}</View>
    {onClear && touched && <Tappable accessibilityRole="button" accessibilityLabel={`${label} 지우기`} onPress={() => { setParts({ year: null, month: null, day: null }); onClear(); }} style={styles.clear}>
      <Text style={styles.clearText}>지우기</Text>
    </Tappable>}
  </View>;
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center", gap: 8 },
  select: { flexDirection: "row", alignItems: "center", gap: 4, minHeight: 44, paddingHorizontal: 12, borderRadius: 10, backgroundColor: "#FFFFFF" },
  invalid: { borderWidth: 1, borderColor: "#F75B2B" },
  value: { flex: 1, fontSize: 13, lineHeight: 20, color: colors.textPrimary },
  placeholder: { color: "#8894A1" },
  clear: { minHeight: 44, minWidth: 44, alignItems: "center", justifyContent: "center", paddingHorizontal: 4 },
  clearText: { fontSize: 12, lineHeight: 18, color: fig.color.gray66 },
});
