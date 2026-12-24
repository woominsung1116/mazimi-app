import React, { useCallback, useEffect, useRef, useState } from 'react';
import { Alert, BackHandler, Keyboard, Pressable, ScrollView, StyleSheet, View } from 'react-native';
import Modal from './Modal';
import { useFocusEffect } from 'expo-router';
import { FigmaIcon } from './FigmaUI';
import { panelStatus, stepBack, type PanelMode } from '@/lib/browserPanel';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import WebView from 'react-native-webview';
import Text from './Text';
import AgencyTools from './AgencyTools';
import { findSection, type Section } from '@/lib/formFill/agency';
import { api, type ApplicationPreparation } from '@/lib/api';
import { webTarget, sameFormPlan } from '@/lib/formFill/routing';
import { useAuthStore } from '@/store/auth';
import type { GuidedRow } from '../lib/formFill/fields';
import { fig } from '@/constants/theme';
import { locateApplication, pageOrigin, readStage, stages, type WebStage } from '@/lib/applicationWeb';
import { countOutboundClick, openApplyUrl } from '@/lib/openExternalUrl';

type Props = {
  embedded?: boolean;
  url: string;
  plan?: ApplicationPreparation;
  login?: string;
  information?: boolean;
  programId: string;
  source?: 'assistant' | 'apply_assistant';
  onClose: () => void;
  loadRows?: () => Promise<GuidedRow[]>;
  onReceipt?: () => void;
};

/** Only mounted after approval or the user's explicit selection of a refreshed agency URL.
 * No deep link, client session, login cookies or model-provided address. */
