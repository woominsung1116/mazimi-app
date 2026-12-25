import React, { useCallback, useEffect, useRef, useState } from 'react';
import { Image, Keyboard, KeyboardAvoidingView, Platform, ScrollView, StyleSheet, View } from 'react-native';
import TextInput from '@/components/TextInput';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { useFocusEffect, useLocalSearchParams, useRouter } from 'expo-router';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import Text from '@/components/Text';
import ReportAnswer from '@/components/ReportAnswer';
import { EmptyState, ui } from '@/components/FigmaUI';
import Tappable from '@/components/Tappable';
import { fig } from '@/constants/theme';
import { AssistantAnswer, ConfirmationCard, ExternalInfoCards, ResultCard, RunTimeline } from '@/components/AgentCards';
import AgentJourney from '@/components/AgentJourney';
import { api, type ApplicationPreparation } from '@/lib/api';
import { asksToPrepare } from '@/lib/applicationGuide';
import { formIntent, sameFormPlan, selectFormTool, webTarget, type FormIntent } from '@/lib/formFill/routing';
import { prepareBlank, loadRemembered } from '@/lib/formFill/device';
import { templateSource } from '@/lib/formFill/pdf';
import { streamAgentRun } from '@/lib/agentStream';
import type { AgentConfirmation, AgentRun } from '@/lib/agentTypes';
import { approvalBody, asksForForm, formChoices, type BenefitRow, draftRoute, goalChips, pendingCards, initialTimeline, isResting, journeyGoal, journeyOf, newIdempotencyKey, pollBudgetMs, pollDelaysMs, officialHandoffUrl, pollUntilResting, reduceTimeline, routeAfterApproval, STILL_RUNNING_MESSAGE, timelineFromRun, type Timeline } from '@/lib/agent';
import { useAuthStore } from '@/store/auth';
import { calendarEventOf, calendarNotice } from '@/lib/calendarEvent';
import { addEventOnThisDevice } from '@/lib/deviceCalendar';
import NonMemberState from '@/components/NonMemberState';
import AssistantBriefingCard from '@/components/AssistantBriefingCard';
import { useAiTrainingConsentPrompt } from '@/components/AiTrainingConsentDialog';
import { isTrustedGovHost, openApplyUrl } from '@/lib/openExternalUrl';
import {receiptScreen} from '@/lib/formFill/receipt';
import GoalChoice from '@/components/GoalChoice';
import { needsStudyPurpose, studyPurposes, type StudyPurpose } from '@/lib/goalChoice';
import ApplicationBrowser from '@/components/ApplicationBrowser';
import { loginAfterRefresh, pageOrigin, type BrowserStep } from '@/lib/applicationWeb';
import { invalidateAfterApproval } from '@/lib/writeEffects';
import { checkPushAfterTurningOn } from '@/lib/pushNotice';
import { decideLocal, dispatchMessage, FORM_GOAL, handChatValues, heldContext, holdDictation, localRun, localValues, openFormContext, parseLocal, takeHeldDictation, LOCAL_PREFIX, type FormContext, type LocalFill } from '@/lib/formFill/chatFill';
import { guidedRows, parseTemplate } from '@/lib/formFill/fields';

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** `local`: a turn handled on this device (form values in form context); never sent. */
interface Entry { clarified?: string; targetProgram?: string; runId: string; goal: string; timeline: Timeline; run: AgentRun | null; error?: string; local?: LocalFill }

/** The form context for values said in chat (lib/formFill/chatFill.ts).
 * null only when the programme has no form. A form that fails to load, or
 * several forms, is still form context (held): it fails closed. */
async function loadFormContext(programId: string): Promise<FormContext | null> {
  const program = await api.getProgram(programId);
  const templates = program.application_policy?.resources?.templates ?? [];
  if (!templates.length) return null;
  if (templates.length > 1) return heldContext(programId, 'several');
  const resource = templates[0];
  const raw = await api.getFormTemplate(programId, resource.id).catch(() => null);
  if (!raw) return heldContext(programId, 'failed');
  try { return { programId, resourceId: resource.id, template: parseTemplate(raw, resource.content_hash ?? '', resource.file_format ?? null) }; } catch { return heldContext(programId, 'failed'); }
}

