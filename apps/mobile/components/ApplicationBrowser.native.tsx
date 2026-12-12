import React, { useEffect, useRef, useState } from 'react';
import { Modal, Pressable, StyleSheet, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import WebView from 'react-native-webview';
import Text from './Text';
import { fig } from '@/constants/theme';
import { locateApplication, pageOrigin, readStage, stages, type WebStage } from '@/lib/applicationWeb';
import { countOutboundClick, openApplyUrl } from '@/lib/openExternalUrl';

type Props = {url: string; login?: string; programId: string; source?: 'assistant' | 'apply_assistant'; onClose: () => void};

/** Only mounted after approval or the user's explicit selection of a refreshed agency URL.
 * No deep link, client session, login cookies or model-provided address. */
export default function ApplicationBrowser({url, login, programId, source = 'assistant', onClose}: Props) {
  const origin = pageOrigin(url);
  const web = useRef<WebView>(null);
  const counted = useRef(false);
  // The login flow belongs to the user from the very first load. Switching
  // documents keeps the same WebView. Never inspect an authenticated page.
  const handover = useRef(!!login);
  const [atLogin, setAtLogin] = useState(!!login);
  const inspecting = useRef(false);
  const [stage, setStage] = useState<WebStage>('looking');
  const [manual, setManual] = useState(!!login);
  const safeArea = useSafeAreaInsets();
  const outbound = {source, linkKind:'apply', programId} as const;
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
        <Pressable accessibilityRole="button" onPress={onClose} hitSlop={10}><Text style={s.link}>비서로 돌아가기</Text></Pressable>
      </View>
      <View style={s.panel}>
        <Text accessibilityLiveRegion="polite" style={s.note}>{stage === 'outside' || !manual ? stages[stage] : atLogin ? '기관에서 직접 로그인한 후 신청 화면으로 이동해 주세요.' : '직접 진행 중이에요. 마지미는 인증·결제·제출 결과를 자동 기록하지 않아요.'}</Text>
        {atLogin && stage !== 'outside' && <Pressable accessibilityRole="button" onPress={() => setAtLogin(false)} style={s.action}>
          <Text style={s.button}>로그인 후 신청 화면으로</Text>
        </Pressable>}
        {!manual && stage !== 'outside' && <Pressable accessibilityRole="button" onPress={takeOver} style={s.action}>
          <Text style={s.button}>이 화면에서 직접 이어받기</Text>
        </Pressable>}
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
  fallback: {paddingVertical:14,alignItems:'center'},
});
