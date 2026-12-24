import React, { createContext, useContext } from "react";
import { Text as NativeText, StyleSheet, type TextProps } from "react-native";
import { fig } from "@/constants/theme";

// Nested text inherits size and colour from its parent, so only the outermost Text sets the defaults.
const Nested = createContext(false);

/** The largest text setting every bar, button, chip and card is laid out for: the top of iOS's normal sizes.
 * The accessibility sizes go to 3.1 and cut titles, tabs and buttons, so text stops growing here. */
export const LAYOUT_TEXT_SCALE = 1.35;
/** Running text that wraps freely and pushes nothing off the screen (WCAG 1.4.4: 200 %). */
export const READING_TEXT_SCALE = 2;
const TextScale = createContext(LAYOUT_TEXT_SCALE);
/** Text to read, not to press: a notice, an article, a summary. */
export function ReadingText({ children }: { children: React.ReactNode }) {
  return <TextScale.Provider value={READING_TEXT_SCALE}>{children}</TextScale.Provider>;
}

/** Figma uses Pretendard throughout, including Korean labels. Unstyled text is the Figma body 34065:2950 (13/20, Black). */
export default function Text({ style, children, ...props }: TextProps) {
  const nested = useContext(Nested);
  const scale = useContext(TextScale);
  const flat = StyleSheet.flatten(style);
  const weight = Number(flat?.fontWeight ?? 400);
  const fontFamily = FAMILY[Math.min(700, Math.max(300, Math.round(weight / 100) * 100))];
  const defaults = nested ? null : [{ color: fig.color.black }, flat?.fontSize == null ? BODY : null];
  return <NativeText maxFontSizeMultiplier={scale} {...props} style={[{ fontFamily, includeFontPadding: false }, defaults, style, { fontFamily, fontWeight: "normal" }]}>
    {nested ? children : <Nested.Provider value>{children}</Nested.Provider>}
  </NativeText>;
}

// The five Pretendard cuts the .fig uses (Light 300 through Bold 700), all bundled in assets/fonts.
const FAMILY: Record<number, string> = { 300: "Pretendard-Light", 400: "Pretendard", 500: "Pretendard-Medium", 600: "Pretendard-SemiBold", 700: "Pretendard-Bold" };
const BODY = { fontSize: fig.text.body13.fontSize, lineHeight: fig.text.body13.lineHeight };