export default function AgentScreen() {
  const user = useAuthStore(s => s.user);
  const router = useRouter();
  const params = useLocalSearchParams<{ programId?: string; programIds?: string; goal?: string; conversationId?: string }>();
  const programId = typeof params.programId === 'string' && UUID.test(params.programId) ? params.programId : undefined;
  // A journey key from another screen (form helper → 상태 기록); never free text.
  const initialGoal = programId ? journeyGoal(params.goal) ?? undefined : undefined;
  // A tapped push: the conversation whose answer or approval card waits.
  const openConversation = typeof params.conversationId === 'string' && UUID.test(params.conversationId) ? params.conversationId : undefined;
  const selected = typeof params.programIds === 'string' ? params.programIds.split(',').filter(id => UUID.test(id)).slice(0, 4) : [];
  const status = useQuery({ queryKey: ['agent-status', user?.id], queryFn: ({ signal }) => api.getAgentStatus(signal), enabled: !!user, staleTime: 60_000 });
  return <View style={ui.screen}>
    <AgentHeader history={!!user} />
    {!user ? <NonMemberState title="로그인하고 비서에게 맡겨 보세요" description="저장한 혜택과 준비 기록을 바탕으로 할 일을 정리해요." />
      : status.isLoading ? <EmptyState title="비서를 불러오는 중이에요" loading />
        : !status.data?.enabled ? <ScrollView contentContainerStyle={s.content}><AssistantBriefingCard /><EmptyState title="AI 비서는 준비 중이에요" description="혜택 상세의 ‘내 조건·남은 준비 확인’은 지금도 쓸 수 있어요." action="혜택 찾기" onAction={() => router.push('/explore')} /></ScrollView>
          : <Assistant key={`${user.id}:${programId ?? ''}:${selected.join(',')}`} userId={user.id} programId={programId} selected={selected} initialGoal={initialGoal} openConversation={openConversation}
            chips={status.data.goals} runTimeoutSecs={status.data.run_timeout_secs} />}
  </View>;
}

/** 10 마지미 비서 header (166:1621): back arrow and 대화 기록, no title. */
function AgentHeader({ history }: { history: boolean }) {
  const router = useRouter();
  const insets = useSafeAreaInsets();
  return <View style={[s.header, { paddingTop: insets.top, height: 56 + insets.top }]}>
    <Tappable accessibilityRole="button" accessibilityLabel="뒤로 가기" onPress={() => router.canGoBack() ? router.back() : router.replace('/(tabs)')} style={s.back}>
      <Image source={BACK} style={s.backIcon} />
    </Tappable>
    {history ? <Tappable accessibilityRole="button" onPress={() => router.push('/agent-history')} style={s.history}><Text style={s.historyText}>대화 기록</Text></Tappable> : null}
  </View>;
}

