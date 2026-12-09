import React from "react";
import { Platform, Pressable, StyleSheet, View } from "react-native";
import Text from "./Text";
import { fig } from "@/constants/theme";

export type SliderStep = { label: string; value: string };

/**
 * Figma slider 166:1533–166:1541: the chosen step's label above a 6px track, the chosen part in
 * the slider fill, a 24px white knob, the first and last steps' labels under the ends.
 * `value` "" is no answer: no knob, an empty track and 선택 안 함 (the frame does not draw this state).
 * Each step is a tap target. Native screen readers adjust it one step at a time; react-native-web has no
 * accessibility actions, so on web each step is a named radio instead.
 */
const web = Platform.OS === "web";
export default function FigmaSlider({ steps, value, onChange, accessibilityLabel }: { steps: SliderStep[]; value: string; onChange: (value: string) => void; accessibilityLabel: string }) {
  const index = value ? steps.findIndex(step => step.value === value) : -1;
  const chosen = index >= 0 ? steps[index] : undefined;
  const share = steps.length > 1 && index >= 0 ? index / (steps.length - 1) : 0;
  const move = (delta: number) => { const next = steps[Math.min(steps.length - 1, Math.max(0, index < 0 ? 0 : index + delta))]; if (next && (index >= 0 || delta > 0)) onChange(next.value); };
  return <View>
    <Text style={[styles.current, !chosen && styles.none]}>{chosen?.label ?? "선택 안 함"}</Text>
    <View {...(web ? {} : { accessibilityRole: "adjustable" as const, accessibilityLabel, accessibilityValue: { text: chosen?.label ?? "선택 안 함" }, accessibilityActions: [{ name: "increment" }, { name: "decrement" }], onAccessibilityAction: (e: { nativeEvent: { actionName: string } }) => move(e.nativeEvent.actionName === "increment" ? 1 : -1) })} style={styles.frame}>
      <View style={styles.track}>
        <View style={styles.base} />
        {chosen && <View style={[styles.fill, { width: `${share * 100}%` }]} />}
        {chosen && <View pointerEvents="none" style={[styles.knob, { left: `${share * 100}%` }]} />}
        <View style={styles.zones} accessibilityRole={web ? "radiogroup" : undefined} accessibilityLabel={web ? accessibilityLabel : undefined}>{steps.map(step => <Pressable key={step.value} {...(web ? { accessibilityRole: "radio" as const, accessibilityLabel: step.label, accessibilityState: { checked: step.value === chosen?.value } } : { accessibilityElementsHidden: true, importantForAccessibility: "no" as const })} onPress={() => onChange(step.value)} style={styles.zone} />)}</View>
      </View>
    </View>
    <View style={styles.labels}>
      <Text style={styles.end}>{steps[0]?.label}</Text>
      <Text style={styles.end}>{steps[steps.length - 1]?.label}</Text>
    </View>
  </View>;
}

const C = fig.color;
const styles = StyleSheet.create({
  current: { ...fig.text.bold14, color: C.black, marginTop: 12 }, // 166:1534
  none: { ...fig.text.body14, color: C.gray66 },
  frame: { paddingTop: 24, paddingBottom: 9, paddingHorizontal: 12 }, // 166:1535
  track: { height: 6, justifyContent: "center" },
  base: { position: "absolute", left: 0, right: 0, height: 6, borderRadius: 3, backgroundColor: C.grayE8 },
  fill: { position: "absolute", left: 0, height: 6, borderRadius: 3, backgroundColor: C.sliderFill },
  knob: { position: "absolute", width: 24, height: 24, marginLeft: -12, borderRadius: 12, backgroundColor: C.white, borderWidth: 1, borderColor: C.grayE8, boxShadow: fig.shadow.knob }, // 166:1537
  zones: { ...StyleSheet.absoluteFillObject, flexDirection: "row", marginVertical: -19 },
  zone: { flex: 1 },
  labels: { flexDirection: "row", justifyContent: "space-between", marginTop: 7 }, // 166:1538
  end: { ...fig.text.meta12, color: C.gray66 },
});
