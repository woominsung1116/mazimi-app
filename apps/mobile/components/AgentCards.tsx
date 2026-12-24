import React from 'react';
import { ActivityIndicator, Image, Pressable, StyleSheet, View } from 'react-native';
import { useRouter } from 'expo-router';
import Text, { ReadingText } from './Text';
import { eligibilityLabels } from '@/lib/assistantTypes';
import type { AgentConfirmation, AgentMessage, AgentToolResult } from '@/lib/agentTypes';
import {
  actionRoute, approvedForms, benefitRows, type BenefitRow, officialHandoffUrl, canDecide, checklistRows, confirmationNotes, confirmationStatusLabel, draftRoute, formLinks, guidedRoute,
  noticePassages, progressNote, runStatusLabels, stepStatusLabels, verdictOf, type Timeline,
} from '@/lib/agent';
import { issueLinkRows, noticeLink, officialPageView } from '@/lib/agentTools';
import { canRetryCalendar } from '@/lib/calendarEvent';
import { localRows, type LocalFill } from '@/lib/formFill/chatFill';
import { openApplyUrl } from '@/lib/openExternalUrl';
import { noteDetailEntry } from '@/lib/analytics';
import { useVaultDocuments } from '@/lib/vault';
import { notify } from '@/lib/notify';
import { openOfficialInfo, type ExternalInfo } from '@/lib/externalInfo';
import { FigmaIcon } from './FigmaUI';
import Tappable from './Tappable';
import { fig } from '@/constants/theme';
import { categoryStyleOf } from '@/constants/categoryStyle';
import { vaultRows, vaultStatusLabels } from '@/lib/agentVault';

const SENDER = require('../assets/figma/agent-sender.png');
const CHEVRON = require('../assets/figma/agent-chevron.png');

/** Steps with a text status (no glyph-only icons), keyed by plan index or call seq. */
export function RunTimeline({ timeline }: { timeline: Timeline }) {
  const running = !['completed', 'failed', 'timed_out', 'cancelled', 'awaiting_confirmation'].includes(timeline.status);
  const note = progressNote(timeline);
  return <View style={s.timeline} accessibilityLabel={`진행 상황: ${runStatusLabels[timeline.status]}`}>
    <View style={s.row}>
      {running ? <ActivityIndicator size="small" color="#239969" accessibilityElementsHidden /> : null}
      <Text style={s.status}>{runStatusLabels[timeline.status]}{timeline.planner === 'model' ? ' · AI 계획' : ''}</Text>
    </View>
    {timeline.steps.map((step, index) => <View key={step.key} style={s.step}
      accessibilityLabel={`${index + 1}단계 ${step.label}: ${stepStatusLabels[step.status]}`}>
      <Text style={s.stepIndex}>{index + 1}</Text>
      <View style={s.flex}>
        <Text style={s.stepLabel}>{step.label}{step.write && step.status !== 'awaiting_confirmation' ? ' (승인 필요)' : ''}</Text>
        {step.detail ? <Text style={s.note}>{step.detail}</Text> : null}
      </View>
      <Text style={[s.stepStatus, step.status === 'error' || step.status === 'failed' ? s.bad : null]}>{stepStatusLabels[step.status]}</Text>
    </View>)}
    {note ? <Text style={s.note} accessibilityLiveRegion="polite">{note}</Text> : null}
  </View>;
}

/** 11 마지미 비서 답변 (166:1670): the sender line, then the answer as plain text (no card). */
export function AssistantAnswer({ message }: { message: AgentMessage | null }) {
  const verdict = message?.verdict && message.verdict !== 'not_evaluated' ? message.verdict : null;
  return <View style={s.answer}>
    <View style={s.sender}>
      <Image source={SENDER} style={s.senderIcon} accessibilityElementsHidden importantForAccessibility="no" />
      <Text style={s.senderName}>마지미 비서</Text>
    </View>
    {verdict ? <View style={[s.badge, verdict === 'fail' ? s.badgeFail : null]}>
      <Text style={s.badgeText}>{eligibilityLabels[verdict]}</Text>
    </View> : null}
    <ReadingText>
    {message?.answer ? <Text style={s.answerText}>{message.answer}</Text> : null}
    {message?.question ? <Text style={s.answerText}>{message.question}</Text> : null}
    {message?.warnings.map(w => <Text key={w} style={s.note}>{w}</Text>)}
    </ReadingText>
  </View>;
}

