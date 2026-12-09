import React, { useEffect, useState } from "react";
import { Image, Modal, Pressable, StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import Text from "./Text";
import Tappable from "./Tappable";
import { api, type ApplicationDetail } from "@/lib/api";
import { dismissResume, readResumeDismissed } from "@/lib/resumeDismissal";
import { fig } from "@/constants/theme";

const briefcase = require("../assets/figma/icon-briefcase.png");

/** At most once per app launch; 닫기 also waits for the next launch. */
let shownThisLaunch = false;

/**
 * 이어 신청 팝업 (Figma 174:896): the member's most recently updated application still in
 * progress, unless 다시 보지 않기 was chosen for it on this device. `inProgress`: the home's filter.
 */
export default function ResumeApplicationDialog({ userId, items, inProgress }: { userId?: string; items?: ApplicationDetail[]; inProgress: (item: ApplicationDetail) => boolean }) {
  const router = useRouter();
  const [dismissed, setDismissed] = useState<string[] | null>(null);
  const [open, setOpen] = useState(false);
  useEffect(() => { setDismissed(null); if (userId) void readResumeDismissed(userId).then(setDismissed); }, [userId]);
  const target = userId && dismissed && !shownThisLaunch
    ? (items ?? []).filter(item => inProgress(item) && !item.withheld && !dismissed.includes(item.program_id)).sort((a, b) => Date.parse(b.updated_at) - Date.parse(a.updated_at))[0]
    : undefined;
  const [shown, setShown] = useState<ApplicationDetail | undefined>();
  const progress = useQuery({ queryKey: ["program-progress", userId, target?.program_id ?? shown?.program_id], queryFn: () => api.getProgramProgress((target ?? shown)!.program_id), enabled: !!(target ?? shown), retry: false });
  // Opens once the stage is known (or could not be read), so the card never grows while shown.
  useEffect(() => { if (!target || shownThisLaunch || !progress.isFetched) return; shownThisLaunch = true; setShown(target); setOpen(true); }, [target, progress.isFetched]);
  const stage = progress.data?.stages.find(s => s.state === "current")?.label;
  const close = () => setOpen(false);
  const neverAgain = () => { if (userId && shown) void dismissResume(userId, shown.program_id); setOpen(false); };
  const resume = () => { setOpen(false); if (shown) router.push(`/apply-assistant?programId=${shown.program_id}`); };
  return <Modal visible={open && !!shown} transparent animationType="fade" onRequestClose={close} statusBarTranslucent>
    <View style={s.backdrop}>
      <Pressable style={StyleSheet.absoluteFill} onPress={close} accessibilityRole="button" accessibilityLabel="닫기" />
      {shown && <View style={s.card} accessibilityViewIsModal accessibilityRole="alert">
        <View style={s.tile}><Image source={briefcase} style={s.icon} resizeMode="contain" accessibilityIgnoresInvertColors /></View>
        <Text accessibilityRole="header" style={s.title}>완료되지 않은{"\n"}신청 중 혜택이 있어요</Text>
        <View style={s.target}>
          <Text numberOfLines={2} style={s.program}>{shown.program_title}</Text>
          {stage ? <Text style={s.stage}>{stage} 단계에서 멈췄어요</Text> : null}
        </View>
        <Tappable accessibilityRole="button" onPress={resume} style={s.primary} feedback="opacity"><Text style={s.primaryText}>이어서 신청하기</Text></Tappable>
        <View style={s.footer}>
          <Tappable accessibilityRole="button" onPress={neverAgain} style={s.textButton}><Text style={s.textButtonText}>다시 보지 않기</Text></Tappable>
          <Tappable accessibilityRole="button" onPress={close} style={s.textButton}><Text style={s.textButtonText}>닫기</Text></Tappable>
        </View>
      </View>}
    </View>
  </Modal>;
}

// 174:896: 313 wide, radius 20, padding 28/20/8; tile 174:898; button 174:905; text buttons 174:907.
const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  backdrop: { flex: 1, backgroundColor: C.dimPopup, alignItems: "center", justifyContent: "center", padding: 24 },
  card: { width: 313, maxWidth: "100%", backgroundColor: C.white, borderRadius: 20, paddingTop: 28, paddingHorizontal: 20, paddingBottom: 8 },
  tile: { width: 48, height: 48, borderRadius: 16, backgroundColor: C.iconTile, alignItems: "center", justifyContent: "center", alignSelf: "center" },
  icon: { width: 24, height: 24 },
  title: { ...T.bold18Tight, color: C.black, textAlign: "center", paddingTop: 16 },
  target: { paddingTop: 8, gap: 3, alignItems: "center" },
  program: { ...T.body14, color: C.ink, textAlign: "center" },
  stage: { ...T.body13, color: C.slate2, textAlign: "center" },
  primary: { marginTop: 24, height: 48, borderRadius: 12, backgroundColor: C.navy, alignItems: "center", justifyContent: "center" },
  primaryText: { ...T.bold16, color: C.white },
  footer: { flexDirection: "row", justifyContent: "space-between", paddingTop: 4 },
  textButton: { minHeight: 44, paddingHorizontal: 4, alignItems: "center", justifyContent: "center" },
  textButtonText: { ...T.body13, color: C.deepGray, textAlign: "center" },
});
