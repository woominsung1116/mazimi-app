import React, { useEffect } from "react";
import { Modal as NativeModal, type ModalProps } from "react-native";
import { popupOpened } from "@/lib/popups";

/** react-native's Modal, counted while it is up so that no pop-up opens over it by itself. Use this one everywhere. */
export default function Modal(props: ModalProps) {
  const up = props.visible !== false;
  useEffect(() => up ? popupOpened() : undefined, [up]);
  return <NativeModal {...props} />;
}
