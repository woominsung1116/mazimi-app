import { useFonts } from "expo-font";
import { Stack, useNavigationContainerRef, usePathname, useRouter } from "expo-router";
import { DefaultTheme, ThemeProvider } from "@react-navigation/native";
import * as SplashScreen from "expo-splash-screen";
import { StatusBar } from "expo-status-bar";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import React, { useCallback, useEffect, useRef } from "react";
import {
  AppState,
  Platform,
  View,
  TouchableOpacity,
  StyleSheet,
  SafeAreaView,
} from "react-native";
import Text from "@/components/Text";
import { FigmaIcon } from "@/components/FigmaUI";
import { retryTimedOutRefresh, useAuthStore } from "../store/auth";
import { useConsentStore } from "../store/consent";
import { consentGate, readTermsConsent } from "@/lib/termsConsent";
import BrandBackdrop from "@/components/BrandBackdrop";
import PushRouting from "@/components/PushRouting";
import WebTitle from "@/components/WebTitle";
import { SessionErrorBanner, useSessionProblem } from "@/components/SessionProblem";
import { trackWebPath } from "@/lib/navigation";
import { sameOnTop } from "@/lib/sameOnTop";
import { purgeLegacyGuestData } from "@/lib/guest";
import { clearFormFillCache } from "@/lib/formFill/cache";
import { sweepVaultLeftovers } from "@/lib/vault";
import { startBehaviorEvents } from "@/lib/analytics";
import { colors, fig } from "@/constants/theme";

// Hold the native launch screen until the device's consent record and fonts are ready.
void SplashScreen.preventAutoHideAsync().catch(() => {});

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 1000 * 60 * 5,
      retry: 2,
    },
  },
});

/** Restores auth session on app start. No navigation — just reads SecureStore. */
function SessionRestore() {
  const { restoreSession, user } = useAuthStore();
  const previousUser = useRef<string | null>(null);
  useEffect(() => {
    if (previousUser.current !== (user?.id ?? null)) queryClient.clear();
    previousUser.current = user?.id ?? null;
  }, [user?.id]);
  const restored = useRef(false);

  useEffect(() => {
    if (!restored.current) {
      restored.current = true;
      restoreSession();
      // A filled PDF left behind by a killed share sheet must not outlive the session.
      void clearFormFillCache();
      // Decrypted vault copies and plaintext leftovers from an interrupted save.
      void sweepVaultLeftovers().catch(() => {});
      // 예전 빌드가 기기에 남긴 비회원 조건을 지운다
      void purgeLegacyGuestData();
      // Behaviour events: app_open, periodic and background sends (lib/analytics.ts).
      startBehaviorEvents();
    }
  }, []);

  // After an outage the stored session comes back by itself when the app
  // returns to the foreground or the browser is online again.
  useEffect(() => {
    const retry = () => {
      const s = useAuthStore.getState();
      if (!s.user && s.sessionError && !s.isLoading) { void s.restoreSession(); return; }
      // A refresh that timed out moments ago may have rotated the token: finish it inside the server's grace window.
      if (s.user) void retryTimedOutRefresh();
    };
    const sub = AppState.addEventListener("change", state => { if (state === "active") retry(); });
    if (Platform.OS === "web" && typeof window !== "undefined") window.addEventListener("online", retry);
    return () => { sub.remove(); if (Platform.OS === "web" && typeof window !== "undefined") window.removeEventListener("online", retry); };
  }, []);

  return null;
}

// Screens that render SessionErrorState themselves (every NonMemberState screen,
// profile-edit and every onboarding step), home (it shows the banner in its own
// flow), and the auth screens. Kept in step with NonMemberState users by check-session.
// The navigator paints its scene container in the theme background; Figma's screens are White.
const NAV_THEME = { ...DefaultTheme, colors: { ...DefaultTheme.colors, background: fig.color.white, card: fig.color.white } };
const NO_SESSION_BANNER = new Set([
  "/", "/profile", "/manage", "/profile-edit", "/login", "/consent",
  "/agent", "/assistant", "/assistant-search", "/benefit-assistant", "/apply-assistant", "/compare", "/agent-history", "/briefing",
  "/notifications", "/applications", "/account",
  "/account-settings", "/campus-verification", "/campus-change", "/login-info", "/login-methods", "/data-requests", "/ai-training-settings",
]);
const showsSessionBanner = (pathname: string) => !NO_SESSION_BANNER.has(pathname) && !pathname.startsWith("/onboarding");

/**
 * Kicks off the one-time AsyncStorage read for consent state. Kept separate
 * from the gating decision itself (see RootLayout) so the loading trigger and
 * the render branch are easy to reason about independently.
 */
