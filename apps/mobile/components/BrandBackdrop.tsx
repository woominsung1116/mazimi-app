import React from "react";
import { Image, StyleSheet, useWindowDimensions, View } from "react-native";
import Text from "./Text";
import { colors, fig } from "@/constants/theme";

/**
 * 09 로그인 (166:1600): logo and tagline at the frame's height ratio, behind 약관 동의 and 로그인.
 * `splash` keeps the start-up geometry (28015:2403) that lines up with the native splash logo. System bars remain native.
 */
export default function BrandBackdrop({ splash = false }: { splash?: boolean }) {
  const { height } = useWindowDimensions();
  return <View pointerEvents="none" style={[StyleSheet.absoluteFill, { backgroundColor: splash ? colors.primary : colors.loginBackground }]}>
    <View style={[styles.brand, splash ? styles.splashBrand : null, { top: height * (splash ? 349 / 812 : BRAND_TOP) }]}>
      <Image source={require("../assets/figma/logo-white.png")} accessibilityLabel="마지미" resizeMode="contain" style={splash ? styles.splashLogo : styles.logo} />
      <Text style={splash ? styles.splashTagline : styles.tagline}>당신에게 꼭 맞는 혜택이 마중 나오는 순간</Text>
    </View>
  </View>;
}

/** Top of the logo (214) and of the login block (445) in the 734-high frame. */
export const BRAND_TOP = 214 / 734;
export const LOGIN_TOP = 445 / 734;

const styles = StyleSheet.create({
  brand: { position: "absolute", left: 16, right: 16, alignItems: "center", gap: 17 },
  logo: { width: 184, height: 54 }, // 166:1602
  tagline: { ...fig.text.body14, color: fig.color.white80, textAlign: "center" }, // 166:1604
  splashBrand: { gap: 16 }, splashLogo: { width: 163, height: 48 },
  splashTagline: { ...fig.text.body13, color: colors.onPrimary, textAlign: "center" }, // 32002:722
});
