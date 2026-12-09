/**
 * 보관함 서류 보기 — /vault-viewer?id=<entry id>
 *
 * Decrypts one vault file to a temp copy (cache/vault_tmp, lib/vault.ts) and
 * shows it inside the app: images directly, PDFs as pages drawn by the form
 * helper's renderer (pdf.js in a sandboxed WebView; the bytes stay in the
 * process). Other formats (HWP) open through 저장·공유. Screen capture and the
 * app-switcher snapshot are blocked while this screen is focused. The temp copy
 * is deleted when the screen closes; the startup sweep removes it otherwise.
 * A password-protected PDF (정부24 downloads) asks for its password; it goes to
 * the renderer for this view only and is never stored or logged. Cancel or
 * MAX_PASSWORD_TRIES wrong answers fall back to 저장·공유.
 */
import React, { useCallback, useEffect, useRef, useState } from "react";
import { ActivityIndicator, Image, Platform, ScrollView, StyleSheet, View, useWindowDimensions } from "react-native";
import { useFocusEffect, useLocalSearchParams } from "expo-router";
import * as FileSystem from "expo-file-system/legacy";
import * as Sharing from "expo-sharing";
import * as ScreenCapture from "expo-screen-capture";
import Text from "@/components/Text";
import Tappable from "@/components/Tappable";
import { ScreenHeader, ui } from "@/components/FigmaUI";
import PdfRenderer, { type PasswordAnswer, type RenderJob, type RenderedPage } from "@/components/formFill/PdfRenderer";
import { useConfirmDialog } from "@/components/ConfirmDialog";
import { decryptVaultFile, loadVaultDocuments, VaultFileMissingError, type StoredDocument } from "@/lib/vault";
import { useAuthStore } from "@/store/auth";
import { fig } from "@/constants/theme";

type Phase =
  | { kind: "loading" }
  | { kind: "image"; ratio: number }
  | { kind: "pdf"; pages: RenderedPage[] | null }
  | { kind: "other"; message: string }
  | { kind: "error"; message: string };

const MAX_PASSWORD_TRIES = 3;

const isPdf = (doc: StoredDocument) => doc.mimeType === "application/pdf" || /\.pdf\.enc$/i.test(doc.fileUri ?? "");
const isImage = (doc: StoredDocument) => !!doc.mimeType?.startsWith("image/");

