import React, { useCallback, useEffect, useRef, useState } from "react";
import { markFirstSignup, takeFirstSignup } from "@/lib/firstSignup";
import { ActivityIndicator, Image, Platform, Pressable, StyleSheet, useWindowDimensions, View } from "react-native";
import { useLocalSearchParams, useRouter, type Href } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import * as Linking from "expo-linking";
import * as WebBrowser from "expo-web-browser";
import * as Crypto from "expo-crypto";
import * as AppleAuthentication from "expo-apple-authentication";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Text from "@/components/Text";
import { FigmaIcon, ui } from "@/components/FigmaUI";
import { useAuthStore } from "@/store/auth";
import { useConsentStore } from "@/store/consent";
import { consentGate, readTermsConsent, rememberAfterConsent } from "@/lib/termsConsent";
import { tokenStorage } from "@/lib/tokenStorage";
import { clearPendingApplication, takePendingApplication } from "@/lib/pendingApplication";
import { rememberLoginReturn, takeLoginReturn } from "@/lib/navigation";
import BrandBackdrop, { LOGIN_TOP } from "@/components/BrandBackdrop";
import { colors, fig } from "@/constants/theme";
import { API_BASE_URL as API_URL } from "@/lib/apiBaseUrl";
import { bottomGap } from "@/lib/bottomGap";
type Provider = "kakao" | "google";
// Apple is the native iOS sheet, not the server handoff Kakao and Google use
type Method = Provider | "apple";
const METHODS: Method[] = Platform.OS === "ios" ? ["kakao", "google", "apple"] : ["kakao", "google"];
type Session = { token: string; refresh_token: string; is_new: boolean };
// A failure this screen describes itself; any other error shows a fixed sentence, never its raw message
class LoginError extends Error {}
const verifierKey = (provider: Provider) => `mazimi_oauth_verifier_${provider}`;
const providerName = (provider: Method) => provider === "kakao" ? "카카오" : provider === "google" ? "Google" : "Apple";
// 응답 없는 요청이 버튼을 붙잡지 않게 한다. 시간 안에 못 받으면 누를 때 다시 확인한다
const PROVIDERS_TIMEOUT_MS = 8000;
const providersKey = ["login-providers"];
const randomHex = () => Array.from(Crypto.getRandomBytes(32), b => b.toString(16).padStart(2, "0")).join("");
async function fetchProviders(): Promise<Record<Method, boolean>> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), PROVIDERS_TIMEOUT_MS);
  try {
    const response = await fetch(`${API_URL}/api/v1/auth/providers`, { signal: controller.signal });
    if (!response.ok) throw new Error("로그인 방식을 불러오지 못했어요.");
    return await response.json() as Record<Method, boolean>;
  } finally { clearTimeout(timer); }
}

