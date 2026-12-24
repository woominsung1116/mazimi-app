import React from "react";
import { View, type StyleProp, type TextStyle } from "react-native";
import Text from "./Text";

/** "provider・date" on one line of a card. A long provider gives way: without its "모집 예정" an opening date reads as a deadline. */
export default function MetaLine({ provider, date, separator, gap = 0, style, separatorStyle, dateStyle }: { provider?: string | null; date?: string | null; separator?: string; gap?: number; style?: StyleProp<TextStyle>; separatorStyle?: StyleProp<TextStyle>; dateStyle?: StyleProp<TextStyle> }) {
  return <View style={{ flexDirection: "row", alignItems: "center", gap }}>
    {provider ? <Text style={[style, { flexShrink: 1 }]} numberOfLines={1}>{provider}</Text> : null}
    {provider && date && separator ? <Text style={[style, separatorStyle]}>{separator}</Text> : null}
    {date ? <Text style={[style, dateStyle, { flexShrink: 0 }]}>{date}</Text> : null}
  </View>;
}
