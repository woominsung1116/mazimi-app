import React, { useEffect, useRef, useState } from 'react';
import { Modal, Pressable, ScrollView, StyleSheet, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import WebView from 'react-native-webview';
import Text from './Text';
import * as Clipboard from 'expo-clipboard';
import type { GuidedRow } from '../lib/formFill/fields';
import { fig } from '@/constants/theme';
import { locateApplication, pageOrigin, readStage, stages, type WebStage } from '@/lib/applicationWeb';
import { countOutboundClick, openApplyUrl } from '@/lib/openExternalUrl';

type Props = {url: string; login?: string; information?: boolean; programId: string; source?: 'assistant' | 'apply_assistant'; onClose: () => void;
  loadRows?: () => Promise<GuidedRow[]>; onReceipt?: () => void};

/** Only mounted after approval or the user's explicit selection of a refreshed agency URL.
 * No deep link, client session, login cookies or model-provided address. */
export default function ApplicationBrowser({url, login, information = false, programId, source = 'assistant', onClose, loadRows, onReceipt}: Props) {
  const origin = pageOrigin(url);
  const web = useRef<WebView>(null);
  const counted = useRef(false);
  // The login flow belongs to the user from the very first load. Switching
  // documents keeps the same WebView. Never inspect an authenticated page.
  const handover = useRef(!!login || information);
  const [atLogin, setAtLogin] = useState(!!login);
  const inspecting = useRef(false);
  const [stage, setStage] = useState<WebStage>('looking');
  const [manual, setManual] = useState(!!login || information);
  const safeArea = useSafeAreaInsets();
  const [tools, setTools] = useState<'closed'|'draft'|'review'>('closed');
  const [rows, setRows] = useState<GuidedRow[] | null>(null);
  const [copied, setCopied] = useState('');
  function toggleDraft() {
    if (tools === 'draft') { setTools('closed'); return; }
    setTools('draft');
    if (!rows && loadRows) void loadRows().then(r => setRows(r.filter(x => !x.sensitive && x.value))).catch(() => setRows([]));
  }
  const outbound = {source, linkKind:information ? 'official' : 'apply', programId} as const;
  useEffect(() => {
    if (stage !== 'looking' || manual) return;
    const timer = setTimeout(() => { inspecting.current = false; setStage('manual'); }, 10000);
    return () => clearTimeout(timer);
  }, [manual,stage]);
  if (!origin || (login && pageOrigin(login) !== origin)) return null;
  function outside() {
    inspecting.current = false;
    setStage('outside');
  }
  function takeOver() {
    inspecting.current = false;
    handover.current = true;
    setManual(true);
  }
  return <Modal visible onRequestClose={onClose} animationType="slide" presentationStyle="fullScreen">
    <View style={[s.page,{paddingTop:safeArea.top,paddingBottom:safeArea.bottom}]}>
      <View style={s.bar}>
        <Text style={s.host} numberOfLines={2}>{origin}</Text>
        <Pressable accessibilityRole="button" onPress={onClose} hitSlop={10}><Text style={s.link}>{information ? '안내 닫기' : '비서로 돌아가기'}</Text></Pressable>
      </View>
      <View style={s.panel}>
        <Text accessibilityLiveRegion="polite" style={s.note}>{stage === 'outside' || !manual ? stages[stage] : information ? '선택한 혜택의 공식 안내예요. 접수 여부와 이용 방법을 확인해 주세요.' : atLogin ? '기관에서 직접 로그인한 후 신청 화면으로 이동해 주세요.' : '직접 진행 중이에요. 마지미는 인증·결제·제출 결과를 자동 기록하지 않아요.'}</Text>
        {atLogin && stage !== 'outside' && <Pressable accessibilityRole="button" onPress={() => setAtLogin(false)} style={s.action}>
          <Text style={s.button}>로그인 후 신청 화면으로</Text>
        </Pressable>}
        {!manual && stage !== 'outside' && <Pressable accessibilityRole="button" onPress={takeOver} style={s.action}>
          <Text style={s.button}>이 화면에서 직접 이어받기</Text>
        </Pressable>}
        {manual && !atLogin && stage !== 'outside' && loadRows ? <>
          <View style={s.controls}>
            <Pressable accessibilityRole="button" onPress={toggleDraft} style={s.small}><Text style={s.link}>{tools === 'draft' ? '작성 도우미 닫기' : '작성 도우미'}</Text></Pressable>
            <Pressable accessibilityRole="button" onPress={() => setTools(tools === 'review' ? 'closed' : 'review')} style={s.small}><Text style={s.link}>{tools === 'review' ? '검토 닫기' : '제출 전 확인'}</Text></Pressable>
          </View>
          {tools === 'draft' && <ScrollView style={{maxHeight:156}} keyboardShouldPersistTaps="handled">
            <Text style={s.hint}>{!rows ? '내 정보를 확인하고 있어요.' : '필요한 항목만 눌러 복사한 뒤 아래 신청서에 붙여 넣으세요.'}</Text>
            {rows?.map(row => <Pressable key={row.kind} accessibilityRole="button" accessibilityLabel={row.label+' 복사'} style={s.row}
              onPress={() => { if (row.value && !row.sensitive) void Clipboard.setStringAsync(row.value).then(() => setCopied(row.kind)).catch(() => setCopied('failed')); }}>
              <Text style={s.link}>{row.label}</Text><Text style={[s.hint,{flex:1}]}>{row.value}</Text>
              <Text style={s.link}>{copied === row.kind ? '복사됨' : '복사'}</Text>
            </Pressable>)}
            {copied === 'failed' && <Text style={s.hint}>복사하지 못했어요. 직접 입력해 주세요.</Text>}
          </ScrollView>}
          {tools === 'review' && <View>
            <Text style={s.hint}>공고와 모집 회차, 대상·순위, 주소와 첨부 서류를 확인해 주세요. 기관 화면에서 직접 제출한 뒤 접수번호를 확인하세요.</Text>
            {onReceipt && <Pressable accessibilityRole="button" style={s.small} onPress={onReceipt}><Text style={s.link}>기관 화면을 닫고 받은 접수증 보관하기</Text></Pressable>}
          </View>}
        </> : null}
        <Pressable accessibilityRole="button" onPress={() => openApplyUrl(url,outbound,{onSuccess:onClose})} style={s.fallback}>
          <Text style={s.link}>기본 브라우저에서 처음부터 열기</Text>
        </Pressable>
      </View>
      {stage !== 'outside' && <View style={s.page} pointerEvents={manual ? 'auto' : 'none'} accessibilityElementsHidden={!manual} importantForAccessibility={manual ? 'auto' : 'no-hide-descendants'}>
        <WebView ref={web} source={{uri:atLogin && login ? login : url}} incognito cacheEnabled={false} sharedCookiesEnabled={false}
          thirdPartyCookiesEnabled={false} mixedContentMode="never" allowFileAccess={false}
          allowFileAccessFromFileURLs={false} allowUniversalAccessFromFileURLs={false}
          originWhitelist={['*']} setSupportMultipleWindows javaScriptCanOpenWindowsAutomatically={false}
          onOpenWindow={outside}
          onShouldStartLoadWithRequest={req => {
            if (req.isTopFrame === false) return req.url.startsWith('https:') || req.url === 'about:blank';
            if (pageOrigin(req.url) === origin) return true;
            outside(); return false;
          }}
          onNavigationStateChange={event => {
            if (event.url !== 'about:blank' && pageOrigin(event.url) !== origin) {
              web.current?.stopLoading(); outside();
            }
          }}
          onError={outside} onHttpError={e => { if (e.nativeEvent.url === url) outside(); }}
          onLoad={({nativeEvent:e}) => {
            if (pageOrigin(e.url) !== origin) { outside(); return; }
            if (!counted.current) { counted.current = true; countOutboundClick(outbound); }
            if (handover.current) return;
            inspecting.current = true;
            web.current?.injectJavaScript(locateApplication(origin));
          }}
          onMessage={manual ? undefined : ({nativeEvent:e}) => {
            if (handover.current || !inspecting.current || pageOrigin(e.url) !== origin) return;
            const next = readStage(e.data);
            if (!next) return;
            inspecting.current = false; setStage(next);
          }} />
      </View>}
    </View>
  </Modal>;
}
const {color: C, text: T} = fig;
const s = StyleSheet.create({
  page: {flex:1,backgroundColor:C.white},
  panel: {paddingHorizontal:18,paddingTop:14,backgroundColor:C.primary2},
  bar: {flexDirection:'row',alignItems:'center',gap:10,paddingHorizontal:18,paddingVertical:14},
  host: {flex:1,...T.bold14,color:C.black},
  link: {...T.semibold13,color:C.deepGreen},
  note: {...T.body16,color:C.black},
  action: {marginTop:12,borderRadius:12,padding:13,backgroundColor:C.deepGreen,alignItems:'center'},
  button: {...T.bold16,color:C.white},
  controls: {flexDirection:'row',gap:10,marginTop:8},
  small: {padding:12,borderRadius:12,backgroundColor:C.white,alignItems:'center',marginVertical:4},
  row: {flexDirection:'row',alignItems:'center',gap:12,paddingVertical:12},
  hint: {...T.body13,color:C.black},
  fallback: {paddingVertical:12,alignItems:'center'},
});