export default function Login() {
  const router = useRouter();
  // 기능을 누르다 들어온 경우에만 원래 화면으로 돌아간다. 첫 실행 흐름은 그대로 온보딩으로 간다
  const returnParam = useLocalSearchParams<{ return?: string }>().return;
  const returning = useRef(false);
  returning.current = returnParam === "1" && router.canGoBack();
  const insets = useSafeAreaInsets();
  const { height } = useWindowDimensions();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const handledCode = useRef<string | null>(null);
  const client = useQueryClient();
  const providers = useQuery({ queryKey: providersKey, staleTime: 60000, queryFn: fetchProviders, retry: 1, retryDelay: 500 });
  const [pending, setPending] = useState<Method | null>(null);
  // A second tap before the first one's state update lands must not start a second sign-in
  const inFlight = useRef(false);
  // 카카오에서 돌아온 게 아니면 예전에 취소한 로그인의 복귀 경로를 버린다
  useEffect(() => { if (Platform.OS === "web" && !/[?&](code|error)=/.test(window.location.search)) takeLoginReturn(); }, []);
  // 모든 로그인 방식이 같은 응답(토큰 쌍, 신규 여부)으로 끝난다
  const completeSignIn = useCallback(async (data: Session) => {
    const me = await fetch(`${API_URL}/api/v1/auth/me`, { headers: { Authorization: `Bearer ${data.token}` } });
    if (!me.ok) throw new LoginError("사용자 정보를 불러오지 못했어요.");
    const user = await me.json();
    // 이 계정의 필수 약관 동의를 서버에 먼저 묻는다. 동의 기록이 없으면 앱 대신 동의 화면이 열린다(app/_layout.tsx)
    const consent = await readTermsConsent(data.token);
    await tokenStorage.setItemAsync("mazimi_auth_token", data.token);
    await tokenStorage.setItemAsync("mazimi_refresh_token", data.refresh_token);
    const consentStore = useConsentStore.getState();
    await consentStore.markStarted();
    await consentStore.setAccountCheck(user.id, consent);
    useAuthStore.setState({ token: data.token, refreshToken: data.refresh_token, user, isLoading: false });
    // 돌아갈 화면이 있으면 신청 화면을 새로 쌓지 않고 그 화면으로 돌아간다
    const next = data.is_new || returning.current ? null : await takePendingApplication();
    if (returning.current) await clearPendingApplication();
    // 다른 화면에서 로그인하러 왔으면 그 화면으로 돌려보낸다
    let destination: Href | "back";
    if (data.is_new) { markFirstSignup(); destination = returning.current ? "/onboarding?mode=edit" : "/onboarding"; }
    else {
      // An existing member: no welcome, even if an earlier sign-up was left unfinished.
      takeFirstSignup();
      if (next) { takeLoginReturn(); destination = next; }
      else destination = returning.current ? "back" : takeLoginReturn() ?? "/(tabs)";
    }
    // 동의 화면이 먼저다. 동의하면 그 화면이 이 목적지로 보낸다(로그인 전 화면은 동의 화면이 대신해 홈으로 간다)
    if (consentGate({ check: consent, confirmed: consentStore.accountConfirmed(user.id), deviceAgreed: consentStore.hasRequiredConsent() }) === "consent") {
      rememberAfterConsent(destination === "back" ? null : destination);
      return;
    }
    if (destination === "back") router.back();
    else router.replace(destination);
  }, [router]);
  const finish = useCallback(async (url: string) => {
    const parsed = Linking.parse(url);
    if (parsed.path !== "login" && parsed.hostname !== "login") return;
    const provider: Provider = parsed.queryParams?.provider === "google" ? "google" : "kakao";
    const code = parsed.queryParams?.code;
    const failure = parsed.queryParams?.error;
    if (Platform.OS === "web" && (code || failure)) window.history.replaceState(null, "", "/login");
    if (failure) {
      await tokenStorage.deleteItemAsync(verifierKey(provider));
      setError(failure === "cancelled" ? "로그인을 취소했어요. 다시 선택할 수 있어요." : "인증을 완료하지 못했어요. 다시 시도해 주세요.");
      return;
    }
    if (typeof code !== "string" || handledCode.current === code) return;
    handledCode.current = code;
    setBusy(true);
    try {
      const verifier = await tokenStorage.getItemAsync(verifierKey(provider))
        ?? (provider === "kakao" ? await tokenStorage.getItemAsync("mazimi_oauth_verifier") : null);
      if (!verifier) throw new LoginError("로그인을 시작한 브라우저에서 다시 시도해 주세요.");
      const response = await fetch(`${API_URL}/api/v1/auth/${provider}/exchange`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ code, verifier }) });
      if (!response.ok) throw new LoginError("로그인이 만료됐어요. 다시 시도해 주세요.");
      const data = await response.json() as Session;
      await tokenStorage.deleteItemAsync(verifierKey(provider));
      await tokenStorage.deleteItemAsync("mazimi_oauth_verifier");
      await completeSignIn(data);
    } catch (e) { setError(e instanceof LoginError ? e.message : "로그인에 실패했어요."); }
    finally { setBusy(false); }
  }, [completeSignIn]);
  useEffect(() => {
    const sub = Linking.addEventListener("url", ({ url }) => void finish(url));
    void Linking.getInitialURL().then(url => { if (url) void finish(url); });
    return () => sub.remove();
  }, [finish]);
  const startHandoff = async (provider: Provider) => {
    const verifier = randomHex();
    const challenge = await Crypto.digestStringAsync(Crypto.CryptoDigestAlgorithm.SHA256, verifier);
    await tokenStorage.setItemAsync(verifierKey(provider), verifier);
    const url = `${API_URL}/api/v1/auth/${provider}/start?client=${Platform.OS === "web" ? "web" : "mobile"}&challenge=${challenge}`;
    if (Platform.OS === "web") { if (returning.current) rememberLoginReturn(); window.location.assign(url); return; }
    const result = await WebBrowser.openAuthSessionAsync(url, "mazimi://login");
    if (result.type === "success") await finish(result.url);
    else await tokenStorage.deleteItemAsync(verifierKey(provider));
  };
  // Apple gets SHA-256(nonce); the server checks the token's nonce against the raw one. No name or email is requested
  const startApple = async () => {
    const nonce = randomHex();
    const hashedNonce = await Crypto.digestStringAsync(Crypto.CryptoDigestAlgorithm.SHA256, nonce);
    const credential = await AppleAuthentication.signInAsync({ requestedScopes: [], nonce: hashedNonce });
    if (!credential.identityToken) throw new LoginError("인증을 완료하지 못했어요. 다시 시도해 주세요.");
    const response = await fetch(`${API_URL}/api/v1/auth/apple/native`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ identity_token: credential.identityToken, nonce }) });
    if (!response.ok) throw new LoginError("인증을 완료하지 못했어요. 다시 시도해 주세요.");
    await completeSignIn(await response.json() as Session);
  };
  // 버튼은 로그인 방식 확인을 기다리지 않는다. 확인이 아직이면 누른 뒤에 받아서 이어 간다
  const login = async (method: Method) => {
    if (busy || inFlight.current) return;
    inFlight.current = true;
    setError(""); setBusy(true); setPending(method);
    try {
      const available = providers.data ?? await client.fetchQuery({ queryKey: providersKey, queryFn: fetchProviders, staleTime: 60000 }).catch(() => null);
      if (!available) { setError("로그인 서버에 연결하지 못했어요. 연결을 확인하고 다시 눌러 주세요."); return; }
      const ready = available[method] && (method !== "apple" || await AppleAuthentication.isAvailableAsync());
      if (!ready) { setError(`${providerName(method)} 로그인은 아직 준비 중이에요.`); return; }
      if (method === "apple") await startApple(); else await startHandoff(method);
    } catch (e) {
      // Closing the Apple sheet is silent, like closing the Kakao or Google browser
      const cancelled = (e as { code?: string } | null)?.code === "ERR_REQUEST_CANCELED";
      if (!cancelled) setError(e instanceof LoginError ? e.message : "로그인을 시작하지 못했어요. 다시 시도해 주세요.");
    }
    finally { inFlight.current = false; setBusy(false); setPending(null); }
  };
  const canGoBack = returning.current;
  return <View style={[ui.screen, { backgroundColor: colors.loginBackground, paddingTop: insets.top }]}>
    <BrandBackdrop />
    {canGoBack && <View style={styles.header}><Pressable accessibilityRole="button" accessibilityLabel="뒤로 가기" disabled={busy} onPress={() => router.back()} style={ui.iconButton}><FigmaIcon name="back" size={20} color={fig.color.white} /></Pressable></View>}
    <View style={[styles.login, { top: height * LOGIN_TOP }]}>
      <Text style={styles.heading}>{busy ? "로그인 중…" : "소셜 계정으로 로그인"}</Text>
      <View style={styles.providers}>
        {METHODS.map(provider => {
          const name = providerName(provider);
          // 서버가 꺼 둔 방식만 흐리게 막는다. 확인 중이거나 확인에 실패해도 누를 수 있다
          const unavailable = providers.data?.[provider] === false;
          const label = unavailable ? `${name} 로그인 준비 중` : provider === "apple" ? "Apple로 로그인" : `${name}로 시작하기`;
          return <Pressable key={provider} onPress={() => void login(provider)} disabled={busy || unavailable} hitSlop={6} accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled: busy || unavailable, busy: pending === provider }} style={({ pressed }) => [styles.provider, unavailable && { opacity: 0.5 }, pressed && { opacity: 0.7, transform: [{ scale: 0.96 }] }]}>
            {provider === "kakao" ? <View style={[styles.circle, { backgroundColor: fig.color.kakao }]}><FigmaIcon name="kakao" size={20} color={fig.color.apple} /></View>
              : provider === "apple" ? <View style={[styles.circle, styles.appleCircle]}><Image source={require("../assets/auth/apple-logo.png")} style={styles.appleLogo} resizeMode="contain" /></View>
                : <View style={styles.circle}><Image source={require("../assets/auth/google-signin.png")} style={styles.googleImage} /></View>}
            {pending === provider && <View style={styles.spinner}><ActivityIndicator color={fig.color.white} /></View>}
            {unavailable && <Text style={styles.unavailable}>준비 중</Text>}
          </Pressable>;
        })}
      </View>
      <Pressable accessibilityRole="button" disabled={busy} style={({ pressed }) => [styles.guest, pressed && { opacity: 0.7 }]} onPress={() => { void Promise.all([clearPendingApplication(), useConsentStore.getState().markStarted()]).finally(() => canGoBack ? router.back() : router.replace("/(tabs)")); }}>
        <Text style={styles.guestText}>로그인 없이 둘러보기</Text><View style={styles.guestArrow}><FigmaIcon name="arrow" size={16} color={fig.color.white} /></View>
      </Pressable>
      {!!error && <Text accessibilityRole="alert" style={styles.feedback}>{error}</Text>}
      {providers.isError && <Pressable accessibilityRole="button" onPress={() => void providers.refetch()} style={styles.retry}><Text style={styles.feedback}>로그인 방식 다시 불러오기</Text></Pressable>}
    </View>
    {/* Painted over the absolute login block, so it must let taps through */}
    <View pointerEvents="none" style={{ flex: 1 }} />
    <Text style={[styles.copyright, { paddingBottom: bottomGap(insets.bottom, 28) }]}>© mazimi.corp.</Text>
  </View>;
}
// Figma 09 로그인 166:1598: login block 166:1605 (heading 166:1606, providers 166:1607, guest link 166:1612), © 166:1619.
const styles = StyleSheet.create({
  header: { height: 56, paddingHorizontal: 4, flexDirection: "row", alignItems: "center" },
  login: { position: "absolute", left: 16, right: 16, alignItems: "center" },
  heading: { ...fig.text.semibold14, color: fig.color.white, textAlign: "center" },
  providers: { flexDirection: "row", justifyContent: "center", gap: 20, paddingTop: 16 },
  provider: { width: 52, height: 52, borderRadius: 26, alignItems: "center", justifyContent: "center", boxShadow: fig.shadow.loginButton },
  circle: { width: 52, height: 52, borderRadius: 26, justifyContent: "center", alignItems: "center", overflow: "hidden" },
  googleImage: { width: 52, height: 52 },
  // Owner-approved addition to the Figma frame: Apple's logo-only button, black per Apple's guidelines.
  // assets/auth/apple-logo.png: Apple's "Logo - SIWA - Logo-only - White@3x" artwork (developer.apple.com/design/resources),
  // unmodified. Its 56pt canvas holds a 44pt black square; it is drawn at 56×52/44 so that square fills the 52pt circle
  // with Apple's built-in padding intact, and the circle masks it (the mask Apple allows for logo-only buttons).
  appleCircle: { backgroundColor: "#000000" },
  appleLogo: { width: 56 * 52 / 44, height: 56 * 52 / 44 },
  spinner: { position: "absolute", width: 52, height: 52, borderRadius: 26, backgroundColor: fig.color.overlay, alignItems: "center", justifyContent: "center" },
  unavailable: { position: "absolute", top: 55, ...fig.text.caption10, color: fig.color.white },
  guest: { flexDirection: "row", alignItems: "center", gap: 6, minHeight: 44, marginTop: 20 },
  guestText: { ...fig.text.bold14, color: fig.color.white },
  guestArrow: { width: 20, height: 20, borderRadius: 10, borderWidth: 1, borderColor: fig.color.whiteLine16, backgroundColor: fig.color.whiteLine4, alignItems: "center", justifyContent: "center" },
  feedback: { ...fig.text.body13, color: fig.color.white, textAlign: "center" },
  retry: { minHeight: 44, justifyContent: "center" },
  copyright: { ...fig.text.body12Loose, color: fig.color.white80, textAlign: "center" },
});