function useConsentGate() {
  const isLoaded = useConsentStore((s) => s.isLoaded);
  const hasRequiredConsent = useConsentStore((s) => s.hasRequiredConsent());
  const loadConsent = useConsentStore((s) => s.loadConsent);
  const started = useRef(false);

  useEffect(() => {
    if (!started.current) {
      started.current = true;
      loadConsent();
    }
  }, [loadConsent]);

  return { isLoaded, hasRequiredConsent };
}

/** Screens a signed-in account may see before it agrees: the consent sheet and the texts it links to. */
const BEFORE_CONSENT = new Set(["/consent", "/terms", "/privacy-policy"]);

/**
 * 필수 약관 동의 of the signed-in account (lib/termsConsent.ts). Login asks the server itself; a restored
 * session is asked here, and a failed ask again when the app comes back to the foreground. Sign-out
 * forgets this device's record of the account.
 */
function useAccountConsent(deviceAgreed: boolean) {
  const userId = useAuthStore(s => s.user?.id ?? null);
  const check = useConsentStore(s => userId && s.accountCheck?.userId === userId ? s.accountCheck.check : undefined);
  const confirmed = useConsentStore(s => !!userId && s.accountConfirmed(userId));
  const previousUser = useRef<string | null>(null);
  useEffect(() => {
    if (previousUser.current && !userId) void useConsentStore.getState().clearAccount();
    previousUser.current = userId;
  }, [userId]);
  useEffect(() => {
    if (!userId) return;
    const ask = () => {
      const token = useAuthStore.getState().token;
      if (!token) return;
      void readTermsConsent(token).then(result => {
        if (useAuthStore.getState().user?.id === userId) void useConsentStore.getState().setAccountCheck(userId, result);
      });
    };
    if (useConsentStore.getState().accountCheck?.userId !== userId) ask();
    const sub = AppState.addEventListener("change", state => {
      const current = useConsentStore.getState().accountCheck;
      if (state === "active" && current?.userId === userId && current.check === "failed") ask();
    });
    return () => sub.remove();
  }, [userId]);
  return userId ? consentGate({ check, confirmed, deviceAgreed }) : "pass";
}

interface ErrorBoundaryState {
  hasError: boolean;
  error: Error | null;
}

class GlobalErrorBoundary extends React.Component<
  { children: React.ReactNode },
  ErrorBoundaryState
> {
  constructor(props: { children: React.ReactNode }) {
    super(props);
    this.state = { hasError: false, error: null };
  }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { hasError: true, error };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo) {
    console.error("[GlobalErrorBoundary] Unhandled error:", error);
    console.error("[GlobalErrorBoundary] Component stack:", info.componentStack);
  }

  handleRestart = () => {
    this.setState({ hasError: false, error: null });
  };

  render() {
    if (this.state.hasError) {
      return (
        <SafeAreaView style={errorStyles.container}>
          <View style={errorStyles.content}>
            <View style={errorStyles.emoji}><FigmaIcon name="info" size={32} color={colors.error} /></View>
            <Text style={errorStyles.title}>앱에 문제가 발생했어요</Text>
            <Text style={errorStyles.subtitle}>
              잠시 후 다시 시도해 주세요.
            </Text>
            <TouchableOpacity
              style={errorStyles.button}
              onPress={this.handleRestart}
              activeOpacity={0.8}
            >
              <Text style={errorStyles.buttonText}>다시 시작하기</Text>
            </TouchableOpacity>
          </View>
        </SafeAreaView>
      );
    }
    return this.props.children;
  }
}

const errorStyles = StyleSheet.create({
  container: {
    flex: 1,
    backgroundColor: colors.background,
  },
  content: {
    flex: 1,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 32,
  },
  emoji: {
    fontSize: 24, fontWeight: "700", lineHeight: 36,
    marginBottom: 16,
  },
  title: {
    fontSize: 20, lineHeight: 32,
    fontWeight: "700",
    color: colors.textPrimary,
    textAlign: "center",
    marginBottom: 8,
  },
  subtitle: {
    fontSize: 13, lineHeight: 20,
    color: colors.textMuted,
    textAlign: "center",
    marginBottom: 32,
  },
  button: {
    backgroundColor: colors.primary,
    paddingVertical: 14,
    paddingHorizontal: 32,
    borderRadius: 12,
    minHeight: 44,
    alignItems: "center",
    justifyContent: "center",
  },
  buttonText: {
    color: "#ffffff",
    fontSize: 16, lineHeight: 24,
    fontWeight: "700",
  },
});