/** 19 예·적금 외부 연결 카드 (185:971): an approved official page (금융 콘텐츠 운영 E안), outside 마지미,
 *  so no status, save or alert; the mint card and its outline button set it apart from benefit cards. */
export function ExternalInfoCard({ info }: { info: ExternalInfo }) {
  const open = () => void openOfficialInfo(info.url, 'assistant').then(opened => { if (!opened) notify('공식 페이지를 열지 못했어요.'); });
  const label = info.assistant_button ?? info.button_label;
  return <View style={s.external}>
    <Text style={s.externalTitle}>{info.title}</Text>
    <Text style={s.externalBody}>{info.description}</Text>
    <Tappable style={s.externalButton} onPress={open} accessibilityRole="link" accessibilityLabel={`${label}, ${info.institution} 사이트 열기`}>
      <Text style={s.externalButtonText}>{label}</Text>
      <FigmaIcon name="link" size={12} color={fig.color.ink} />
    </Tappable>
  </View>;
}

/** The external cards after a run's results, then the one footnote the server picked. */
export function ExternalInfoCards({ message }: { message: AgentMessage }) {
  if (!message.external_info?.length) return null;
  return <>
    {message.external_info.map(info => <ExternalInfoCard key={info.key} info={info} />)}
    {message.external_note ? <Text style={s.externalNote}>{message.external_note}</Text> : null}
  </>;
}

/** One found programme as its own card (166:1680): category tile, who offers it, title, chevron. */
function BenefitRowCard({ row, detailed }: { row: BenefitRow; detailed: boolean }) {
  const router = useRouter();
  const category = categoryStyleOf({ program_type: row.programType ?? '', field_category: row.fieldCategory });
  const label = [row.source, row.dDay].filter(Boolean).join(' · ');
  // Deadlines and comparisons: where each one stands, said under the title.
  const meta = detailed ? [row.status ? eligibilityLabels[row.status as 'pass' | 'fail' | 'unknown'] ?? null : null, row.deadline ? `마감 ${row.deadline.slice(0, 10)}` : null, row.note].filter(Boolean).join(' · ') : row.applicationCheck;
  return <Tappable accessibilityRole="button" accessibilityLabel={`${row.title} 자세히 보기`} style={s.benefit}
    onPress={() => { noteDetailEntry('assistant', row.programId); router.push(`/programs/${row.programId}`); }}>
    <View style={[s.tile, { backgroundColor: category.tile }]}>
      <Image source={category.glyph} style={[s.tileIcon, { tintColor: category.accent }]} resizeMode="contain" />
    </View>
    <View style={s.benefitText}>
      {label ? <Text style={s.source}>{label}</Text> : null}
      <Text style={s.benefitTitle}>{row.title}</Text>
      {meta ? <Text style={s.source}>{meta}</Text> : null}
    </View>
    <Image source={CHEVRON} style={s.chevron} accessibilityElementsHidden importantForAccessibility="no" />
  </Tappable>;
}

