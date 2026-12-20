import React from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { fig } from "@/constants/theme";
import { displayTitle, type ApiProgram } from "@/lib/api";
import type { StatusRow } from "@/lib/detailStatus";
import { topicFor } from "@/lib/discovery";
import Text from "./Text";
import Tappable from "./Tappable";
import { FigmaIcon } from "./FigmaUI";

const labels = { pass: "맞음", fail: "맞지 않음", unknown: "확인 필요" } as const;
export function CheckBreakdown({ rows }: { rows: StatusRow[] }) {
  return <View style={s.tags} accessibilityLabel="확인한 항목별 상태">
    {(["pass", "fail", "unknown"] as const).map(mark => {
      const count = rows.filter(r => r.mark === mark).length;
      return count ? <Text key={mark} style={[s.tag, s[mark]]}>{labels[mark]} {count}개</Text> : null;
    })}
  </View>;
}

export function AlternativeLink({ program }: { program: ApiProgram }) {
  const router = useRouter();
  const topic = topicFor(displayTitle(program));
  if (!topic && !program.field_category) return null;
  return <View style={s.panel}>
    <Text style={s.title}>내 조건에 맞는 다른 혜택을 찾고 있나요?</Text>
    <Text style={s.text}>{topic?.label || program.field_label || "같은 분야"} 관련 혜택 중에서 조건이 맞지 않는 혜택은 빼고 찾아볼게요.</Text>
    <Tappable style={s.button} accessibilityRole="button" onPress={() => router.push({ pathname: "/similar-benefits", params: { programId: program.id } })}>
      <Text style={s.cta}>비슷한 혜택 찾기</Text><FigmaIcon name="arrow" size={15} color={C.white} />
    </Tappable>
  </View>;
}
const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  tags: { flexDirection: "row", flexWrap: "wrap", gap: 6 },
  tag: { ...T.semibold12, paddingVertical: 5, paddingHorizontal: 10, borderRadius: 12, overflow: "hidden" },
  pass: { color: C.deepGreen, backgroundColor: C.secondary8 },
  fail: { color: C.danger, backgroundColor: C.inputError },
  unknown: { color: C.gray66, backgroundColor: C.grayF7 },
  panel: { backgroundColor: C.secondary4, borderWidth: 1, borderColor: C.secondary4, borderRadius: fig.component.banner.radius, padding: 16, gap: 7 },
  title: { ...T.bold16, color: C.black },
  text: { ...T.body13, color: C.gray66 },
  button: { marginTop: 6, minHeight: 46, borderRadius: 12, flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 6, backgroundColor: C.deepGreen },
  cta: { ...T.bold14, color: C.white },
});
