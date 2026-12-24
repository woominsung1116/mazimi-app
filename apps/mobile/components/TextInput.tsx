import React, { forwardRef } from "react";
import { TextInput as NativeTextInput, type TextInputProps } from "react-native";
import { LAYOUT_TEXT_SCALE } from "./Text";

/** Every input of the app: typed text follows the text size as far as the fields are laid out for (components/Text). */
const TextInput = forwardRef<NativeTextInput, TextInputProps>(function TextInput(props, ref) {
  return <NativeTextInput maxFontSizeMultiplier={LAYOUT_TEXT_SCALE} {...props} ref={ref} />;
});
type TextInput = NativeTextInput;
export default TextInput;