export default function RootLayout() {
  const pathname = usePathname();
  useEffect(() => { trackWebPath(); }, [pathname]);
  const router = useRouter();
  const navigation = useNavigationContainerRef();
  const onTop = useCallback((name: string, params?: object) => sameOnTop(navigation.current?.getRootState(), name, params), [navigation]);
  const { isLoaded, hasRequiredConsent } = useConsentGate();
  const gate = useAccountConsent(hasRequiredConsent);
  const needsConsent = gate === "consent";
  const signedIn = useAuthStore(s => !!s.user);
  // The first launch opens on login; after it (signed in, or browsing as a guest) the tabs come first.
  const started = useConsentStore(s => s.started) || signedIn;
  const sessionProblem = useSessionProblem();
  const [fontsLoaded, fontError] = useFonts({
    "Pretendard-Light": require("../assets/fonts/Pretendard-Light.otf"),
    Pretendard: require("../assets/fonts/Pretendard-Regular.otf"),
    "Pretendard-Medium": require("../assets/fonts/Pretendard-Medium.otf"),
    "Pretendard-SemiBold": require("../assets/fonts/Pretendard-SemiBold.otf"),
    "Pretendard-Bold": require("../assets/fonts/Pretendard-Bold.otf"),
  });
  // An account that has not agreed sees only the consent sheet and the texts it links to,
  // however it got here (login, a restored session, a link).
  const ready = isLoaded && (fontsLoaded || !!fontError);
  useEffect(() => {
    if (ready && needsConsent && !BEFORE_CONSENT.has(pathname)) router.replace("/consent");
  }, [ready, needsConsent, pathname, router]);

  // A link to a benefit opens that benefit, also on the first launch: whoever follows it browses as a guest.
  useEffect(() => {
    if (isLoaded && !started && /^\/programs\/[^/]+$/.test(pathname)) void useConsentStore.getState().markStarted();
  }, [isLoaded, started, pathname]);

  // Avoid a false "not agreed" flash while the AsyncStorage read resolves —
  // render nothing but the background until we actually know the state.
  if (!isLoaded || (!fontsLoaded && !fontError)) {
    return (
      <GlobalErrorBoundary>
        <WebTitle />
        <View style={consentLoadingStyles.root}>
          <StatusBar style="light" />
          <BrandBackdrop splash />
        </View>
      </GlobalErrorBoundary>
    );
  }

  return (
    <GlobalErrorBoundary>
      <QueryClientProvider client={queryClient}>
        <WebTitle />
        <StatusBar style={pathname === "/login" || pathname === "/consent" ? "light" : "dark"} backgroundColor={pathname === "/login" || pathname === "/consent" ? colors.loginBackground : colors.background} />
        <SessionRestore />
        {gate === "pass" && <PushRouting />}
        <View style={{ flex: 1 }} onLayout={() => { void SplashScreen.hideAsync().catch(() => {}); }}>
        <ThemeProvider value={NAV_THEME}>
        <Stack
          screenOptions={{
            headerStyle: { backgroundColor: "#FFFFFF" },
            headerTintColor: colors.textPrimary,
            // The stack title style takes no line height; the title is drawn as Figma bold 16/24 text instead.
            headerTitle: ({ children }) => <Text numberOfLines={1} style={{ ...fig.text.bold16, color: colors.textPrimary }}>{children}</Text>,
            headerShadowVisible: false,
            contentStyle: { backgroundColor: "#FFFFFF" },
          }}
        >
          {/* 로그인한 계정이 필수 동의(만 14세, 이용약관, 개인정보 처리 안내)를 서버에 남기기 전에는
              이 화면만 보인다. 뒤로 가기는 로그아웃이고(app/consent.tsx), 동의하면 needsConsent가
              false로 바뀌면서 아래 그룹으로 넘어간다. */}
          <Stack.Protected guard={needsConsent}>
            <Stack.Screen
              name="consent"
              options={{ headerShown: false, gestureEnabled: false }}
            />
          </Stack.Protected>

          {/* 처음 켠 앱은 (tabs)가 없어 로그인 화면부터 보인다 */}
          <Stack.Protected guard={!needsConsent && started}>
            <Stack.Screen name="(tabs)" options={{ headerShown: false }} />
          </Stack.Protected>
          <Stack.Protected guard={!needsConsent}>
            {/* 연타로 같은 화면이 여러 장 쌓이지 않게 한다 (lib/sameOnTop.ts) */}
            <Stack.Screen name="login" options={{ headerShown: false }} dangerouslySingular={onTop} />
            <Stack.Screen name="help" options={{ headerShown: false }} />
            <Stack.Screen
              name="programs/[id]"
              options={{ headerShown: false }}
              dangerouslySingular={onTop}
            />
          </Stack.Protected>

          <Stack.Protected guard={!needsConsent && started}>
            <Stack.Screen name="notifications" options={{ headerShown: false }} dangerouslySingular={onTop} />
            <Stack.Screen name="application/[id]" options={{ headerShown: false }} />
            <Stack.Screen name="applications" options={{ headerShown: false }} />
            <Stack.Screen name="benefit-assistant" options={{ headerShown: false }} dangerouslySingular={onTop} />
            <Stack.Screen name="assistant" options={{ headerShown: false }} dangerouslySingular={onTop} />
            <Stack.Screen name="assistant-search" options={{ headerShown: false }} dangerouslySingular={onTop} />
            <Stack.Screen name="agent-history" options={{ headerShown: false }} dangerouslySingular={onTop} />
            <Stack.Screen name="ai-training-settings" options={{ headerShown: false }} dangerouslySingular={onTop} />
            <Stack.Screen
              name="onboarding/index"
              options={{ headerShown: false }}
              dangerouslySingular={onTop}
            />
            <Stack.Screen
              name="onboarding/step1"
              options={{ headerShown: false }}
              dangerouslySingular={onTop}
            />
            <Stack.Screen
              name="onboarding/step2"
              options={{ headerShown: false }}
              dangerouslySingular={onTop}
            />
            <Stack.Screen
              name="onboarding/step3"
              options={{ headerShown: false }}
              dangerouslySingular={onTop}
            />
            <Stack.Screen name="onboarding/school" options={{ headerShown: false }} dangerouslySingular={onTop} />
            <Stack.Screen name="onboarding/welcome" options={{ headerShown: false, gestureEnabled: false }} dangerouslySingular={onTop} />
            <Stack.Screen name="profile-edit" options={{ headerShown: false }} dangerouslySingular={onTop} />
            <Stack.Screen name="brand-benefits" options={{ headerShown: false }} />
            <Stack.Screen name="similar-benefits" options={{ headerShown: false }} />
            <Stack.Screen name="recommendations" options={{ headerShown: false }} />
            <Stack.Screen name="briefing" options={{ headerShown: false }} />
            <Stack.Screen
              name="compare"
              options={{ title: "혜택 비교", headerShown: false }}
            />
            <Stack.Screen
              name="document-vault"
              options={{ headerShown: false }}
            />
            <Stack.Screen name="vault-viewer" options={{ headerShown: false }} />
            <Stack.Screen
              name="apply-assistant"
              options={{ headerShown: false }}
            />
            <Stack.Screen name="form-fill" options={{ headerShown: false }} />
          </Stack.Protected>

          {/* 정책 전문은 동의 게이트 화면과 로그인 화면 양쪽에서 링크로 열어야 하므로
              항상(동의 여부와 무관하게) 접근 가능해야 한다. */}
          <Stack.Screen
            name="privacy-policy"
            options={{ headerShown: false }}
          />
          <Stack.Screen
            name="terms"
            options={{ headerShown: false }}
          />
          <Stack.Screen name="ai-training-consent" options={{ headerShown: false }} />
          <Stack.Screen name="account" options={{ headerShown: false }} />
          {/* 계정 관리 172:710 and the screens it opens */}
          <Stack.Screen name="account-settings" options={{ headerShown: false }} dangerouslySingular={onTop} />
          <Stack.Screen name="campus-verification" options={{ headerShown: false }} dangerouslySingular={onTop} />
          <Stack.Screen name="campus-change" options={{ headerShown: false }} dangerouslySingular={onTop} />
          <Stack.Screen name="login-info" options={{ headerShown: false }} dangerouslySingular={onTop} />
          <Stack.Screen name="login-methods" options={{ headerShown: false }} dangerouslySingular={onTop} />
          <Stack.Screen name="data-requests" options={{ headerShown: false }} dangerouslySingular={onTop} />
        </Stack>
        </ThemeProvider>
        {sessionProblem && showsSessionBanner(pathname) && <SessionErrorBanner />}
        {/* A restored session waits here for the server's answer instead of opening the app or the consent sheet. */}
        {gate === "wait" && <View style={consentLoadingStyles.hold}><BrandBackdrop splash /></View>}
        </View>
      </QueryClientProvider>
    </GlobalErrorBoundary>
  );
}

const consentLoadingStyles = StyleSheet.create({
  root: {
    flex: 1,
    backgroundColor: colors.primary,
  },
  hold: { ...StyleSheet.absoluteFillObject, backgroundColor: colors.primary },
});
