import React, { useEffect, useRef, useState } from "react";
import { Image, Pressable, ScrollView, StyleSheet, View } from "react-native";
import Modal from "./Modal";
import { useIsFocused } from "@react-navigation/native";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { fig } from "@/constants/theme";
import { CATEGORY_STYLE } from "@/constants/categoryStyle";
import { api, ApiRequestError, type Survey } from "@/lib/api";
import { useAuthStore } from "@/store/auth";
import { whenNoPopup } from "@/lib/popups";
import { availableSurvey, surveyQuestion } from "@/lib/survey";
import Text from "./Text";
import Tappable from "./Tappable";
import { figmaAssets, FigmaIcon } from "./FigmaUI";

type Surface = "home" | "interest";
type Session = { survey: Survey; owner: string };
const pictures = { policy: require("../assets/categories/policy.png"), books: figmaAssets.books, welcome: figmaAssets.welcome, benefit: figmaAssets.benefit };
const art = [CATEGORY_STYLE.education.image, figmaAssets.scholarship, figmaAssets.benefit, CATEGORY_STYLE.employment.image];
const choiceArt: Record<string, number> = { 어학: 0, 자격증: 1, 여행: 2, 취업: 3 };

export function useQuickSurvey(surface: Surface, enabled: boolean, inView = false) {
  const owner = useAuthStore(s => s.user?.id);
  const restoring = useAuthStore(s => s.isLoading || s.sessionError);
  const focused = useIsFocused();
  const queryKey = ["quick-survey", owner, surface];
  const client = useQueryClient();
  const [session, setSession] = useState<Session | null>(null);
  /** The interest survey the server counted as shown: it is not offered again, so it is kept until it was. */
  const [claimed, setClaimed] = useState<Session | null>(null);
  const seen = useRef("");
  const claiming = useRef(false);
  const canRead = !!owner && enabled && !restoring && focused;
  const query = useQuery({
    queryKey, queryFn: ({ signal }) => api.getSurvey(surface, signal),
    enabled: canRead && !session && !claimed, staleTime: 30_000, retry: false, gcTime: 0,
  });
  const value = claimed?.owner === owner ? availableSurvey(claimed?.survey) : query.isError ? null : availableSurvey(query.data?.survey);
  const id = value?.id;
  useEffect(() => { setSession(null); setClaimed(null); seen.current = ""; }, [owner]);
  useEffect(() => {
    if (!canRead || !inView || !id || !owner || session || claimed || (surface === "home" && seen.current === id)) return;
    if (surface === "home") {
      seen.current = id;
      void api.surveyAction(id, "show").catch(() => { if (seen.current === id) seen.current = ""; });
      return;
    }
    // Verify the quiet interval again on the server immediately before display.
    // No popup while the user is in another screen or using search.
    let cancel = () => {};
    const timer = setTimeout(() => { cancel = whenNoPopup(() => {
      if (claiming.current || !value || seen.current === id) return;
      claiming.current = true;
      void api.surveyAction(id, "show").then(() => {
        if (owner !== useAuthStore.getState().user?.id) return;
        seen.current = id;
        setClaimed({ survey: value, owner });
      }).catch(() => {}).finally(() => { claiming.current = false; });
    }); }, 900);
    return () => { clearTimeout(timer); cancel(); };
  }, [canRead, owner, surface, inView, id, session, value, claimed]);
  // Its own turn: the answer may take longer than the first one lasts. Someone
  // who left the screen meanwhile sees it on the way back.
  useEffect(() => {
    if (!canRead || !inView || !claimed || !value || session) return;
    return whenNoPopup(() => setSession(claimed));
  }, [canRead, inView, claimed, value, session]);
  useEffect(() => {
    if (!id || !value || !canRead) return;
    // Recheck at the end of the current KST day. Long campaigns use the
    // same timer and avoid overflow on mobile JS engines.
    const endOfDay = Math.floor((Date.now() + 9 * 3600_000) / 86_400_000 + 1) * 86_400_000 - 9 * 3600_000;
    const timer = setTimeout(() => { void client.invalidateQueries({ queryKey: ["quick-survey", owner, surface] }); }, Math.max(1, endOfDay - Date.now()));
    return () => clearTimeout(timer);
  }, [id, canRead, owner, value, surface, client, query.dataUpdatedAt]);
  function open() {
    if (!owner || !value || session || !canRead || !availableSurvey(value)) return;
    setSession({ survey: value, owner });
    void api.surveyAction(value.id, "start").catch(() => {});
  }
  function clear() {
    setClaimed(null);
    client.setQueryData(queryKey, { survey: null });
  }
  const banner = !value || !owner || surface !== "home" || restoring ? null : {
    key: "survey", label: `빠른 설문, ${value.title}`, badge: value.questions.length === 1 ? "한 문항 설문" : "빠른 설문",
    title: value.title, caption: value.caption, image: pictures[value.art], onPress: open,
  };
  const dialog = session && session.owner === owner && canRead ? <SurveySheet key={session.survey.id}
    session={session} popup={surface === "interest"} completed={clear} close={() => {
      if (surface === "interest") clear();
      setSession(null);
    }} /> : null;
  return { banner, dialog, refresh: () => { if (canRead) void query.refetch(); } };
}

