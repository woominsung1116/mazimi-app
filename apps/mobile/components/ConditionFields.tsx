import React from "react";
import { Linking, Pressable, StyleSheet, View, type StyleProp, type TextStyle } from "react-native";
import { countOutboundClick } from "@/lib/openExternalUrl";
import * as WebBrowser from "expo-web-browser";
import Text from "./Text";
import { Dropdown, FigmaIcon, type MenuOption } from "./FigmaUI";
import FigmaSlider from "./FigmaSlider";
import { fig } from "@/constants/theme";
import { EMPLOYMENT_LABELS, MILITARY_CODES, MILITARY_LABELS } from "@/lib/profileCodes";

// 값은 서버의 정규 코드(lib/profileCodes.ts)다. 이전 빌드가 저장한 한글 값도 코드로 읽는다
// 학적 상태와 뒤따르는 선택지는 components/EnrollmentPicker.tsx

/** Section label 166:1527: 15 Bold title, 13 Regular hint, 선택 해제 on the right while a value is set. */
export function FieldLabel({ title, hint, onClear, clearLabel }: { title: string; hint?: string; onClear?: () => void; clearLabel?: string }) {
  return <View style={styles.labelRow}>
    <Text style={styles.label}>{title}{hint ? <Text style={styles.hint}> {hint}</Text> : null}</Text>
    {onClear && <Pressable accessibilityRole="button" accessibilityLabel={clearLabel ?? `${title} 선택 해제`} onPress={onClear} hitSlop={{ top: 12, bottom: 12, left: 8, right: 8 }} style={styles.clear}><Text style={styles.clearText}>선택 해제</Text></Pressable>}
  </View>;
}

/** Guide box 166:1544: Secondary 4%, radius 16, no border. */
export function GuideBox({ children }: { children: React.ReactNode }) {
  return <View style={styles.guide}>{children}</View>;
}

/** Guide link row 166:1552: info mark, 12/16 Skyblue text, link icon. */
export function GuideLink({ label, accessibilityLabel, onPress, children }: { label?: string; accessibilityLabel: string; onPress: () => void; children?: React.ReactNode }) {
  return <View style={styles.guideRow}>
    <FigmaIcon name="info" size={12} color={C.skyblue} />
    <Pressable accessibilityRole="link" accessibilityLabel={accessibilityLabel} onPress={onPress} hitSlop={{ top: 14, bottom: 14, left: 12, right: 12 }} style={styles.link}>
      {children ?? <><Text style={styles.linkText}>{label}</Text><FigmaIcon name="link" size={12} color={C.skyblue} /></>}
    </Pressable>
  </View>;
}

/** Status picker 173:741: 14 Bold label over a 44px field, placeholder 상태를 선택해 주세요 and a down chevron. */
function StatusSelect({ label, options, value, onSelect, labelStyle }: { label: string; options: MenuOption[]; value: string; onSelect: (value: string) => void; labelStyle?: StyleProp<TextStyle> }) {
  const chosen = options.find(option => option.value === value && option.value !== "");
  return <View style={styles.status}>
    <Text style={[styles.statusLabel, labelStyle]}>{label}</Text>
    <Dropdown accessibilityLabel={`${label} 선택`} accessibilityValue={{ text: chosen?.label ?? "선택 안 함" }} options={options} value={value} onSelect={onSelect} style={styles.field}>
      <Text style={[styles.fieldText, !chosen && styles.placeholder]} numberOfLines={1}>{chosen?.label ?? "상태를 선택해 주세요"}</Text>
      <FigmaIcon name="arrow" size={16} color={C.inkMuted} rotate={90} />
    </Dropdown>
  </View>;
}

const employmentOptions = [{ label: "선택 안 함", value: "" }, ...(["unemployed", "employed", "other"] as const).map(status => ({ label: EMPLOYMENT_LABELS[status], value: status }))];
const militaryOptions = [{ label: "선택 안 함", value: "" }, ...MILITARY_CODES.map(status => ({ label: MILITARY_LABELS[status], value: status }))];

