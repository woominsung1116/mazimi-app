import React, { useRef, useState } from 'react';
import { Platform, Pressable, StyleSheet, View } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { useRouter } from 'expo-router';
import { useQuery } from '@tanstack/react-query';
import { api, type ApplicationPreparation } from '@/lib/api';
import {
  activeMode,
  channelNames,
  guideNote,
  guideTitle,
  recordAddress,
  refreshedRecord,
  siteNames,
} from '@/lib/applicationGuide';
import { useAuthStore } from '@/store/auth';
import { openApplyUrl } from '@/lib/openExternalUrl';
import { fig } from '@/constants/theme';
import Text from './Text';
import ApplicationBrowser from './ApplicationBrowser';

type Props = { programId: string; supplied?: ApplicationPreparation; busy: boolean };

export default function ApplicationGuideCard({ programId, supplied, busy }: Props) {
  const owner = useAuthStore((s) => s.user?.id);
  // The chat may be historical. Read the current programme by ID, never
  // reconstruct an address or a phone number from the conversation.
  const current = useQuery({
    queryKey: ['preparation', owner, programId],
    queryFn: () => api.getPreparation(programId),
    enabled: !supplied && !!owner && !!programId,
    staleTime: 20000,
  });
  const plan = supplied ?? current.data;
  if (!owner || !plan?.assistance || !plan.policy.can_prepare || plan.progress_reset) return null;
  return (
    <CurrentGuide
      key={[owner, programId, plan.revision, plan.selected_channel, plan.assistance.record?.fingerprint].join(':')}
      owner={owner}
      programId={programId}
      plan={plan}
      busy={busy || current.isFetching}
    />
  );
}
function CurrentGuide({
  owner,
  programId,
  plan,
  busy,
}: {
  owner: string;
  programId: string;
  plan: ApplicationPreparation;
  busy: boolean;
}) {
  const router = useRouter();
  const a = plan.assistance!;
  const [expanded, setExpanded] = useState(false);
  const [feedback, setFeedback] = useState('');
  const [browser, setBrowser] = useState('');
  const [checking, setChecking] = useState(false);
  const opening = useRef(false);
  const mode = activeMode(plan);
  const url = recordAddress(plan);
  const notes = guideNote(plan);
  const canWrite =
    !['redeem', 'automatic', 'restricted', 'referral', 'unavailable'].includes(mode) &&
    !plan.policy.workflow.no_application_required;
  const hints =
    canWrite && url && a.record?.site.startsWith('bokjiro_') ? plan.attachment_hints?.slice(0, 3) : null;
  const channels = (mode === 'choose' ? a.channels : mode === 'confirm' ? a.method_hints : [])
    .map((c) => channelNames[c])
    .filter(Boolean);
  const sameUser = () => useAuthStore.getState().user?.id === owner;
  async function open() {
    if (!url || !sameUser() || opening.current || busy) return;
    opening.current = true;
    setChecking(true);
    setFeedback('');
    try {
      const fresh = await api.getPreparation(programId);
      if (!sameUser()) return;
      const target = refreshedRecord(plan, fresh);
      if (!target) {
        setFeedback('신청 정보가 바뀌었어요. 접수 방식과 공식 안내를 다시 확인해 주세요.');
        return;
      }
      if (Platform.OS === 'web') openApplyUrl(target, { source: 'assistant', linkKind: 'official', programId });
      else setBrowser(target);
    } catch {
      setFeedback('신청처를 확인하지 못했어요. 잠시 후 다시 시도해 주세요.');
    } finally {
      opening.current = false;
      setChecking(false);
    }
  }
  async function copy(value: string) {
    if (!sameUser() || busy) return;
    try {
      if (!(await Clipboard.setStringAsync(value))) throw Error();
      setFeedback('복사했어요.');
    } catch {
      setFeedback('복사하지 못했어요. 직접 입력해 주세요.');
    }
  }
  const button = (label: string, onPress: () => void, primary = false) => (
    <Pressable
      accessibilityRole="button"
      disabled={busy || checking}
      style={[s.button, primary && s.primary, (busy || checking) && s.disabled]}
      onPress={onPress}
    >
      <Text style={[s.buttonText, primary && s.white]}>{label}</Text>
    </Pressable>
  );
  return (
    <View style={s.card}>
      <Text style={s.title}>{guideTitle[mode]}</Text>
      {channels.length > 0 && (
        <Text style={s.line}>
          {mode === 'confirm' ? '공고에 언급된 방법 · ' : ''}
          {channels.join(' · ')}
        </Text>
      )}
      {a.period && <Text style={s.line}>기간 · {a.period}</Text>}
      {a.office && (mode === 'visit' || mode === 'choose') && (
        <Text selectable style={s.line}>
          방문 접수처 · {a.office}
        </Text>
      )}
      {a.instructions.slice(0, expanded ? 3 : 1).map((instruction, i) => (
        <Text selectable key={i} style={s.line}>
          {instruction}
        </Text>
      ))}
      {a.inquiry && (
        <Text selectable style={s.line}>
          문의 · {a.inquiry}
        </Text>
      )}
      {url && a.record
        ? button(
            checking ? '확인 중…' : siteNames[a.record.site] + '에서 이 혜택 안내 보기',
            () => void open(),
            true,
          )
        : null}
      {!!hints?.length && (
        <View style={s.note}>
          <Text style={s.buttonText}>공고에서 찾아볼 파일명</Text>
          {hints.map((name) => (
            <Text key={name} selectable style={s.line}>
              {name}
            </Text>
          ))}
          <Text style={s.line}>기관이 공개한 목록이에요. 현재 회차의 빈 신청서인지 확인한 뒤 내려받아 주세요.</Text>
        </View>
      )}
      {canWrite &&
        plan.form_route === 'guided' &&
        (expanded || !!hints?.length) &&
        (Platform.OS === 'web' ? (
          <Text style={s.line}>마지미 앱의 서류도우미에서 직접 받은 PDF를 작성할 수 있어요.</Text>
        ) : (
          button('내려받은 PDF 작성하기', () => {
            if (sameUser()) router.push({ pathname: '/form-fill', params: { programId, from: 'assistant' } });
          })
        ))}
      {button(expanded ? '준비 메모 닫기' : '준비 메모와 문의문 보기', () => {
        setExpanded((v) => !v);
        setFeedback('');
      })}
      {expanded && (
        <View style={s.note}>
          <Text style={s.buttonText}>기관에 물어볼 내용</Text>
          <Text selectable style={s.line}>
            {notes.message}
          </Text>
          <View style={s.actions}>
            {button('문의문 복사', () => void copy(notes.message))}
            {button('준비 메모 복사', () => void copy(notes.checklist))}
          </View>
        </View>
      )}
      {!!feedback && (
        <Text accessibilityLiveRegion="polite" style={s.line}>
          {feedback}
        </Text>
      )}
      {!!browser && browser === url && (
        <ApplicationBrowser
          information
          plan={plan}
          url={browser}
          programId={programId}
          onClose={() => setBrowser('')}
        />
      )}
    </View>
  );
}
const { color: C, text: T } = fig;
const s = StyleSheet.create({
  card: { gap: 9, padding: 14, borderRadius: 16, backgroundColor: C.primary2, marginVertical: 8 },
  title: { ...T.bold16, color: C.deepGreen },
  line: { ...T.body13, color: C.black },
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: 8 },
  note: { gap: 8, paddingTop: 6 },
  button: {
    minHeight: 44,
    justifyContent: 'center',
    alignItems: 'center',
    padding: 11,
    backgroundColor: C.white,
    borderRadius: 12,
  },
  buttonText: { ...T.semibold13, color: C.deepGreen },
  primary: { backgroundColor: C.deepGreen },
  white: { color: C.white },
  disabled: { opacity: 0.55 },
});