function SurveySheet({ session, popup, completed, close }: {
  session: Session; popup: boolean; completed: () => void; close: () => void;
}) {
  const { owner, survey } = session;
  const insets = useSafeAreaInsets();
  const [previous, setPrevious] = useState<number[]>([]);
  const [selected, select] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [success, setSuccess] = useState(false);
  const [error, setError] = useState("");
  const locked = useRef(false);
  const question = surveyQuestion(survey, previous);
  if (!question) return null;
  const branched = question.next.some(n => n != null);
  const hasNext = selected === null ? branched : question.next[selected] != null;
  const cards = !previous.length && !popup;
  const showArt = cards && question.options.every(text => Object.prototype.hasOwnProperty.call(choiceArt, text));
  function dismiss() {
    if (locked.current) return;
    if (!success && useAuthStore.getState().user?.id === owner) void api.surveyAction(survey.id, "dismiss").catch(() => {});
    close();
  }
  async function next(answer: number | null) {
    if (answer == null || !question || locked.current || owner !== useAuthStore.getState().user?.id) return;
    const answers = [...previous, answer];
    if (question.next[answer] != null) { setPrevious(answers); select(null); setError(""); return; }
    locked.current = true;
    setBusy(true); setError("");
    try {
      const result = await api.surveyAction(survey.id, "complete", answers);
      if (owner !== useAuthStore.getState().user?.id) return;
      if (!result.completed) throw new Error();
      setSuccess(true);
      completed();
    } catch (e) {
      if (e instanceof ApiRequestError && e.status === 409) {
        completed(); setError("이미 응답했거나 참여 기간이 끝났어요.");
      } else setError("답변을 보내지 못했어요. 다시 시도해 주세요.");
    } finally { locked.current = false; setBusy(false); }
  }
  return <Modal transparent visible statusBarTranslucent animationType="fade" onRequestClose={dismiss}>
    <View style={[s.overlay, popup && s.center]}>
      <Pressable style={StyleSheet.absoluteFillObject} accessibilityLabel="설문 닫기" accessibilityRole="button" onPress={dismiss} />
      <View accessibilityViewIsModal style={[s.sheet, popup && s.popup, { paddingBottom: popup ? 20 : Math.max(20, insets.bottom) }]}>
        <ScrollView showsVerticalScrollIndicator={false} contentContainerStyle={{ gap: 14 }}>
          {success ? <View style={s.thanks}>
            <Image source={figmaAssets.welcome} style={s.welcome} resizeMode="contain" />
            <Text accessibilityRole="header" style={s.title}>답변해 주셔서 고마워요</Text>
            <Text style={[s.muted, { textAlign: "center" }]}>보내주신 의견은 앞으로 어떤 혜택을{"\n"}준비할지 정할 때 참고할게요.</Text>
            <Tappable accessibilityRole="button" style={[s.send, { width: "100%" }]} onPress={dismiss}><Text style={s.sendText}>{popup ? "탐색으로 돌아가기" : "홈으로 돌아가기"}</Text></Tappable>
          </View> : <>
            <View style={s.bar}>
              {previous.length > 0 && <Tappable accessibilityRole="button" accessibilityLabel="이전 질문" hitSlop={10} disabled={busy} onPress={() => {
                select(previous[previous.length - 1]); setPrevious(previous.slice(0,-1)); setError("");
              }}><FigmaIcon name="back" color={C.black} /></Tappable>}
              <Text style={s.kicker}>{popup ? "한 번만 골라 주세요" : `빠른 설문　${previous.length + 1} / ${previous.length + (hasNext ? 2 : 1)}`}</Text>
              <View style={{ flex: 1 }} />
              <Tappable accessibilityLabel="닫기" accessibilityRole="button" onPress={dismiss} hitSlop={10}><FigmaIcon name="close" size={17} color={C.deepGray} /></Tappable>
            </View>
            <Text style={s.title} accessibilityRole="header">{question.text}</Text>
            <Text style={s.muted}>{popup ? "하나를 누르면 바로 답변이 전송돼요." : "가장 필요한 한 가지를 골라 주세요."}</Text>
            <View style={cards ? s.grid : s.list}>{question.options.map((text, i) => <Tappable accessibilityRole="button" accessibilityState={{ selected: i === selected }} disabled={busy}
              key={i} style={[s.option, cards && s.card, i === selected && s.picked]} onPress={() => { select(i); if (popup) void next(i); }}>
              {showArt && <Image source={art[choiceArt[text]]} style={s.art} resizeMode="contain" />}
              <Text style={s.optionText}>{text}</Text>
              {popup ? <FigmaIcon name="arrow" size={14} /> : <View style={[s.check, cards && s.corner, selected === i && s.filled]}>
                {selected === i && <FigmaIcon name="check" size={11} color={C.white} />}
              </View>}
            </Tappable>)}</View>
            {error ? <Text accessibilityRole="alert" style={s.error}>{error}</Text> : null}
            <View style={s.actions}>
              <Tappable accessibilityRole="button" style={s.skip} onPress={dismiss} disabled={busy}><Text style={s.muted}>{popup ? "지금은 건너뛰기" : "건너뛰기"}</Text></Tappable>
              {!popup && <Tappable accessibilityRole="button" style={[s.send, { flex: 1 }, (selected == null || busy) && s.off]}
                disabled={selected == null || busy} onPress={() => void next(selected)}><Text style={s.sendText}>{busy ? "보내는 중" : hasNext ? "다음" : "답변 보내기"}</Text></Tappable>}
            </View>
            <Text style={s.note}>응답은 혜택 기획에만 참고해요. 알림 설정은 그대로예요.</Text>
          </>}
        </ScrollView>
      </View>
    </View>
  </Modal>;
}