export function ResultCard({ result, onWeb }: { result: AgentToolResult; onWeb?: () => void }) {
  const router = useRouter();
  // Hooks before any return (re-review L2). The vault is matched on this
  // device only; nothing of it is sent.
  const vaultDocuments = useVaultDocuments();
  if (!result.ok) return <View style={s.card}><Text style={s.bad}>{result.error?.message ?? '처리하지 못했어요.'}</Text></View>;
  const rows = benefitRows(result);
  const vault = vaultRows(result, vaultDocuments);
  const checklist = checklistRows(result);
  const verdict = verdictOf(result);
  const passages = noticePassages(result);
  const forms = formLinks(result);
  const live = officialPageView(result);
  const issueLinks = issueLinkRows(result);
  const notice = noticeLink(result);
  const title = typeof result.data.title === 'string' ? result.data.title : null;
  if (result.status === 'skipped' || result.status === 'awaiting_confirmation') return null;
  const empty = result.tool === 'search_benefits' && rows.length === 0;
  const noFile = result.tool === 'open_form_fill' && forms.length === 0 && !!guidedRoute(result.program_id);
  const guided = noFile && (result.data.form_route == null || result.data.form_route === 'guided');
  const web = noFile && result.data.form_route === 'web' && onWeb;
  const prepare = !!result.program_id && (result.tool === 'get_preparation' || !!verdict || (noFile && !guided && !web));
  const rest = !!title || !!verdict || vault.length > 0 || empty || checklist.length > 0 || !!live || issueLinks.length > 0 || passages.length > 0 || forms.length > 0 || guided || web || prepare;
  return <>
    {rows.length ? <View style={s.benefits}>{rows.map(row => <BenefitRowCard key={row.programId} row={row} detailed={result.tool !== 'search_benefits'} />)}</View> : null}
    {rest ? <View style={s.card}>
    {title ? <Text style={s.cardTitle}>{title}</Text> : null}
    {verdict ? <Text style={s.body}>{eligibilityLabels[verdict]}: {String(result.data.summary ?? '')}</Text> : null}
    {vault.map(d => <View key={d.name} style={s.listRow} accessibilityLabel={`${d.name}: ${vaultStatusLabels[d.status]}${d.note ? `, ${d.note}` : ''}`}>
      <Text style={s.rowTitle}>{d.name}</Text>
      <Text style={d.status === 'ready' ? s.done : [s.note, d.status === 'check' ? s.bad : null]}>{vaultStatusLabels[d.status]}{d.note ? ` · ${d.note}` : ''}</Text>
    </View>)}
    {empty ? <Text style={s.note}>{String(result.data.notice ?? '조건에 맞는 후보가 없어요.')}</Text> : null}
    {checklist.map(task => <View key={task.id} style={s.listRow} accessibilityLabel={`${task.title}: ${task.done ? '완료' : '미완료'}`}>
      <Text style={s.rowTitle}>{task.title}</Text>
      <Text style={task.done ? s.done : s.note}>{task.done ? '완료' : '미완료'}</Text>
    </View>)}
    {live ? <View style={s.liveBlock} accessibilityLabel={live.label}>
      <View style={[s.badge, live.status === 'closed' ? s.badgeFail : null]}><Text style={s.badgeText}>{live.label}</Text></View>
      {live.quotes.map((q, i) => <View key={`q${i}`} style={s.quoteBlock}><Text style={s.quote}>“{q.text}”</Text></View>)}
      {live.changes.map(c => <Text key={c} style={s.body}>{c}</Text>)}
      {live.link ? <Pressable accessibilityRole="link" style={s.outline} onPress={() => openApplyUrl(live.link as string, { source: 'assistant', linkKind: 'official' })}>
        <Text style={s.outlineText}>공식 페이지 열기</Text>
      </Pressable> : null}
    </View> : null}
    {issueLinks.map(row => <View key={row.name} style={s.listRow} accessibilityLabel={`${row.name}: ${row.issuer ?? '발급처 안내 없음'}`}>
      <Text style={s.rowTitle}>{row.name}{row.issuer ? ` · ${row.issuer}` : ''}</Text>
      <Text style={s.note}>{row.guidance}</Text>
      {row.url ? <Pressable accessibilityRole="link" accessibilityLabel={`${row.name} 발급하러 가기`} style={s.outline} onPress={() => openApplyUrl(row.url as string, { source: 'assistant', linkKind: 'issuer' })}>
        <Text style={s.outlineText}>발급하러 가기</Text>
      </Pressable> : null}
    </View>)}
    {issueLinks.length ? <Text style={s.note}>로그인과 발급은 공식 사이트에서 직접 해요.</Text> : null}
    {issueLinks.some(r => !r.known) && notice ? <Pressable accessibilityRole="link" style={s.outline} onPress={() => openApplyUrl(notice, { source: 'assistant', linkKind: 'official' })}>
      <Text style={s.outlineText}>공고문 열기</Text>
    </Pressable> : null}
    {passages.map(p => <View key={p.id} style={s.quoteBlock}><Text style={s.quote}>“{p.text}”</Text></View>)}
    {forms.map(f => {
      const route = actionRoute({ type:'open_form_fill', label:f.label, payload:{program_id:result.program_id, resource_id:f.resourceId} });
      return route ? <Pressable key={f.resourceId} accessibilityRole="button" style={s.outline}
        onPress={() => router.push(route as never)}>
        <Text style={s.outlineText}>‘{f.label}’ 서류 작성 도우미 열기</Text>
      </Pressable> : null;
    })}
    {web ? <Pressable accessibilityRole="button" style={s.outline} onPress={web}>
      <Text style={s.outlineText}>웹 신청서 확인하기</Text>
    </Pressable> : null}
    {guided ? <Pressable accessibilityRole="button" style={s.outline}
      onPress={() => router.push(guidedRoute(result.program_id) as never)}>
      <Text style={s.outlineText}>서류 작성 도우미에서 옮겨 적을 내용 보기</Text>
    </Pressable> : null}
    {prepare ? <Pressable accessibilityRole="button" style={s.outline}
      onPress={() => { const route = actionRoute({ type: 'prepare_application', label: '', payload: { program_id: result.program_id } }); if (route) router.push(route as never); }}>
      <Text style={s.outlineText}>신청 준비 화면 열기</Text>
    </Pressable> : null}
    </View> : null}
  </>;
}