export default function ApplicationBrowser({
  url,
  plan,
  login,
  information = false,
  programId,
  source = 'assistant',
  embedded = false,
  onClose,
  loadRows,
  onReceipt,
}: Props) {
  const origin = pageOrigin(url);
  const [mode, setMode] = useState<PanelMode>('card');
  const [progress, setProgress] = useState(0);
  const collapsed = embedded && mode === 'collapsed';
  const expanded = embedded && mode === 'expanded';
  const compact = embedded && !expanded;
  function resize(value: PanelMode) {
    Keyboard.dismiss();
    setMode(value);
  }
  useFocusEffect(useCallback(() => {
    if (!embedded || mode === 'collapsed') return;
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      resize(stepBack(mode));
      return true;
    });
    return () => subscription.remove();
  }, [embedded, mode]));
  const web = useRef<WebView>(null);
  const counted = useRef(false);
  // The login flow belongs to the user from the very first load. Switching
  // documents keeps the same WebView. No automatic inspection after handover.
  const handover = useRef(!!login || information);
  const [atLogin, setAtLogin] = useState(!!login);
  const inspecting = useRef(false);
  const [stage, setStage] = useState<WebStage>('looking');
  const [manual, setManual] = useState(!!login || information);
  const safeArea = useSafeAreaInsets();
  const owner = useAuthStore((s) => s.user?.id);
  const current = useRef('');
  const generation = useRef(0);
  const [doc, setDoc] = useState(0);
  const [exact, setExact] = useState(false);
  const [message, setMessage] = useState('');
  const [waiting, setWaiting] = useState(false);
  const searching = useRef(false);
  function resetPage() {
    current.current = '';
    setExact(false);
    setDoc(++generation.current);
    searching.current = false;
    setMessage('');
  }
  function find(section: Section) {
    if (!information || !plan || !current.current) return;
    const js = findSection(plan, section);
    if (!js) return;
    searching.current = true;
    setMessage('공식 상세 안내에서만 찾아요. 화면이 그대로라면 메뉴에서 확인해 주세요.');
    web.current?.injectJavaScript(js);
  }
  async function resumeLogin() {
    if (!login || !plan || waiting || !owner) return;
    setWaiting(true);
    try {
      const fresh = await api.getPreparation(programId);
      const target = webTarget(fresh);
      if (useAuthStore.getState().user?.id !== owner) return;
      if (!sameFormPlan(plan, fresh) || target?.url !== url || target?.login !== login) throw Error('changed');
      resetPage();
      setAtLogin(false);
    } catch {
      setMessage('접수처가 바뀌었거나 확인할 수 없어요. 비서에서 다시 열어 주세요.');
    } finally {
      setWaiting(false);
    }
  }
  useEffect(
    () => () => {
      generation.current++;
      current.current = '';
    },
    [],
  );
  const outbound = { source, linkKind: information ? 'official' : 'apply', programId } as const;
  useEffect(() => {
    if (stage !== 'looking' || manual) return;
    const timer = setTimeout(() => {
      inspecting.current = false;
      setStage('manual');
    }, 10000);
    return () => clearTimeout(timer);
  }, [manual, stage]);
  if (!origin || (login && pageOrigin(login) !== origin)) return null;
  function outside() {
    inspecting.current = false;
    resetPage();
    setStage('outside');
  }
  function takeOver() {
    inspecting.current = false;
    handover.current = true;
    setManual(true);
    if (embedded) resize('expanded');
  }
  function close() {
    if (!manual || information) return onClose();
    Alert.alert('기관 화면을 닫을까요?', '입력한 내용이 사라질 수 있어요. 잠시 대화하려면 접어 두세요.', [
      { text: '취소', style: 'cancel' },
      { text: '접어 두기', onPress: () => resize('collapsed') },
      { text: '닫기', style: 'destructive', onPress: onClose },
    ]);
  }
  const status = panelStatus(stage, manual, atLogin, information, progress < 1);
  const content = (
      <View accessibilityViewIsModal={expanded} style={embedded
        ? [s.frame, expanded ? s.expanded : collapsed ? s.collapsed : s.card]
        : [s.page, { paddingTop: safeArea.top, paddingBottom: safeArea.bottom }]}>
        {embedded ? <View style={s.cardBar}>
          <Pressable style={s.summary} accessibilityRole="button" accessibilityLabel={collapsed ? '기관 화면 펼치기' : '기관 화면 접기'}
            accessibilityState={{ expanded: !collapsed }} onPress={() => resize(collapsed ? 'card' : 'collapsed')}>
            <View style={s.dot} />
            <View style={{ flex: 1 }}>
              <Text style={s.status} accessibilityLiveRegion="polite">{status}</Text>
              <Text style={s.domain} numberOfLines={1}>{origin}</Text>
            </View>
            <FigmaIcon name="arrow" rotate={collapsed ? -90 : 90} size={15} color={C.gray66} />
          </Pressable>
          <Pressable style={s.tool} accessibilityRole="button" accessibilityLabel={expanded ? '대화와 함께 보기' : '기관 화면 크게 보기'}
            onPress={() => resize(expanded ? 'card' : 'expanded')}>
            <Text style={s.link}>{expanded ? '축소' : '확대'}</Text>
          </Pressable>
          <Pressable style={s.tool} accessibilityRole="button" accessibilityLabel="기관 화면 닫기" onPress={close}>
            <FigmaIcon name="close" size={17} color={C.black} />
          </Pressable>
        </View> : <View style={s.bar}>
          <Text style={s.host} numberOfLines={2}>
            {origin}
          </Text>
          <Pressable accessibilityRole="button" onPress={onClose} hitSlop={10}>
            <Text style={s.link}>{information ? '안내 닫기' : '비서로 돌아가기'}</Text>
          </Pressable>
        </View>}
        {/* Clipping keeps the same document and typed form values, even when folded. */}
        <View style={collapsed ? s.folded : s.page} pointerEvents={collapsed ? 'none' : 'auto'}
          accessibilityElementsHidden={collapsed} importantForAccessibility={collapsed ? 'no-hide-descendants' : 'auto'}>
        <View style={s.line}>{progress < 1 && stage !== 'outside' ? <View style={[s.progress, { width: `${progress * 100}%` }]} /> : null}</View>
        <ScrollView keyboardShouldPersistTaps="handled" nestedScrollEnabled style={stage === 'outside' ? s.page : s.panelScroll}
          contentContainerStyle={[s.panel, compact && s.compact]}>
          <Text accessibilityLiveRegion="polite" style={[s.note, compact && s.brief]}>
            {stage === 'outside' || !manual
              ? stages[stage]
              : information
                ? '선택한 혜택의 공식 안내예요. 접수 여부와 이용 방법을 확인해 주세요.'
                : atLogin
                  ? '기관에서 직접 로그인한 후 신청 화면으로 이동해 주세요.'
                  : '직접 진행 중이에요. 마지미는 인증·결제·제출 결과를 자동 기록하지 않아요.'}
          </Text>
          {atLogin && stage !== 'outside' && (
            <Pressable
              accessibilityRole="button"
              disabled={waiting}
              onPress={() => void resumeLogin()}
              style={s.action}
            >
              <Text style={s.button}>로그인 후 신청 화면으로</Text>
            </Pressable>
          )}
          {!manual && stage !== 'outside' && (
            <Pressable accessibilityRole="button" onPress={takeOver} style={[s.action, compact && s.quick]}>
              <Text style={[s.button, compact && s.quickText]}>이 화면에서 직접 이어받기</Text>
            </Pressable>
          )}
          {information && plan && stage !== 'outside' && (
            <View style={s.controls}>
              <Pressable accessibilityRole="button" style={s.small} onPress={() => find('method')}>
                <Text style={s.link}>신청 방법 찾기</Text>
              </Pressable>
              <Pressable accessibilityRole="button" style={s.small} onPress={() => find('files')}>
                <Text style={s.link}>서류 항목 찾기</Text>
              </Pressable>
            </View>
          )}
          {!!message && (
            <Text accessibilityLiveRegion="polite" style={s.hint}>
              {message}
            </Text>
          )}
          {manual && !information && !atLogin && stage !== 'outside' && loadRows && (
            <AgencyTools
              key={doc}
              programId={programId}
              plan={plan}
              url={url}
              loadRows={loadRows}
              onReceipt={onReceipt}
              onExactPage={exact}
              apply={(script) => {
                if (
                  !owner ||
                  owner !== useAuthStore.getState().user?.id ||
                  !web.current ||
                  current.current !== url ||
                  doc !== generation.current
                )
                  return false;
                web.current.injectJavaScript(script);
                return true;
              }}
            />
          )}
          {(!compact || stage === 'outside') && <Pressable
            accessibilityRole="button"
            onPress={() => openApplyUrl(url, outbound, { onSuccess: onClose })}
            style={s.fallback}
          >
            <Text style={s.link}>기본 브라우저에서 처음부터 열기</Text>
          </Pressable>}
        </ScrollView>
        {stage !== 'outside' && (
          <View
            style={s.page}
            pointerEvents={manual ? 'auto' : 'none'}
            accessibilityElementsHidden={!manual}
            importantForAccessibility={manual ? 'auto' : 'no-hide-descendants'}
          >
            <WebView
              ref={web}
              source={{ uri: atLogin && login ? login : url }}
              incognito
              cacheEnabled={false}
              sharedCookiesEnabled={false}
              thirdPartyCookiesEnabled={false}
              mixedContentMode="never"
              allowFileAccess={false}
              allowFileAccessFromFileURLs={false}
              allowUniversalAccessFromFileURLs={false}
              originWhitelist={['*']}
              setSupportMultipleWindows
              javaScriptCanOpenWindowsAutomatically={false}
              onOpenWindow={outside}
              onShouldStartLoadWithRequest={(req) => {
                if (req.isTopFrame === false) return req.url.startsWith('https:') || req.url === 'about:blank';
                if (pageOrigin(req.url) === origin) return true;
                outside();
                return false;
              }}
              onLoadStart={() => {
                resetPage();
                inspecting.current = false;
                setProgress(0);
                if (!handover.current) setStage(value => value === 'outside' ? value : 'looking');
              }}
              onLoadProgress={event => setProgress(event.nativeEvent.progress)}
              onNavigationStateChange={(event) => {
                if (current.current && current.current !== event.url) resetPage();
                if (event.url !== 'about:blank' && pageOrigin(event.url) !== origin) {
                  web.current?.stopLoading();
                  outside();
                }
              }}
              onError={outside}
              onHttpError={(e) => {
                if (e.nativeEvent.url === url) outside();
              }}
              onLoad={({ nativeEvent: e }) => {
                if (pageOrigin(e.url) !== origin) {
                  outside();
                  return;
                }
                setProgress(1);
                current.current = e.url;
                setExact(e.url === url);
                if (!counted.current) {
                  counted.current = true;
                  countOutboundClick(outbound);
                }
                if (handover.current) return;
                inspecting.current = true;
                web.current?.injectJavaScript(locateApplication(origin));
              }}
              onMessage={
                manual && !information
                  ? undefined
                  : ({ nativeEvent: e }) => {
                      if (information) {
                        if (
                          searching.current &&
                          e.url === current.current &&
                          (e.data === 'section_visible' || e.data === 'section_missing')
                        ) {
                          searching.current = false;
                          setMessage(
                            e.data === 'section_visible'
                              ? '항목으로 이동했어요. 실제 첨부 여부를 확인해 주세요.'
                              : '해당 항목을 찾지 못했어요. 기관 안내를 직접 확인해 주세요.',
                          );
                        }
                        return;
                      }
                      if (handover.current || !inspecting.current || current.current !== e.url || pageOrigin(e.url) !== origin) return;
                      const next = readStage(e.data);
                      if (!next) return;
                      inspecting.current = false;
                      setStage(next);
                    }
              }
            />
          </View>
        )}
        </View>
      </View>
  );
  if (embedded) return content;
  return <Modal visible onRequestClose={onClose} animationType="slide" presentationStyle="fullScreen">
    {content}
  </Modal>;
}
const { color: C, text: T } = fig;
const s = StyleSheet.create({
  page: { flex: 1, backgroundColor: C.white },
  frame: { backgroundColor: C.white, overflow: 'hidden' },
  expanded: { ...StyleSheet.absoluteFillObject, zIndex: 20, elevation: 8 },
  card: { height: '56%', marginHorizontal: 12, marginVertical: 6, borderRadius: 18, borderWidth: 1, borderColor: C.grayE8 },
  collapsed: { marginHorizontal: 12, marginVertical: 6, borderRadius: 16, borderWidth: 1, borderColor: C.grayE8 },
  folded: { position: 'absolute', top: 62, left: 0, right: 0, height: 360, opacity: 0 },
  cardBar: { paddingLeft: 13, paddingRight: 4, flexDirection: 'row', alignItems: 'center', minHeight: 56 },
  summary: { flex: 1, minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: 8 },
  status: { ...T.bold14, color: C.black },
  domain: { ...T.body11, color: C.gray66 },
  dot: { width: 8, height: 8, borderRadius: 4, backgroundColor: C.primary },
  tool: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  line: { height: 2, backgroundColor: C.grayF1 },
  progress: { height: 2, backgroundColor: C.primary },
  compact: { paddingHorizontal: 12, paddingTop: 8, paddingBottom: 8 },
  brief: { ...T.body13 },
  quick: { marginTop: 6, paddingVertical: 9, minHeight: 40, justifyContent: 'center' },
  quickText: { ...T.semibold14 },
  panelScroll: { flexGrow: 0, maxHeight: '46%' },
  panel: { paddingHorizontal: 18, paddingTop: 14, backgroundColor: C.primary2 },
  bar: { flexDirection: 'row', alignItems: 'center', gap: 10, paddingHorizontal: 18, paddingVertical: 14 },
  host: { flex: 1, ...T.bold14, color: C.black },
  link: { ...T.semibold13, color: C.deepGreen },
  note: { ...T.body16, color: C.black },
  action: { marginTop: 12, borderRadius: 12, padding: 13, backgroundColor: C.deepGreen, alignItems: 'center' },
  button: { ...T.bold16, color: C.white },
  controls: { flexDirection: 'row', gap: 10, marginTop: 8 },
  small: { padding: 12, borderRadius: 12, backgroundColor: C.white, alignItems: 'center', marginVertical: 4 },

  hint: { ...T.body13, color: C.black },
  fallback: { paddingVertical: 12, alignItems: 'center' },
});