/** 취업 상태 and 군 복무 상태 (Figma 173:740), with the note on how 군 복무 is used. */
export function WorkAndServiceFields({ employment, military, onEmployment, onMilitary, labelStyle }: { employment: string; military: string; onEmployment: (value: string) => void; onMilitary: (value: string) => void; labelStyle?: StyleProp<TextStyle> }) {
  return <View style={styles.statusBlock}>
    <StatusSelect label="취업 상태" options={employmentOptions} value={employment} onSelect={onEmployment} labelStyle={labelStyle} />
    <StatusSelect label="군 복무 상태" options={militaryOptions} value={military} onSelect={onMilitary} labelStyle={labelStyle} />
    <Text style={styles.statusNote}>군 복무 관련 혜택을 추천할 때 사용해요.</Text>
  </View>;
}

const brackets = Array.from({ length: 10 }, (_, i) => ({ label: `${i + 1}구간`, value: String(i + 1) }));
/** 한국장학재단 학자금 지원구간 조회 화면 (v1.0.0 피드백 F3.2) */
export const KOSAF_BRACKET_URL = "https://www.kosaf.go.kr/ko/tuition.do?pg=tuition04_09_01&type=tuition";

/** 학자금 지원구간 (Figma 166:1525): label, slider, and the guide box that opens KOSAF. */
export function IncomeBracketSelect({ value, onChange }: { value: number | null; onChange: (value: number | null) => void }) {
  return <View>
    <FieldLabel title="학자금 지원구간" hint="(선택)" onClear={value ? () => onChange(null) : undefined} />
    <FigmaSlider accessibilityLabel="학자금 지원구간 선택" steps={brackets} value={value ? String(value) : ""} onChange={v => onChange(v ? Number(v) : null)} />
    <KosafBracketLink />
  </View>;
}

/** 내 지원구간을 한국장학재단에서 확인하는 안내 (Figma 166:1544) */
export function KosafBracketLink() {
  return <View style={styles.guideMargin}><GuideBox>
    <GuideLink accessibilityLabel="내 지원구간 확인하기, 한국장학재단 사이트가 열려요" onPress={() => { countOutboundClick({ source: 'other', linkKind: 'other' }); void WebBrowser.openBrowserAsync(KOSAF_BRACKET_URL).catch(() => Linking.openURL(KOSAF_BRACKET_URL)); }}>
      <Text style={styles.kosafText}>내 지원구간 확인하기</Text><FigmaIcon name="link" size={12} color={C.skyblue} />
    </GuideLink>
    <Text style={styles.kosafNote}>※ 한국장학재단 로그인 필요 (신규 산정 시 약 8주 소요)</Text>
  </GuideBox></View>;
}

const C = fig.color, T = fig.text;
const styles = StyleSheet.create({
  labelRow: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8, minHeight: 21 },
  label: { flexShrink: 1, ...T.bold15, color: C.black }, // 166:1528
  hint: { ...T.body13, color: C.gray66 }, // 166:1529
  clear: { paddingHorizontal: 4 },
  clearText: { ...T.bold13, color: C.gray66 }, // 166:1532
  guideMargin: { paddingTop: 16 },
  guide: { gap: 2, paddingVertical: 8, paddingLeft: 16, paddingRight: 12, borderRadius: 16, backgroundColor: C.secondary4 },
  guideRow: { flexDirection: "row", alignItems: "center", gap: 4, minHeight: 18 },
  link: { flexDirection: "row", alignItems: "center", gap: 4 },
  linkText: { ...T.meta12, color: C.skyblue },
  kosafText: { ...T.meta12, color: C.skyblue }, // 166:1554
  kosafNote: { ...T.meta12, color: C.gray66, paddingLeft: 16 }, // 166:1550
  statusBlock: { gap: 12 },
  status: { gap: 8 },
  statusLabel: { ...T.bold14, color: C.ink }, // 173:742
  field: { height: 44, borderRadius: 12, backgroundColor: C.chipFill, paddingHorizontal: 12, flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 }, // 173:743
  fieldText: { flex: 1, ...T.body13, color: C.ink },
  placeholder: { color: C.inkMuted },
  statusNote: { ...T.body12, color: C.inkMuted }, // 173:751
});