export default function VaultViewerScreen() {
  const { id } = useLocalSearchParams<{ id?: string }>();
  const userId = useAuthStore(s => s.user?.id);
  const { width } = useWindowDimensions();
  const [doc, setDoc] = useState<StoredDocument | null>(null);
  const [phase, setPhase] = useState<Phase>({ kind: "loading" });
  const [uri, setUri] = useState<string | null>(null);
  const [job, setJob] = useState<RenderJob | null>(null);
  const temp = useRef<string | null>(null);
  const confirm = useConfirmDialog();
  const ask = confirm.ask;
  const wrongPasswords = useRef(0);

  // 화면에 있는 동안만 캡처와 앱 전환 미리보기를 막는다
  useFocusEffect(useCallback(() => {
    void ScreenCapture.preventScreenCaptureAsync("vault-viewer").catch(() => {});
    if (Platform.OS === "ios") void ScreenCapture.enableAppSwitcherProtectionAsync(0.6).catch(() => {});
    return () => {
      void ScreenCapture.allowScreenCaptureAsync("vault-viewer").catch(() => {});
      if (Platform.OS === "ios") void ScreenCapture.disableAppSwitcherProtectionAsync().catch(() => {});
    };
  }, []));

  useEffect(() => {
    let live = true;
    (async () => {
      if (!userId || typeof id !== "string") { setPhase({ kind: "error", message: "서류를 찾지 못했어요." }); return; }
      const found = (await loadVaultDocuments(userId)).find(d => d.id === id) ?? null;
      if (!live) return;
      setDoc(found);
      if (!found?.fileUri) { setPhase({ kind: "error", message: "파일을 보관하지 않은 서류예요." }); return; }
      let copy: string;
      try { copy = await decryptVaultFile(userId, found); } catch (e) {
        if (live) setPhase({ kind: "error", message: e instanceof VaultFileMissingError ? e.message : "서류를 열지 못했어요. 다시 등록해 주세요." });
        return;
      }
      if (!live) { await FileSystem.deleteAsync(copy, { idempotent: true }).catch(() => {}); return; }
      temp.current = copy; setUri(copy);
      if (isImage(found)) {
        Image.getSize(copy, (w, h) => { if (live) setPhase({ kind: "image", ratio: w > 0 && h > 0 ? h / w : 1.4 }); }, () => { if (live) setPhase({ kind: "image", ratio: 1.4 }); });
      } else if (isPdf(found)) {
        const base64 = await FileSystem.readAsStringAsync(copy, { encoding: FileSystem.EncodingType.Base64 });
        if (!live) return;
        setPhase({ kind: "pdf", pages: null });
        setJob({ id: 1, base64 });
      } else {
        setPhase({ kind: "other", message: "이 형식은 앱에서 미리 볼 수 없어요. 저장·공유로 다른 앱에서 열어 주세요." });
      }
    })().catch(() => { if (live) setPhase({ kind: "error", message: "서류를 열지 못했어요. 다시 등록해 주세요." }); });
    return () => {
      live = false;
      const copy = temp.current; temp.current = null;
      if (copy) void FileSystem.deleteAsync(copy, { idempotent: true }).catch(() => {});
    };
  }, [userId, id]);

  const onPages = useCallback((_job: number, pages: RenderedPage[]) => { setJob(null); setPhase({ kind: "pdf", pages }); }, []);
  const onPassword = useCallback((_job: number, incorrect: boolean, answer: PasswordAnswer) => {
    if (incorrect) wrongPasswords.current += 1;
    if (wrongPasswords.current >= MAX_PASSWORD_TRIES) { answer(null); return; }
    ask({ title: "비밀번호", message: "", confirm: "열기", tone: "primary", input: { label: "비밀번호", error: incorrect ? "비밀번호가 맞지 않아요." : undefined }, onConfirm: password => answer(password), onCancel: () => answer(null) });
  }, [ask]);
  const onRenderError = useCallback(() => { setJob(null); setPhase({ kind: "other", message: "미리보기를 불러오지 못했어요. 저장·공유로 다른 앱에서 열어 주세요." }); }, []);

  const share = async () => {
    if (!uri || !doc) return;
    if (await Sharing.isAvailableAsync()) await Sharing.shareAsync(uri, { mimeType: doc.mimeType ?? undefined }).catch(() => {});
  };

  const pageWidth = width - 32;
  return <View style={ui.screen}>
    {job && <PdfRenderer job={job} width={pageWidth} onPages={onPages} onError={onRenderError} onPassword={onPassword} />}
    <ScreenHeader title={doc?.name ?? "서류 보기"} back />
    <ScrollView contentContainerStyle={[ui.content, { paddingTop: 12, gap: 12 }]}>
      {(phase.kind === "loading" || (phase.kind === "pdf" && !phase.pages)) && <ActivityIndicator color={fig.color.primary} style={{ paddingVertical: 40 }} />}
      {phase.kind === "image" && uri && <Image source={{ uri }} style={{ width: pageWidth, height: pageWidth * phase.ratio, borderRadius: 8, backgroundColor: fig.color.grayF7 }} resizeMode="contain" accessibilityLabel={doc?.name ?? "서류"} />}
      {phase.kind === "pdf" && phase.pages?.map((page, i) => <Image key={i} source={{ uri: page.uri }} style={[s.page, { width: pageWidth, height: pageWidth * (page.height / page.width) }]} accessibilityLabel={`${doc?.name ?? "서류"} ${i + 1}쪽`} />)}
      {(phase.kind === "other" || phase.kind === "error") && <Text style={[ui.muted, { paddingVertical: 24 }]} accessibilityRole={phase.kind === "error" ? "alert" : undefined}>{phase.message}</Text>}
    </ScrollView>
    {!!uri && <View style={s.footer}>
      <Tappable accessibilityRole="button" accessibilityLabel="저장·공유" onPress={() => void share()} style={ui.primaryButton} feedback="opacity">
        <Text style={ui.primaryButtonText}>저장·공유</Text>
      </Tappable>
    </View>}
    {confirm.dialog}
  </View>;
}

const s = StyleSheet.create({
  page: { borderWidth: 1, borderColor: fig.color.grayF1, backgroundColor: fig.color.white },
  footer: { paddingHorizontal: 16, paddingTop: 8, paddingBottom: 24 },
});
