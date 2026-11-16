import React, { useEffect, useState } from "react";
import { StyleSheet, View } from "react-native";
import Text from "./Text";
import DateSelect from "./DateSelect";
import { colors, fig } from "@/constants/theme";
import { BIRTH_DATE_MESSAGES, birthDateProblem, kstToday, manAge, MIN_MAN_AGE, parseBirthDate } from "@/lib/birthDate";
import { INCOMPLETE_DATE } from "@/lib/vaultDates";

/** The onboarding input box (OnboardingFrame `input`), without its text styles: the dropdown is a view. */
const box = { height: fig.component.input.height, borderRadius: fig.component.input.radius, backgroundColor: fig.color.secondary4, paddingHorizontal: fig.component.input.paddingHorizontal };

/**
 * 연·월·일을 하나씩 고르는 생년월일 선택 (DateSelect). 네이티브와 웹에서 같은 드롭다운을 쓴다.
 * `value`는 "YYYY-MM-DD" 또는 "" (덜 골랐을 때). `fallbackYear`는 예전에 저장한 출생연도로, 연도만 미리 골라 둔다.
 */
export default function BirthDatePicker({ value, onChange, fallbackYear, showError = false }: { value: string; onChange: (value: string) => void; fallbackYear?: number | null; showError?: boolean }) {
  const today = kstToday();
  const [chosen, setChosen] = useState(() => parseBirthDate(value) ? value : "");
  // 밖에서 값이 바뀌면 (저장된 프로필을 불러오면) 따라간다
  useEffect(() => { if (parseBirthDate(value)) setChosen(value); }, [value]);
  const problem = chosen ? birthDateProblem(chosen, today) : showError ? "invalid" : null;
  const birth = parseBirthDate(chosen);
  return <View style={{ gap: 8 }}>
    <DateSelect
      label="생년월일"
      value={chosen}
      initialYear={fallbackYear}
      fromYear={1920}
      toYear={today.year - MIN_MAN_AGE}
      selectStyle={box}
      invalid={!!problem && "missing"}
      onChange={next => { const complete = next === INCOMPLETE_DATE ? "" : next; setChosen(complete); onChange(complete); }}
    />
    {problem ? <Text accessibilityRole="alert" style={styles.error}>{BIRTH_DATE_MESSAGES[problem]}</Text>
      : birth ? <Text style={styles.age}>만 {manAge(birth, today)}세</Text> : null}
  </View>;
}

const styles = StyleSheet.create({
  error: { fontSize: 12, lineHeight: 18, color: "#F75B2B" },
  age: { fontSize: 12, lineHeight: 18, color: colors.onPrimaryFixedVariant, fontWeight: "600" },
});
