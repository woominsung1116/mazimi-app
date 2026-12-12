import React, { useEffect, useRef, useState } from 'react';
import { Pressable, ScrollView, StyleSheet, View } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { api, type ApplicationPreparation } from '@/lib/api';
import { useAuthStore } from '@/store/auth';
import type { GuidedRow } from '@/lib/formFill/fields';
import { insertable, insertFocused } from '@/lib/formFill/agency';
import { webTarget, sameFormPlan } from '@/lib/formFill/routing';
import {CheckMark} from './FigmaUI';
import { fig } from '@/constants/theme';
import Text from './Text';

type Props = {
  programId: string;
  plan?: ApplicationPreparation;
  url: string;
  loadRows: () => Promise<GuidedRow[]>;
  onReceipt?: () => void;
  apply: (script: string) => boolean;
  onExactPage: boolean;
};
const checks = ['공고명과 모집 회차', '신청인 정보와 자격 요건', '첨부한 서류와 비용'];

export default function AgencyTools({ programId, plan, url, loadRows, onReceipt, apply, onExactPage }: Props) {
  const owner = useAuthStore((s) => s.user?.id);
  const [tab, setTab] = useState<'closed' | 'draft' | 'review' | 'finish'>('closed');
  const [rows, setRows] = useState<GuidedRow[] | null>(null);
  const [chosen, choose] = useState<GuidedRow | null>(null);
  const [note, setNote] = useState('');
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<boolean[]>([]);
  const active = useRef(0);
  const pending = useRef(false);
  useEffect(
    () => () => {
      ++active.current;
    },
    [owner, programId],
  );
  const live = (seq: number) => !!owner && useAuthStore.getState().user?.id === owner && seq === active.current;
  function toggle(next: 'draft' | 'review') {
    if (pending.current) return;
    const seq = ++active.current;
    choose(null);
    setNote('');
    setDone([]);
    setRows(null);
    setTab(tab === next ? 'closed' : next);
    if (next === 'draft' && tab !== next)
      void loadRows()
        .then((list) => {
          if (live(seq)) setRows(list.filter((x) => !x.sensitive && x.value));
        })
        .catch(() => {
          if (live(seq)) setRows([]);
        });
  }
  async function freshPlan() {
    const fresh = await api.getPreparation(programId);
    if (
      !plan ||
      !sameFormPlan(plan, fresh) ||
      webTarget(fresh)?.url !== url ||
      fresh.title !== plan.title ||
      fresh.progress_reset
    )
      throw Error('changed');
    return fresh;
  }
  async function confirm(row: GuidedRow | null) {
    if (!plan || pending.current || !live(active.current)) return;
    const seq = active.current;
    pending.current = true;
    setBusy(true);
    setNote('');
    try {
      const fresh = await freshPlan();
      if (!live(seq)) return;
      if (row) {
        const script = insertFocused(plan, fresh, url, row, chosen === row);
        if (!script || !apply(script)) throw Error('page');
        choose(null);
        setNote('선택한 칸을 확인하세요. 값이 비어 있으면 직접 붙여 넣어 주세요.');
      } else if (tab === 'review' && checks.every((_, i) => done[i])) {
        setTab('finish');
      }
    } catch {
      if (live(seq)) setNote('신청 경로나 공고를 다시 확인해 주세요. 화면을 닫고 비서에서 다시 열 수 있어요.');
    } finally {
      pending.current = false;
      if (live(seq)) setBusy(false);
    }
  }
  function button(label: string, press: () => void, disabled = false) {
    return (
      <Pressable
        accessibilityRole="button"
        disabled={busy || disabled}
        onPress={press}
        style={[s.button, (busy || disabled) && s.off]}
      >
        <Text style={s.link}>{label}</Text>
      </Pressable>
    );
  }
  const ready = !!plan && webTarget(plan)?.url === url;
  return (
    <View>
      <View style={s.line}>
        {button(tab === 'draft' ? '작성 도우미 닫기' : '작성 도우미', () => toggle('draft'))}
        {button(tab === 'review' ? '검토 닫기' : '제출 전 확인', () => toggle('review'))}
        {onReceipt && button('접수증 보관', onReceipt)}
      </View>
      {tab !== 'closed' && (
        <ScrollView style={{ maxHeight: 190 }} keyboardShouldPersistTaps="handled">
          {!!plan && <Text style={s.link}>{plan.title}</Text>}
          {tab === 'draft' && !chosen && (
            <>
              <Text style={s.text}>
                {!rows
                  ? '이 기기에 있는 정보를 확인하고 있어요.'
                  : rows.length
                    ? '필요한 항목만 복사하세요. 칸에 넣기를 쓸 때는 먼저 기관 화면에서 본인의 빈 칸을 누르세요.'
                    : '저장된 정보가 없어요. 기관 화면에 직접 입력해 주세요.'}
              </Text>
              {rows?.map((row) => (
                <View key={row.kind} style={s.line}>
                  <View style={{ flex: 1 }}>
                    <Text style={s.link}>{row.label}</Text>
                    <Text style={s.text}>{row.value}</Text>
                  </View>
                  {button('복사', () => {
                    const seq = active.current;
                    if (row.value && live(seq))
                      void Clipboard.setStringAsync(row.value)
                        .then((ok) => {
                          if (live(seq)) setNote(ok ? row.label + ' 복사됨' : '복사하지 못했어요.');
                        })
                        .catch(() => {
                          if (live(seq)) setNote('복사하지 못했어요.');
                        });
                  })}
                  {onExactPage &&
                    plan &&
                    insertable(plan, url, row) &&
                    button('칸에 넣기', () => {
                      choose(row);
                      setNote('');
                    })}
                </View>
              ))}
            </>
          )}
          {tab === 'draft' && chosen && (
            <>
              <Text style={s.text}>
                {new URL(url).hostname}에 아래 정보 한 항목을 전달해요. 사이트에서 바로 저장할 수 있어요.
              </Text>
              <Text style={s.link}>
                {chosen.label} · {chosen.value}
              </Text>
              <View style={s.line}>
                {button('취소', () => choose(null))}
                {button('이 값만 입력', () => void confirm(chosen), !onExactPage)}
              </View>
            </>
          )}
          {tab === 'review' && (
            <>
              <Text style={s.text}>
                기관 화면의 실제 입력 내용을 직접 대조하세요. 인증과 결제는 본인이 승인해 주세요.
              </Text>
              {checks.map((v, i) => (
                <Pressable
                  key={v}
                  accessibilityRole="checkbox"
                  accessibilityState={{ checked: !!done[i] }}
                  disabled={busy}
                  onPress={() => setDone((prev) => checks.map((_, j) => (i === j ? !prev[j] : !!prev[j])))}
                  style={s.item}
                >
                  <View style={s.box}>{done[i] && <CheckMark color={C.deepGreen}/>}</View>
                  <Text style={s.link}>{v}</Text>
                </Pressable>
              ))}
              {ready &&
                button(
                  '공고 다시 확인하고 직접 제출로 이동',
                  () => void confirm(null),
                  !checks.every((_, i) => done[i]),
                )}
              {!ready && <Text style={s.text}>검토 후 기관에서 직접 제출하세요.</Text>}
            </>
          )}
          {tab === 'finish' && (
            <Text style={s.text}>
              공고와 신청 경로를 다시 확인했어요. 아래 기관 화면에서 직접 제출하고 접수번호가 표시되면 접수증을
              내려받으세요. 결과가 불분명하면 재제출 전에 신청 내역을 확인하세요.
            </Text>
          )}
          {!!note && (
            <Text accessibilityLiveRegion="polite" style={s.text}>
              {note}
            </Text>
          )}
        </ScrollView>
      )}
    </View>
  );
}
const { color: C, text: T } = fig;
const s = StyleSheet.create({
  line: { flexDirection: 'row', alignItems: 'center', flexWrap: 'wrap', gap: 6, marginVertical: 4 },
  button: {
    minHeight: 44,
    justifyContent: 'center',
    paddingHorizontal: 10,
    borderRadius: 10,
    backgroundColor: C.white,
  },
  off: { opacity: 0.5 },
  item: { flexDirection:'row', alignItems:'center', gap:8, minHeight:44 },
  box: {width:22,height:22,borderRadius:6,borderWidth:1,borderColor:C.deepGreen,alignItems:'center',justifyContent:'center'},
  text: { ...T.body13, color: C.black },
  link: { ...T.semibold13, color: C.deepGreen },
});