/** Before/after, what runs, explicit 승인/취소. Nothing changes until 승인. */
export function ConfirmationCard({ confirmation, busy, onApprove, onReject, onCalendar, localFill }: {
  confirmation: AgentConfirmation; busy: boolean; onApprove: () => void; onReject: () => void;
  /** A card made on this device for values said in form context; never sent. */
  localFill?: LocalFill | null;
  /** Write an approved calendar event (again) on this device. */
  onCalendar?: () => void;
}) {
  const router = useRouter();
  const open = canDecide(confirmation);
  // An approved form card: open the form helper with the draft built on this device.
  const forms = approvedForms(confirmation);
  return <View style={[s.card, s.confirm]} accessibilityLabel={`승인 요청: ${confirmation.action}`}>
    <Text style={s.cardTitle}>{confirmation.title}</Text>
    <Text style={s.body}>{confirmation.action}</Text>
    <View style={s.compare}>
      <View style={s.compareCell}><Text style={s.note}>지금</Text><Text style={s.rowTitle}>{confirmation.before}</Text></View>
      <View style={s.compareCell}><Text style={s.note}>승인하면</Text><Text style={s.rowTitle}>{confirmation.after}</Text></View>
    </View>
    {confirmationNotes(confirmation, open).map(note => <Text key={note} style={s.note}>{note}</Text>)}
    {localFill ? localRows(localFill).map((row, i) => <View key={`fill-${i}`} style={s.listRow}><Text style={s.rowTitle}>{row}</Text></View>) : null}
    {localFill ? localFill.notes.map((note, i) => <Text key={`note-${i}`} style={s.note}>{note}</Text>) : null}
    {officialHandoffUrl(confirmation) ? <Pressable accessibilityRole="link" style={s.outline} onPress={() => openApplyUrl(officialHandoffUrl(confirmation) as string, { source: 'assistant', linkKind: 'apply', programId: confirmation.program_id })}>
      <Text style={s.outlineText}>공식 신청 페이지 다시 열기</Text>
    </Pressable> : null}
    {confirmationStatusLabel(confirmation) ? <Text style={s.note}>{confirmationStatusLabel(confirmation)}</Text> : null}
    {forms.map(f => { const route = draftRoute(confirmation.program_id, f.resourceId); return route ? <Pressable key={f.resourceId} accessibilityRole="button"
      onPress={() => router.push(route as never)} style={s.outline}><Text style={s.outlineText}>‘{f.label}’ 초안 열기</Text></Pressable> : null; })}
    {onCalendar && canRetryCalendar(confirmation) ? <Pressable accessibilityRole="button" accessibilityLabel="이 기기 캘린더에 다시 넣기" disabled={busy}
      onPress={onCalendar} style={s.outline}><Text style={s.outlineText}>이 기기 캘린더에 넣기</Text></Pressable> : null}
    {open ? <View style={s.actions}>
      <Pressable accessibilityRole="button" accessibilityLabel={`${confirmation.action} 취소`} disabled={busy} onPress={onReject} style={[s.outline, s.flex]}>
        <Text style={s.outlineText}>취소</Text>
      </Pressable>
      <Pressable accessibilityRole="button" accessibilityLabel={`${confirmation.action} 승인`} disabled={busy} onPress={onApprove} style={[s.primary, s.flex, busy ? s.disabled : null]}>
        <Text style={s.primaryText}>{busy ? '처리 중…' : '승인'}</Text>
      </Pressable>
    </View> : null}
  </View>;
}

