import React, { useRef, useState } from 'react';
import { StyleSheet, View } from 'react-native';
import Text from '@/components/Text';
import Tappable from '@/components/Tappable';
import { fig } from '@/constants/theme';
import { api } from '@/lib/api';

// Keep control of the report in the app. Do not copy the answer, the user's
// prompt, an attachment or draft values into a new message or analytics event.
export default function ReportAnswer({ runId }: { runId: string }) {
  const [phase, setPhase] = useState<'idle' | 'confirm' | 'sending' | 'done' | 'error'>('idle');
  const sending = useRef(false);
  const submit = async () => {
    if (sending.current || (phase !== 'confirm' && phase !== 'error')) return;
    sending.current = true;
    setPhase('sending');
    try {
      const result = await api.reportAgentAnswer(runId);
      setPhase(result.reported ? 'done' : 'error');
    } catch {
      setPhase('error');
    } finally {
      sending.current = false;
    }
  };
  if (phase === 'done') return <Text accessibilityLiveRegion="polite" style={s.label}>신고가 접수됐어요.</Text>;
  if (phase === 'idle') return (
    <Tappable accessibilityRole="button" accessibilityLabel="이 답변 신고" style={s.button} onPress={() => setPhase('confirm')}>
      <Text style={s.label}>답변 신고</Text>
    </Tappable>
  );
  const busy = phase === 'sending';
  return <View style={s.panel}>
    <Text style={s.body}>잘못되거나 부적절한 답변인가요? 이 답변에 신고 표시를 남기고 앞으로 학습 자료를 만들 때 제외해요.</Text>
    {phase === 'error' && <Text accessibilityRole="alert" style={s.body}>접수 여부를 확인하지 못했어요. 다시 시도해 주세요.</Text>}
    <View style={s.actions}>
      <Tappable accessibilityRole="button" disabled={busy} onPress={() => setPhase('idle')} style={s.button}><Text style={s.label}>취소</Text></Tappable>
      <Tappable accessibilityRole="button" disabled={busy} onPress={() => void submit()} style={s.button}>
        <Text style={s.label}>{busy ? '접수 중…' : phase === 'error' ? '다시 신고' : '신고하기'}</Text>
      </Tappable>
    </View>
  </View>;
}

const s = StyleSheet.create({
  button: { minHeight: 44, minWidth: 44, justifyContent: 'center', alignSelf: 'flex-start' },
  label: { ...fig.text.semibold13, color: fig.color.secondary },
  body: { ...fig.text.body13, color: fig.color.secondary },
  panel: { gap: 8 },
  actions: { flexDirection: 'row', gap: 20, alignItems: 'center' },
});