const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  overlay: { flex: 1, justifyContent: "flex-end", alignItems: "center", backgroundColor: C.dimConsent },
  center: { justifyContent: "center", paddingHorizontal: 20 },
  sheet: { maxHeight: "90%", width: "100%", maxWidth: 520, paddingHorizontal: 22, paddingTop: 20, borderTopLeftRadius: 24, borderTopRightRadius: 24, backgroundColor: C.white },
  popup: { maxWidth: 398, borderRadius: 22 },
  bar: { flexDirection: "row", alignItems: "center", minHeight: 26, gap: 8 },
  kicker: { ...T.bold12, color: C.deepGreen },
  title: { ...T.bold20, color: C.black },
  muted: { ...T.body13, color: C.gray66 },
  grid: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
  list: { gap: 8 },
  option: { minHeight: 54, padding: 13, flexDirection: "row", alignItems: "center", justifyContent: "space-between", borderWidth: 1, borderRadius: 14, borderColor: C.grayE8, gap: 8 },
  card: { flexBasis: "45%", flexGrow: 1, flexDirection: "column", paddingTop: 20, minHeight: 78, justifyContent: "center", backgroundColor: C.grayF7 },
  picked: { borderColor: C.primary, backgroundColor: C.secondary4 },
  optionText: { ...T.bold14, color: C.black, flexShrink: 1, textAlign: "center" },
  art: { width: 54, height: 54 },
  check: { width: 18, height: 18, borderRadius: 9, borderWidth: 1, borderColor: C.grayC8, alignItems: "center", justifyContent: "center" },
  corner: { position: "absolute", right: 10, top: 10 },
  filled: { borderColor: C.primary, backgroundColor: C.primary },
  actions: { flexDirection: "row", justifyContent: "center", alignItems: "center", gap: 10 },
  skip: { minHeight: 48, paddingHorizontal: 12, justifyContent: "center" },
  send: { minHeight: 48, backgroundColor: C.navy, justifyContent: "center", alignItems: "center", borderRadius: 14 },
  sendText: { ...T.bold14, color: C.white },
  off: { opacity: 0.36 },
  note: { ...T.body11, color: C.deepGray, textAlign: "center" },
  error: { ...T.body12, color: C.danger },
  thanks: { alignItems: "center", gap: 13, paddingVertical: 12 },
  welcome: { width: 98, height: 98 },
});