const C = fig.color, T = fig.text;
const s = StyleSheet.create({
  answer: { gap: 4 },
  sender: { flexDirection: 'row', alignItems: 'center', gap: 4 },
  senderIcon: { width: 16, height: 16 },
  senderName: { ...T.bold13Loose, color: C.black },
  answerText: { ...T.body14Loose, color: C.black },
  benefits: { gap: 8 },
  benefit: { flexDirection: 'row', alignItems: 'center', gap: 12, paddingLeft: 12, paddingRight: 8, paddingVertical: 12, borderRadius: 16, borderWidth: 1, borderColor: C.grayF1, backgroundColor: C.white, boxShadow: fig.shadow.card },
  tile: { width: 44, height: 44, borderRadius: 14, alignItems: 'center', justifyContent: 'center' },
  tileIcon: { width: 24, height: 24 },
  benefitText: { flex: 1, gap: 2 },
  source: { ...T.meta12, color: C.gray66 },
  benefitTitle: { ...T.bold15, color: C.title },
  chevron: { width: 16, height: 16 },
  external: { backgroundColor: C.mintFill, borderRadius: 14, paddingHorizontal: 14, paddingVertical: 13, gap: 9 },
  externalTitle: { ...T.bold15, color: C.ink },
  externalBody: { ...T.body12, color: C.slate },
  externalButton: { height: 46, borderRadius: 11, borderWidth: 1, borderColor: C.mintLine, backgroundColor: C.white, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: 4 },
  externalButtonText: { ...T.bold14, color: C.ink },
  externalNote: { ...T.body12, color: C.slate },
  timeline: { gap: 6, paddingVertical: 4 },
  row: { flexDirection: 'row', alignItems: 'center', gap: 8 },
  status: { fontSize: 13, lineHeight: 20, fontWeight: '600', color: '#070428' },
  step: { flexDirection: 'row', alignItems: 'center', gap: 8, minHeight: 28 },
  stepIndex: { width: 22, height: 22, borderRadius: 11, backgroundColor: '#F7F9FA', textAlign: 'center', paddingTop: 3, lineHeight: 16, fontSize: 11, color: '#5D5D62' },
  stepLabel: { flex: 1, fontSize: 13, lineHeight: 20, color: '#070428' },
  stepStatus: { fontSize: 12, lineHeight: 18, color: '#239969', fontWeight: '600' },
  bad: { color: '#070428' },
  card: { borderRadius: 16, borderWidth: 1, borderColor: '#F1F1F1', padding: 14, gap: 10, backgroundColor: '#fff' },
  confirm: { borderColor: '#F75B2B', backgroundColor: '#F72B2B0A' },
  cardTitle: { fontSize: 14, lineHeight: 20, fontWeight: '700', color: '#070428' },
  body: { fontSize: 13, lineHeight: 20, color: '#070428' },
  note: { fontSize: 12, lineHeight: 18, color: '#5D5D62' },
  done: { fontSize: 12, lineHeight: 18, color: '#239969', fontWeight: '600' },
  badge: { alignSelf: 'flex-start', borderRadius: 8, paddingHorizontal: 8, paddingVertical: 4, backgroundColor: '#F7F9FA' },
  badgeFail: { backgroundColor: '#F72B2B0A' },
  badgeText: { fontSize: 12, lineHeight: 18, fontWeight: '700', color: '#070428' },
  listRow: { borderTopWidth: 1, borderTopColor: '#F1F1F1', paddingTop: 8, gap: 2, minHeight: 44, justifyContent: 'center' },
  rowTitle: { fontSize: 14, lineHeight: 20, fontWeight: '600', color: '#070428' },
  liveBlock: { gap: 8 },
  quoteBlock: { borderLeftWidth: 4, borderLeftColor: '#2A8F6652', paddingLeft: 10, gap: 2 },
  quote: { fontSize: 13, lineHeight: 20, color: '#070428' },
  compare: { flexDirection: 'row', gap: 8 },
  compareCell: { flex: 1, borderRadius: 10, backgroundColor: '#fff', borderWidth: 1, borderColor: '#F75B2B', padding: 10, gap: 2 },
  actions: { flexDirection: 'row', gap: 8 },
  flex: { flex: 1 },
  outline: { minHeight: 44, borderRadius: 10, borderWidth: 1, borderColor: '#F1F1F1', alignItems: 'center', justifyContent: 'center', paddingHorizontal: 14 },
  outlineText: { fontSize: 14, lineHeight: 20, color: '#070428', fontWeight: '600' },
  primary: { minHeight: 44, borderRadius: 10, backgroundColor: '#191A54', alignItems: 'center', justifyContent: 'center' },
  primaryText: { fontSize: 14, lineHeight: 20, color: '#fff', fontWeight: '700' },
  disabled: { opacity: 0.6 },
});