function Assistant({ userId, programId, selected, chips, runTimeoutSecs, initialGoal, openConversation }: {
  userId: string; programId?: string; selected: string[]; chips: { kind: string; goal: string; needs_program: boolean }[]; runTimeoutSecs?: number; initialGoal?: string; openConversation?: string;
}) {
  const router = useRouter();
  const client = useQueryClient();
  const [goal, setGoal] = useState('');
  const [clarify, setClarify] = useState('');
  const [retryChoice, setRetryChoice] = useState<StudyPurpose | null>(null);
  const composer = useRef<TextInput>(null);
  const choiceLock = useRef(false);
  const retryKey = useRef<{ goal: string; key: string } | null>(null);
  const [conversationId, setConversationId] = useState<string | null>(null);
  const [entries, setEntries] = useState<Entry[]>([]);
  const thread = useRef<ScrollView>(null);
  const scrollTarget = useRef<string | null>(null);
  // Follow a newly sent message through the progress -> cards transition.
  // Align its start, so that a long answer opens at its first card. A drag
  // back to an older message always wins over a delayed network response.
  function beginTurn(id: string) {
    scrollTarget.current = id;
    Keyboard.dismiss();
    setGoal('');
  }
  function showTurn(id: string, y: number, complete: boolean) {
    if (scrollTarget.current !== id) return;
    requestAnimationFrame(() => {
      if (scrollTarget.current !== id) return;
      thread.current?.scrollTo({ y: Math.max(0, y - 12), animated: true });
      if (complete) scrollTarget.current = null;
    });
  }
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [browser, setBrowser] = useState<{ url: string; programId: string; login?: string; plan?: ApplicationPreparation } | null>(null);
  // 누른 추천
  const [chooseForm, setChooseForm] = useState<BenefitRow[]>([]);
  const [formRequest, setFormRequest] = useState(FORM_GOAL);
  const [options, setOptions] = useState<{id:string; plan:ApplicationPreparation; choice:boolean; host:string} | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const [keyboardOpen, setKeyboardOpen] = useState(false);
  useEffect(() => {
    const shown = Keyboard.addListener('keyboardDidShow', () => setKeyboardOpen(true));
    const hidden = Keyboard.addListener('keyboardDidHide', () => setKeyboardOpen(false));
    return () => { shown.remove(); hidden.remove(); };
  }, []);
  // 학습 동의: asked on entry, before the first turn (policy decision 2026-12-09 §3).
  const consentDialog = useAiTrainingConsentPrompt(userId, entries.length > 0);
  const streams = useRef(new Map<string, AbortController>());
  useEffect(() => () => { streams.current.forEach(c => c.abort()); streams.current.clear(); }, []);
  const update = (runId: string, change: (e: Entry) => Entry) => setEntries(list => list.map(e => e.runId === runId ? change(e) : e));
  const sameUser = () => useAuthStore.getState().user?.id === userId;

  const opening = useRef(false);
  async function openLogin(id: string, step: BrowserStep) {
    if (opening.current || busy || browser || pendingCards(entries.map(e => e.run)) || !sameUser()) return;
    opening.current = true;
    setBusy('login');
    setNotice('');
    try {
      const plan = await api.getPreparation(id);
      const target = loginAfterRefresh(step, plan);
      if (!sameUser()) return;
      if (target && Platform.OS === 'web') openApplyUrl(target.login, {source:'assistant',linkKind:'apply',programId:id});
      else if (target) setBrowser({...target, plan, programId:id});
      else setNotice('신청 정보가 바뀌었어요. 접수 방식과 공식 안내를 다시 확인해 주세요.');
    } catch {
      if (sameUser()) setNotice('신청처를 확인하지 못했어요. 잠시 후 다시 시도해 주세요.');
    } finally {
      opening.current = false;
      if (sameUser()) setBusy(null);
    }
  }

  const refresh = useCallback(async (runId: string) => {
    try {
      const run = await api.getAgentRun(runId);
      // A resting run clears a stale "still running" or stream error.
      if (sameUser()) update(runId, e => ({ ...e, run, timeline: timelineFromRun(run), error: isResting(run.status) ? undefined : e.error }));
      return run;
    } catch { return null; }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [userId]);

  // Runs with a live stream or poll; the focus refresh skips them.
  const following = useRef(new Set<string>());
  const entriesRef = useRef(entries);
  useEffect(() => { entriesRef.current = entries; }, [entries]);

  // On focus only (not on every entries change): re-read resting-pending
  // runs nobody is following, e.g. after the app was in the background.
  useFocusEffect(useCallback(() => {
    entriesRef.current
      .filter(e => !isResting(e.timeline.status) && !following.current.has(e.runId))
      .forEach(e => { void refresh(e.runId); });
  }, [refresh]));

  async function follow(runId: string) {
    const controller = new AbortController();
    streams.current.set(runId, controller);
    following.current.add(runId);
    try {
      try {
        await streamAgentRun(runId, event => {
          update(runId, e => ({ ...e, timeline: reduceTimeline(e.timeline, event), run: event.type === 'done' && event.run ? event.run : e.run }));
        }, controller.signal);
      } catch (e) {
        if (!controller.signal.aborted) update(runId, x => ({ ...x, error: e instanceof Error ? e.message : '진행 상황을 불러오지 못했어요.' }));
      }
      // Backgrounded or disconnected: poll with backoff until the run rests
      // or the server's run timeout has surely passed. Unmount aborts it.
      const outcome = await pollUntilResting({
        delays: pollDelaysMs(pollBudgetMs(runTimeoutSecs)),
        fetchStatus: async () => (await refresh(runId))?.status ?? null,
        resting: () => {
          const current = entriesRef.current.find(e => e.runId === runId);
          return !!current && isResting(current.timeline.status);
        },
        aborted: () => controller.signal.aborted,
      });
      // The budget outlasts the server's run timeout, so this is rare: say
      // the run is still going instead of leaving a spinner.
      if (outcome === 'still_running' && sameUser()) update(runId, e => ({ ...e, error: STILL_RUNNING_MESSAGE }));
    } finally {
      streams.current.delete(runId);
      following.current.delete(runId);
    }
  }

  // Form context, decided on this device: the open form helper, the
  // programme on screen, or the form the last card opened. While its
  // template is still loading, a dictating message is held, not sent.
  const formProgram = programId ?? [...entries].reverse().flatMap(e => e.run?.confirmations ?? [])
    .find(c => c.tool === 'open_form_fill' && (c.status === 'pending' || c.status === 'executed') && c.program_id)?.program_id ?? undefined;
  const programForm = useQuery({ queryKey: ['form-context', formProgram], queryFn: () => loadFormContext(formProgram as string), enabled: !!formProgram, staleTime: 300_000 });
  const formContext = (): FormContext | null => openFormContext() ?? programForm.data
    ?? (formProgram && !programForm.isSuccess ? heldContext(formProgram, 'loading') : null);

  function addLocal(text: string, fill: LocalFill) {
    const id = `${LOCAL_PREFIX}${Date.now()}`;
    const run = localRun(fill, id);
    beginTurn(id);
    setEntries(list => [...list, { runId: id, goal: text, timeline: timelineFromRun(run), run, local: fill }]);
  }

  // A dictation said before any form was in context was held on this device
  // (the server got FORM_GOAL only). Once the form's card brings a form
  // context, it is parsed here.
  useEffect(() => {
    const ctx = programForm.data;
    if (!ctx) return;
    const held = takeHeldDictation(userId);
    if (held) addLocal(held, parseLocal(held, ctx));
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [programForm.data]);

  // The model may identify the benefit. Only a fresh, authenticated
  // preparation plan selects the tool. The request never contains field values.
  async function prepareForm(id:string, text:string, intent:FormIntent, previous?:ApplicationPreparation) {
    if (busy || browser || opening.current || !sameUser() || !UUID.test(id)) return;
    if (pendingCards(entries.map(e => e.run))) { setNotice('먼저 위의 승인 카드를 확인해 주세요.'); return; }
    opening.current = true;
    setBusy('form'); setOptions(null); setChooseForm([]); setNotice('신청 방법과 공식 양식을 확인하고 있어요.');
    try {
      const plan = await api.getPreparation(id);
      if (!sameUser()) return;
      const route = selectFormTool(plan, intent);
      setGoal('');
      if ((previous && !sameFormPlan(previous,plan)) || route === 'review' || route === 'unavailable') {
        setNotice('접수 방식이나 신청 기간을 다시 확인해 주세요.');
        router.push(`/apply-assistant?programId=${id}`);
        return;
      }
      if (intent==='local' && route==='guided') {
        if(Platform.OS==='web')setNotice('빈 PDF를 불러오려면 마지미 앱에서 같은 혜택의 서류도우미를 열어 주세요.');
        else {
          setNotice('');
          router.push({pathname:'/form-fill',params:{programId:id,from:'assistant'}});
        }
        return;
      }
      if (route === 'choice' || route === 'web') {
        if (route === 'choice' || !previous) {
          const target = webTarget(plan);
          if (!target) throw new Error();
          setOptions({id,plan,choice:route === 'choice',host:new URL(target.url).hostname});
          setNotice(plan.title);
          return;
        }
        const target = webTarget(plan);
        if (!target) throw new Error();
        setNotice('');
        if (Platform.OS === 'web') openApplyUrl(target.url, {source:'assistant',linkKind:'apply',programId:id});
        else setBrowser({...target,plan,programId:id});
        return;
      }
      const files = plan.policy.resources?.templates ?? [];
      if (route === 'file' && Platform.OS !== 'web' && files.length === 1) {
        const file = files[0];
        // Request only one verified blank after the user picked this benefit.
        // An HWP can be drafted only on a PDF derived from the same official bytes.
        void (async () => {
          const raw = file.file_format === 'pdf' ? null : await api.getFormTemplate(id,file.id);
          const template = raw ? parseTemplate(raw,file.content_hash ?? '',file.file_format) : null;
          const source = templateSource(file,template,api.formPdfUrl(id,file.id));
          if (source && sameUser()) prepareBlank(id,file,source);
        })().catch(() => {}); // the helper retries after approval
      }
      setNotice('');
      await sendToServer(FORM_GOAL,id,[],text);
    } catch {
      if (sameUser()) setNotice('신청처를 확인하지 못했어요. 잠시 후 다시 시도해 주세요.');
    } finally { opening.current = false; if (sameUser()) setBusy(null); }
  }

  /** `chip`: a goal the server wrote (a chip or a journey turn), never a dictation. */
  async function pickPurpose(choice: StudyPurpose | null) {
    if (!clarify || busy || choiceLock.current || !sameUser()) return;
    if (!choice) { composer.current?.focus(); return; }
    choiceLock.current = true;
    setRetryChoice(choice);
    try { await sendToServer(choice.goal, undefined, undefined, choice.label, clarify); }
    finally { choiceLock.current = false; }
  }

  async function send(text: string, pickedProgram?: string, pickedIds?: string[], chip = false) {
    const trimmed = text.trim();
    if (!trimmed || busy || choiceLock.current) return;
    if (!chip && !programId && !pickedProgram && !pickedIds?.length && !selected.length && !browser
        && !clarify && !entries.length && !formContext() && needsStudyPurpose(trimmed)) {
      Keyboard.dismiss();
      setError(''); setGoal(''); setClarify(trimmed); setNotice('');
      return;
    }
    if (clarify && !chip) {
      const choice = studyPurposes.find(row => row.label === trimmed);
      if (choice) { await pickPurpose(choice); return; }
      setRetryChoice(null);
    }
    setChooseForm([]); setOptions(null);
    if (!chip && !programId && !pickedProgram && asksToPrepare(trimmed)) {
      const choices = formChoices(entries[entries.length - 1]?.run);
      if (choices.length) {
        if (pendingCards(entries.map(e => e.run))) { setNotice('먼저 위의 승인 카드를 확인해 주세요.'); return; }
        setGoal(''); setFormRequest(trimmed); setChooseForm(choices);
        setNotice('어떤 혜택의 신청을 준비할까요?');
        return;
      }
    }
    if (asksForForm(trimmed) && (!chip || trimmed === FORM_GOAL)) {
      if (pendingCards(entries.map(e => e.run))) {
        setNotice('먼저 위의 승인 카드를 확인해 주세요.');
        return;
      }
      const target = pickedProgram ?? programId;
      if (target) {
        await prepareForm(target,trimmed,formIntent(trimmed) ?? 'auto');
        return;
      }
      const choices = formChoices(entries[entries.length - 1]?.run);
      setGoal('');
      setNotice(choices.length ? '어떤 혜택의 서류를 작성할까요?' : '혜택을 먼저 고른 뒤 서류 작성 도우미를 열어 주세요.');
      setFormRequest(trimmed);
      setChooseForm(choices);
      return;
    }
    await dispatchMessage(trimmed, formContext(), chip, {
      local: fill => addLocal(trimmed, fill),
      server: () => sendToServer(trimmed, pickedProgram, pickedIds, trimmed, clarify),
      hold: async () => { holdDictation(userId, trimmed); setGoal(''); await sendToServer(FORM_GOAL, pickedProgram, pickedIds); },
    });
  }

  async function sendToServer(trimmed: string, pickedProgram?: string, pickedIds?: string[], displayGoal = trimmed, clarified = '') {
    setBusy('send'); setError('');
    try {
      const conversation = conversationId ?? (await api.createAgentConversation(programId)).id;
      if (!sameUser()) return;
      setConversationId(conversation);
      const previous = clarified ? retryKey.current : null;
      const key = previous?.goal === trimmed ? previous.key : newIdempotencyKey();
      if (clarified) retryKey.current = { goal: trimmed, key };
      const started = await api.sendAgentGoal(conversation, trimmed, key,
        // A chip for found programmes sends them as the selection. The
        // conversation keeps its screen programme as context; the server's
        // `고른 혜택` route prefers the selection (code review M2).
        pickedIds?.length ? undefined : pickedProgram ?? programId, pickedIds ?? selected);
      if (!sameUser()) return;
      beginTurn(started.run_id);
      retryKey.current = null;
      setClarify(''); setRetryChoice(null);
      setEntries(list => [...list, { clarified, runId: started.run_id, targetProgram: pickedIds?.length ? undefined : pickedProgram ?? programId, goal: displayGoal, timeline: initialTimeline, run: null }]);
      void follow(started.run_id);
    } catch (e) {
      setError(e instanceof Error ? e.message : '요청을 보내지 못했어요.');
    } finally { setBusy(null); }
  }

  async function decide(entry: Entry, confirmationId: string, approve: boolean) {
    const confirmation = entry.run?.confirmations.find(c => c.id === confirmationId);
    if (!confirmation || busy) return;
    // A local card: 승인 puts the values into this form's draft on this
    // device, as suggestions. Nothing is sent.
    const local = entry.local;
    if (local) {
      const route = approve ? draftRoute(local.programId, local.resourceId) : null;
      if (route) { handChatValues(userId, local.programId, local.resourceId, localValues(local)); router.push(route as never); }
      update(entry.runId, e => { if (!e.run) return e; const run = decideLocal(e.run, approve); return { ...e, run, timeline: timelineFromRun(run) }; });
      return;
    }
    setBusy(confirmationId); setError(''); setNotice('');
    let decided: AgentConfirmation | null = null;
    try {
      if (approve) {
        const decision = await api.approveAgentConfirmation(confirmation.id, approvalBody(confirmation).payload_hash, newIdempotencyKey());
        decided = decision.confirmation;
        // An approved calendar card: this device writes the event (after its
        // own permission prompt); the server stored nothing.
        const event = calendarEventOf(decision.confirmation);
        if (event && sameUser()) setNotice(calendarNotice(await addEventOnThisDevice(event)));
        // One form approved: open it with the draft built on this device.
        const route = routeAfterApproval(decision.confirmation);
        if (route && sameUser()) router.push(route as never);
        const official = officialHandoffUrl(decision.confirmation);
        if (official && sameUser()) {
          const id = decision.confirmation.program_id;
          const result = decision.confirmation.result;
          if (Platform.OS !== 'web' && id && id === entry.targetProgram && result?.device_open === 'official_application'
              && result.submitted === false && pageOrigin(official) && isTrustedGovHost(official)) {
            if (browser) setNotice('진행 중인 기관 화면을 닫은 뒤 다른 신청을 열어 주세요.');
            else setBrowser({url: official, programId: id});
          } else {
            openApplyUrl(official, { source: 'assistant', linkKind: 'apply', programId: id });
          }
        }
      } else await api.rejectAgentConfirmation(confirmation.id);
    } catch (e) {
      setError(e instanceof Error ? e.message : '처리하지 못했어요.');
    } finally {
      const run = await refresh(entry.runId);
      // The server's record of the card decides what changed, even when the
      // approve answer was lost: every screen showing those rows refetches.
      if (approve) void invalidateAfterApproval(client, { run, decided, confirmationId }, userId);
      const card = run?.confirmations.find(c => c.id === confirmationId) ?? decided;
      if (approve && card?.tool === 'set_alert' && card.status === 'executed' && card.result?.enabled === true) void checkPushAfterTurningOn();
      setBusy(null);
    }
  }

  // Retry an approved calendar event (permission denied the first time).
  async function writeCalendar(confirmationId: string, entry: Entry) {
    const confirmation = entry.run?.confirmations.find(c => c.id === confirmationId);
    const event = confirmation ? calendarEventOf(confirmation) : null;
    if (!event || busy) return;
    setBusy(confirmationId); setNotice('');
    try { setNotice(calendarNotice(await addEventOnThisDevice(event))); } finally { setBusy(null); }
  }

  async function cancel(entry: Entry) {
    streams.current.get(entry.runId)?.abort();
    try { await api.cancelAgentRun(entry.runId); } catch { /* already finished */ }
    await refresh(entry.runId);
  }

  // The journey's status turn from the form helper: prefilled, never sent
  // without the user's tap, so a link cannot start a run (security review L3).
  // The key leaves the goal out, so clearing the param below does not remount
  // this screen and wipe the prefill (re-review). The ref re-arms once the
  // param is gone, for a later visit with the same link.
  const filledInitial = useRef(false);
  useEffect(() => {
    if (!initialGoal) { filledInitial.current = false; return; }
    if (filledInitial.current) return;
    filledInitial.current = true;
    setGoal(initialGoal);
    // A later visit with the same link fills it again.
    router.setParams({ goal: undefined });
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialGoal]);

  useEffect(() => {
    if (!openConversation) return;
    router.setParams({ conversationId: undefined });
    void (async () => {
      try {
        const { runs, messages } = await api.getAgentConversation(openConversation);
        if (!sameUser()) return;
        // The conversation on screen keeps its turns, those of this device included.
        const shown = conversationId === openConversation ? entriesRef.current : [];
        const fresh = new Map(runs.map(run => [run.id, run]));
        const added = runs.filter(run => !shown.some(e => e.runId === run.id));
        setConversationId(openConversation);
        setError('');
        setEntries([
          ...shown.map(e => { const run = fresh.get(e.runId); return run ? { ...e, run, timeline: timelineFromRun(run), error: undefined } : e; }),
          ...added.map(run => ({ runId: run.id, goal: messages.find(m => m.run_id === run.id && m.role === 'user')?.content ?? '', timeline: timelineFromRun(run), run })),
        ]);
        const latest = runs[runs.length - 1];
        if (latest) scrollTarget.current = latest.id;
        added.filter(run => !isResting(run.status)).forEach(run => { void follow(run.id); });
      } catch (e) {
        if (sameUser()) setError(e instanceof Error ? e.message : '대화를 불러오지 못했어요.');
      }
    })();
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openConversation]);

  const starters = chips.filter(c => !c.needs_program || programId).map(c => ({ key: `${c.kind}:${c.goal}`, label: c.goal, goal: c.goal }));
  const canSend = !!goal.trim() && !busy;
  // 나-3: 대화 전, 입력이 비고 키보드가 닫혀 있을 때만
  const showAsks = !clarify && !browser && entries.length === 0 && starters.length > 0 && !goal.trim() && !keyboardOpen;
  async function ask(key: string, text: string) {
    setPicked(key);
    try { await send(text, undefined, undefined, true); } finally { setPicked(null); }
  }
  return <KeyboardAvoidingView style={{ flex: 1 }} behavior="padding">
    <ScrollView ref={thread} style={{ flex: 1 }} onScrollBeginDrag={() => { scrollTarget.current = null; }}
      contentContainerStyle={[s.content, entries.length ? s.contentTalking : null]} keyboardShouldPersistTaps="handled">
      <View>
        <Text style={s.title} accessibilityRole="header">하고 싶은 걸 말해보세요</Text>
        <Text style={s.subtitle}>필요한 혜택은 마지미가 찾아서 조합해 드려요</Text>
        {programId ? <Text style={s.context}>보고 있던 혜택을 기준으로 도와드려요.</Text> : null}
        {selected.length ? <Text style={s.context}>고른 혜택 {selected.length}개를 기준으로 도와드려요.</Text> : null}
      </View>
      {entries.map(entry => {
        const resting = isResting(entry.timeline.status);
        const answered = !!entry.run?.message || !!entry.run?.results.length;
        // Bind later actions to this turn's explicit user selection, even
        // when a saved programme was chosen from a chip in a general chat.
        const journey = journeyOf(entry.run);
        const chipsAfter = entry.run && isResting(entry.run.status) ? goalChips(entry.run.message?.suggested_actions, !!programId) : [];
        return <View key={entry.runId} style={s.turn}
          onLayout={({ nativeEvent }) => showTurn(entry.runId, nativeEvent.layout.y, resting && answered)}>
          {entry.clarified ? <GoalChoice original={entry.clarified} /> : null}
          <View style={s.bubble}><Text style={s.bubbleText}>{entry.goal}</Text></View>
          {/* The run's steps only while it runs; a finished run shows its answer. */}
          {!resting ? <RunTimeline timeline={entry.timeline} /> : null}
          {!resting
            ? <Tappable accessibilityRole="button" accessibilityLabel="이 요청 취소" onPress={() => void cancel(entry)} style={s.cancel}><Text style={s.link}>요청 취소</Text></Tappable> : null}
          {entry.error ? <Text accessibilityRole="alert" style={s.error}>{entry.error}</Text> : null}
          {answered ? <View style={s.reply}>
            <AssistantAnswer message={entry.run?.message ?? null} />
            {entry.run?.results.map(result => <ResultCard key={`${entry.runId}:${result.seq}`} result={result}
              onWeb={resting && entry.targetProgram && entry.targetProgram === result.program_id
                ? () => void prepareForm(entry.targetProgram!,FORM_GOAL,'web') : undefined} />)}
            {entry.run?.message ? <ExternalInfoCards message={entry.run.message} /> : null}
            {resting && entry.run?.message && !entry.local ? <ReportAnswer runId={entry.runId} /> : null}
          </View> : null}
          {entry.run?.confirmations.map(c => <ConfirmationCard key={c.id} confirmation={c} busy={busy === c.id} localFill={entry.local}
            onApprove={() => void decide(entry, c.id, true)} onReject={() => void decide(entry, c.id, false)}
            onCalendar={() => void writeCalendar(c.id, entry)} />)}
          {/* Any pending card in this conversation holds the next turn. */}
          {journey && journey.programId === entry.targetProgram && resting
            ? <AgentJourney journey={{ ...journey, pendingCards: pendingCards(entries.map(e => e.run)) }} busy={!!busy}
                onLogin={Platform.OS !== 'web' && journey.login ? () => { if (journey.login) void openLogin(journey.programId, journey.login); } : undefined}
                onGoal={goal => void send(goal, journey.programId, [], true)} /> : null}
          {chipsAfter.length ? <View style={s.chips}>
            {chipsAfter.map((chip, i) => <Tappable key={`${entry.runId}:${chip.key}:${i}`} accessibilityRole="button"
              onPress={() => chip.route ? router.push(chip.route as never) : void send(chip.goal, chip.programId, chip.programIds, true)} style={s.chip}><Text style={s.followText}>{chip.label}</Text></Tappable>)}
          </View> : null}
        </View>;
      })}
      {notice ? <Text accessibilityLiveRegion="polite" style={s.notice}>{notice}</Text> : null}
      {options ? <View style={s.chips}>
        {options.choice ? <Tappable accessibilityRole="button" disabled={!!busy} style={s.chip}
          onPress={() => void prepareForm(options.id,FORM_GOAL,'file',options.plan)}>
          <Text style={s.followText}>공식 양식 파일로 작성하기</Text>
        </Tappable> : null}
        <Tappable accessibilityRole="button" disabled={!!busy} style={s.chip}
          onPress={() => void prepareForm(options.id,FORM_GOAL,'web',options.plan)}>
          <Text style={s.followText}>웹 신청서 열기 · {options.host}</Text>
        </Tappable>
      </View> : null}
      {chooseForm.map(row => <Tappable key={row.programId} accessibilityRole="button" disabled={!!busy}
        style={s.chip} onPress={() => {
          if (asksToPrepare(formRequest)) {
            if (!sameUser() || busy || pendingCards(entries.map(e => e.run))) return;
            setChooseForm([]); setNotice('');
            void sendToServer('이 혜택 신청 준비 도와줘',row.programId,[],formRequest);
          } else void prepareForm(row.programId,formRequest,formIntent(formRequest) ?? 'auto');
        }}>
        <Text style={s.followText}>{row.title} · {asksToPrepare(formRequest) ? '신청 준비' : '서류 작성 도우미'}</Text>
      </Tappable>)}
      {clarify ? <GoalChoice original={clarify} disabled={!!busy} choose={choice => void pickPurpose(choice)} /> : null}
      {error ? <Text accessibilityRole="alert" style={s.error}>{error}</Text> : null}
      {error && clarify && retryChoice ? <Tappable accessibilityRole="button" disabled={!!busy} style={s.chip} onPress={() => void pickPurpose(retryChoice)}>
        <Text style={s.followText}>다시 시도</Text>
      </Tappable> : null}
    </ScrollView>
    {showAsks ? <View style={s.asks}>
      <Text style={s.askLabel}>이렇게 물어보세요</Text>
      {starters.map(chip => <Tappable key={chip.key} accessibilityRole="button" disabled={!!busy} onPress={() => void ask(chip.key, chip.goal)}
        style={({ pressed }) => [s.ask, (pressed || picked === chip.key) && s.askPressed]}>
        {({ pressed }) => <Text style={[s.askText, (pressed || picked === chip.key) && s.askTextPressed]}>{chip.label}</Text>}
      </Tappable>)}
    </View> : null}
    {browser ? <ApplicationBrowser embedded key={`${browser.programId}:${browser.url}`} {...browser} loadRows={async () => {
      if (!sameUser()) return [];
      const [profile, remembered] = await Promise.all([api.getProfile().then(r => r.profile).catch(() => null),loadRemembered(userId)]);
      return sameUser() ? guidedRows({profile,remembered,today:new Date()}) : [];
    }} onReceipt={() => {
      if (!sameUser()) return;
      setBrowser(null);
      router.push(receiptScreen(userId,browser.programId,browser.plan?.title));
    }} onClose={() => {
      setBrowser(null);
      setNotice('기관 화면을 닫았어요. 신청을 마쳤다면 접수 결과를 확인한 후 기록해 주세요.');
    }} /> : null}
    <View style={s.composer}>
      <TextInput ref={composer} value={goal} placeholder={clarify ? '직접 입력해도 좋아요' : undefined} onChangeText={setGoal} maxLength={300} accessibilityLabel="비서에게 맡길 일"
        style={s.input} multiline numberOfLines={1} returnKeyType="send" onSubmitEditing={() => void send(goal)} />
      <Tappable accessibilityRole="button" accessibilityLabel="보내기" disabled={!canSend} onPress={() => void send(goal)}
        style={[s.send, canSend ? null : s.sendOff]} feedback="opacity"><Text style={s.sendText}>{busy === 'send' ? '…' : '보내기'}</Text></Tappable>
    </View>
    {consentDialog}
  </KeyboardAvoidingView>;
}

const BACK = require('../../assets/figma/agent-back.png');
const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  header: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', paddingHorizontal: 4, backgroundColor: C.white, borderBottomWidth: 1, borderBottomColor: C.grayF1 },
  back: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  backIcon: { width: 24, height: 24 },
  history: { minHeight: 44, paddingHorizontal: 12, justifyContent: 'center' },
  historyText: { ...T.bold14, color: C.secondary },
  content: { paddingTop: 24, paddingHorizontal: 16, paddingBottom: 32, gap: 20 },
  contentTalking: { paddingTop: 20 },
  title: { ...T.bold20Tight, color: C.black },
  subtitle: { ...T.body13, color: C.gray66, paddingTop: 4 },
  context: { ...T.semibold12, color: C.secondary, paddingTop: 4 },
  turn: { gap: 20 },
  bubble: { alignSelf: 'flex-end', maxWidth: '85%', backgroundColor: C.navy, borderTopLeftRadius: 16, borderTopRightRadius: 16, borderBottomLeftRadius: 16, borderBottomRightRadius: 4, paddingHorizontal: 16, paddingVertical: 8 },
  bubbleText: { ...T.semibold14, color: C.white },
  reply: { gap: 12 },
  chips: { flexDirection: 'row', flexWrap: 'wrap', gap: 8 },
  chip: { minHeight: 44, borderWidth: 1, borderColor: C.grayE8, borderRadius: 22, backgroundColor: C.white, paddingHorizontal: 16, justifyContent: 'center' },
  followText: { ...T.body14Loose, color: C.black },
  cancel: { alignSelf: 'flex-start', minHeight: 44, justifyContent: 'center' },
  link: { ...T.semibold13, color: C.secondary },
  error: { ...T.body13, color: C.black },
  notice: { ...T.body13, color: C.secondary },
  asks: { alignItems: 'flex-end', gap: 8, paddingHorizontal: 16, paddingTop: 12, paddingBottom: 4, backgroundColor: C.white },
  askLabel: { ...T.semibold13, color: C.gray66, marginBottom: 4 },
  ask: { maxWidth: '85%', minHeight: 44, justifyContent: 'center', paddingHorizontal: 16, paddingVertical: 10, borderWidth: 1, borderColor: C.grayE8, backgroundColor: C.white, borderTopLeftRadius: 16, borderTopRightRadius: 16, borderBottomLeftRadius: 16, borderBottomRightRadius: 4, overflow: 'hidden' },
  askPressed: { backgroundColor: C.navy, borderColor: C.navy },
  askText: { ...T.semibold14, color: C.navy },
  askTextPressed: { color: C.white },
  composer: { flexDirection: 'row', alignItems: 'flex-end', gap: 8, paddingHorizontal: 16, paddingVertical: 12, borderTopWidth: 1, borderTopColor: C.grayF1, backgroundColor: C.white },
  input: { flex: 1, minHeight: 48, maxHeight: 120, borderWidth: 1, borderColor: C.grayE8, borderRadius: 16, backgroundColor: C.white, paddingHorizontal: 12, paddingVertical: 14, ...T.body14, color: C.black },
  send: { height: 48, borderRadius: 16, backgroundColor: C.navy, paddingHorizontal: 16, alignItems: 'center', justifyContent: 'center' },
  sendOff: { backgroundColor: C.navy50 },
  sendText: { ...T.bold15, color: C.white },
});
