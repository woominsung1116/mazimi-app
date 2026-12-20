import React from "react";
import { Image, StyleSheet, View } from "react-native";
import { FigmaIcon } from "./FigmaUI";
import { fig } from "@/constants/theme";
import { studyPurposes, type StudyPurpose } from "@/lib/goalChoice";
import Tappable from "./Tappable";
import Text from "./Text";

type Props = { original: string; choose?: (choice: StudyPurpose | null) => void; disabled?: boolean };
export default function GoalChoice({ original, choose, disabled }: Props) {
  return <View style={s.wrapper}>
    <View style={s.sent}><Text style={s.prompt}>{original}</Text></View>
    <View style={s.sender}>
      <Image source={require("../assets/figma/agent-sender.png")} style={s.image} />
      <Text style={s.name}>마지미 비서</Text>
    </View>
    <Text accessibilityLiveRegion="polite" style={s.question}>어떤 목적으로 영어를 공부하고 싶으세요?</Text>
    {choose && <View style={s.buttons}>
      {[...studyPurposes, null].map(choice => <Tappable key={choice?.label ?? "custom"} accessibilityRole="button"
        disabled={disabled} onPress={() => choose(choice)} style={s.choice}>
        <FigmaIcon name={choice?.icon ?? "arrow"} size={17} color={C.secondary} />
        <Text style={s.title}>{choice?.label ?? "직접 입력"}</Text>
      </Tappable>)}
    </View>}
  </View>;
}
const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  wrapper: { gap: 12 },
  sent: { alignSelf: "flex-end", maxWidth: "85%", paddingVertical: 11, paddingHorizontal: 15, borderRadius: 16, borderBottomRightRadius: 4, backgroundColor: C.navy },
  prompt: { ...T.semibold14, color: C.white },
  sender: { flexDirection: "row", alignItems: "center", gap: 7, marginTop: 6 },
  image: { width: 22, height: 22 },
  name: { ...T.bold14, color: C.black },
  question: { ...T.body16, color: C.black },
  buttons: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  choice: { flexGrow: 1, flexBasis: "46%", minHeight: 48, flexDirection: "row", alignItems: "center", gap: 8, paddingHorizontal: 14, borderRadius: 14, borderWidth: 1, borderColor: C.grayE8, backgroundColor: C.white },
  title: { ...T.semibold14, color: C.navy },
});
