import React, { useEffect, useState } from "react";
import { Image, RefreshControl, ScrollView, StyleSheet, useWindowDimensions, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import Text from "@/components/Text";
import Tappable from "@/components/Tappable";
import LockedSection from "@/components/LockedSection";
import ConditionsState from "@/components/ConditionsState";
import DeadlineBadge from "@/components/DeadlineBadge";
import { BenefitCard, CategoryTabs, EmptyState, figmaAssets, FigmaIcon, ScreenHeader, SectionTitle, ui } from "@/components/FigmaUI";
import { useLoginPrompt } from "@/components/LoginPromptDialog";
import { useMemberAction } from "@/components/MemberAction";
import { useSchoolSelection } from "@/lib/useSchoolSelection";
import { api, ApiRequestError, displayTitle, programTypeLabel, summaryLine } from "@/lib/api";
import { usePullToRefresh } from "@/lib/usePullToRefresh";
import { PROFILE_RETRY_TOAST, useBenefitProfile, useProfileStatus } from "@/lib/useBenefitProfile";
import { useAuthStore } from "@/store/auth";
import { useIsGuest } from "@/lib/guest";
import { SessionErrorBanner, useSessionProblem } from "@/components/SessionProblem";
import { errorCopy } from "@/lib/errorCopy";
import { IMMINENT_DAYS, isImminent, notShown } from "@/lib/deadline";
import { recommendationCardProgram } from "@/components/RecommendationCard";
import { useQuickSurvey } from "@/components/QuickSurvey";
import ResumeApplicationDialog from "@/components/ResumeApplicationDialog";
import { loadEach } from "@/lib/programBatch";
import { cardEligibility } from "@/lib/verifiedSections";
import { useCategorySupport, useRecommendations } from "@/lib/catalogue";
import { CATEGORY_STYLE, categoryStyleOf } from "@/constants/categoryStyle";
import { ALL_TAB, CAMPUS_TAB, FIELD_TABS, fieldLabelOf, fieldTab, PROVIDER_TABS, providerTab, tabQuery, type CategoryTab } from "@/constants/fields";
import { fig } from "@/constants/theme";
import { useAgentEntryHidden } from "@/lib/useAgentEntry";
import { FSS_FINLIFE_URL, openOfficialInfo } from "@/lib/externalInfo";
import { notify } from "@/lib/notify";
import { largestStatedAmount } from "@/lib/displayCopy";
import { noteDetailEntry } from "@/lib/analytics";
import { countFor, readCandidateCount, saveCandidateCount, type StoredCount } from "@/lib/candidateCount";
import { HomeBenefitListSkeleton, HomeTileRowSkeleton } from "@/components/Skeleton";

/** Application states still in progress (이어 신청 팝업 174:896). */
const IN_PROGRESS = new Set(["planning", "applying", "submission_unconfirmed"]);
/** 홈 추천 카드 수 (34065:6176). */
const HOME_CARDS = 4;

/** Each category tab's name, as CategoryTabs draws it. */
const TAB_NAMES = new Map<CategoryTab, string>([...PROVIDER_TABS.map(tab => [providerTab(tab.value), tab.label] as const), [CAMPUS_TAB, "대학"], ...FIELD_TABS.map(tab => [fieldTab(tab.value), tab.label] as const)]);

/** Home 마감 임박 request (contract §5); an older server ignores closing_within, so isImminent filters again. */
export const IMMINENT_QUERY = { status: "open", closing_within: IMMINENT_DAYS, sort: "deadline", per_page: 10 } as const;

export default function HomeScreen() {
  const router = useRouter();
  const [category, setCategory] = useState<CategoryTab>(ALL_TAB);
  const school = useSchoolSelection();
  const activeCategory = category === CAMPUS_TAB && !school.showCampus ? ALL_TAB : category;
  useEffect(() => { if (!school.showCampus && category === CAMPUS_TAB) setCategory(ALL_TAB); }, [school.showCampus, category]);
  const profile = useBenefitProfile();
  const profileStatus = useProfileStatus();
  const user = useAuthStore(s => s.user);
  const restoring = useAuthStore(s => s.isLoading);
  const isGuest = useIsGuest();
  const sessionProblem = useSessionProblem();
  const login = useLoginPrompt();
  const categories = useCategorySupport();
  // 홈 shows 4 cards: the server sends those, the totals and the largest stated amount.
  // The cards skip what 마감 임박 already shows, so a few more are read.
  const recommend = useRecommendations(profile, HOME_CARDS + IMMINENT_QUERY.per_page);
  // 409: saved conditions are incomplete; treat as "no conditions yet".
  const needsConditions = !profile || (recommend.error instanceof ApiRequestError && recommend.error.status === 409);
  // 회원만 맞춤 추천을 본다 (F7.1). 조건이 없으면 조건 입력으로, 비회원은 가입 안내로 보낸다
  const goRecommendation = () => {
    // A failed read is "try again", never "you have no conditions" (no detour to onboarding).
    if (profileStatus.state === "error") { member.say(PROFILE_RETRY_TOAST); profileStatus.retry(); return; }
    router.push("/recommendations");
    if (needsConditions) router.push("/onboarding?mode=edit");
  };
  // A restoring member's tap runs once the session and the saved conditions are known; only a guest is asked to log in.
  const member = useMemberAction({ reco: { run: goRecommendation, ready: profileStatus.state !== "loading" && (!profile || !recommend.isLoading) } });
  const openRecommendation = () => member.run("reco", () => login.prompt("로그인하고 조건을 저장하면 내 조건에 맞는 혜택을 찾아드려요."));
  // 이어 신청 팝업 174:896: a member with an application in progress is offered to continue it.
  const applications = useQuery({ queryKey: ["applications", user?.id], queryFn: api.getMyApplications, enabled: !!user });
  const canList = !restoring && (!user || !!profile);
  const region = profile?.region_code;
  const deadlines = useQuery({ queryKey: ["home-imminent", region], queryFn: () => api.getPrograms({ ...IMMINENT_QUERY, region }), enabled: !restoring });
  // The top 4 recommendations render from their items. An item without a summary
  // (today's server) gets its programme read, at most 4 calls, so the card keeps
  // the summary it showed before; a failed read leaves the item's own fields.
  const imminent = (deadlines.data?.items ?? []).filter(p => isImminent(p)).slice(0, IMMINENT_QUERY.per_page);
  const imminentIds = new Set(imminent.map(p => p.id));
  const topItems = notShown(recommend.data?.items ?? [], imminentIds, item => item.program_id, HOME_CARDS);
  const summaryIds = topItems.filter(item => !item.summary_display?.trim() && !item.summary?.trim()).map(item => item.program_id);
  const topPrograms = useQuery({ queryKey: ["home-recommended", summaryIds], queryFn: () => loadEach(summaryIds, api.getProgram).catch(() => []), enabled: !!profile && !activeCategory && summaryIds.length > 0, staleTime: 5 * 60_000 });
  const programById = new Map((topPrograms.data ?? []).map(p => [p.id, p]));
  const recommendedPrograms = topItems.map(item => programById.get(item.program_id) ?? recommendationCardProgram(item));
  const campus = useQuery({ queryKey: ["campus", school], queryFn: () => api.getCampusPrograms(school.school, school.enrollmentStatus), enabled: school.showCampus });
  // Members only: a guest draft left by an older build never turns the list into recommendations (F7.1).
  const showRecommended = !!user && !!profile && !activeCategory && !recommend.isError;
  const browse = useQuery({ queryKey: ["home-browse", activeCategory, region, categories], queryFn: () => api.getPrograms({ status: "open", region, ...tabQuery(activeCategory, categories !== false), per_page: HOME_CARDS + IMMINENT_QUERY.per_page }), enabled: canList && activeCategory !== CAMPUS_TAB && categories !== undefined && !showRecommended });
  const cards = notShown(activeCategory === CAMPUS_TAB ? campus.data?.items ?? [] : showRecommended ? recommendedPrograms : canList ? browse.data?.items ?? [] : [], imminentIds, p => p.id, HOME_CARDS);
  const recommendationById = new Map(recommend.data?.items.map(p => [p.program_id, p]));
  const sectionEnabled = recommend.data?.verified_section_enabled === true;
  // The query the card list shows; a failed one offers a retry, never "아직 없어요".
  const cardsQuery = activeCategory === CAMPUS_TAB ? campus : showRecommended ? recommend : browse;
  const cardsFailed = cardsQuery.isError;
  const candidateCount = recommend.isError ? undefined : recommend.data?.total_available;
  // The member's last count on this device, shown while the count is read again (none yet, or changed conditions: 찾는 중이에요, same line height).
  const profileVersion = profileStatus.version;
  const userId = user?.id;
  const [lastCount, setLastCount] = useState<{ userId: string; count: StoredCount | null }>();
  useEffect(() => { if (!userId) { setLastCount(undefined); return; } let live = true; void readCandidateCount(userId).then(count => { if (live) setLastCount({ userId, count }); }); return () => { live = false; }; }, [userId]);
  useEffect(() => { if (userId && candidateCount != null) void saveCandidateCount(userId, candidateCount, profileVersion); }, [userId, candidateCount, profileVersion]);
  const storedCount = lastCount && lastCount.userId === userId ? countFor(lastCount.count, profileVersion) : null;
  const countPending = candidateCount == null && (recommend.isFetching || restoring || (!!user && profileStatus.state === "loading"));
  const heroCount = candidateCount != null ? `${candidateCount.toLocaleString()}건` : !countPending ? "어떤 혜택이 있을까요?" : storedCount != null ? `${storedCount.toLocaleString()}건` : "찾는 중이에요";
  // 34065:6176 "지원금 최대": only from an amount a 조건 확인됨 candidate states; otherwise the hero keeps the count.
  const largest = recommend.isError ? null : largestStatedAmount(recommend.data);
  const pull = usePullToRefresh(() => { survey.refresh(); if (user && profile) void recommend.refetch(); void cardsQuery.refetch(); return deadlines.refetch(); });
  // 166:1156: the list's own name, the selected tab's when one is chosen ("장학금 혜택 전체 보기")
  const tabName = TAB_NAMES.get(activeCategory);
  const moreLabel = `${tabName ? (tabName.endsWith("혜택") ? tabName : `${tabName} 혜택`) : showRecommended ? "추천 혜택" : "혜택 둘러보기"} 전체 보기`;
  const { width } = useWindowDimensions();
  const slideWidth = Math.min(width, 520) - 32;
  // 폭 390(166:1024) 미만에서만 마감 임박 카드를 줄여 셋째 카드가 390일 때처럼 30 걸쳐 보이게
  const tileWidth = Math.min(fig.component.tile.width, Math.floor((width - 16 * 3 - 30) / 2));
  const tileScale = tileWidth / fig.component.tile.width;
  const [activeSlide, setSlide] = useState(0);
  const agentHidden = useAgentEntryHidden();
  const viewport = React.useRef({ top: 0, height: 0, bannerTop: 0, bannerHeight: 0 });
  const [bannerVisible, setBannerVisible] = useState(false);
  const checkVisibility = () => {
    const v = viewport.current;
    const visible = Math.min(v.bannerTop + v.bannerHeight, v.top + v.height) - Math.max(v.bannerTop, v.top);
    setBannerVisible(v.bannerHeight > 0 && visible >= v.bannerHeight / 2);
  };
  const survey = useQuickSurvey("home", !!user && !sessionProblem, bannerVisible && activeSlide === (agentHidden ? 0 : 1));
  // Banner slides (166:1077, dots 166:1110), in priority order: 비서 first, then the frame's slides and 금융상품 한눈에
  // (금융 콘텐츠 운영 E안), which opens 금융감독원's page itself, never with profile or search terms.
  // 질문으로 혜택 찾기 only fills a free slot; /assistant opens it from its own card either way.
  // Every slide is badge, two-line title and one-line caption (captions fit 182 at 360dp).
  const slides = [
    ...(agentHidden ? [] : [{ key: "agent", label: "마지미 비서", badge: "비서", title: "마지미 비서\n무엇을 맡길까요?", caption: "찾기·조건 확인·준비 정리는 바로 해요", image: CATEGORY_STYLE.agent.image, onPress: () => router.push("/agent") }]),
    { key: "vault", label: "서류를 미리 준비하고 혜택을 놓치지 마세요", badge: "신청 준비", title: "서류를 미리 준비하고\n혜택을 놓치지 마세요", caption: "내 서류 보관함 바로가기", image: figmaAssets.benefit, onPress: () => router.push("/vault") },
    // 저장한 혜택, 다음 할 일 is every member's, independent of the 비서 flag.
    ...(user ? [{ key: "briefing", label: "저장한 혜택, 다음 할 일", badge: "다음 할 일", title: "저장한 혜택\n다음 할 일", caption: "마감과 준비할 서류를 한곳에서 봐요", image: figmaAssets.books, onPress: () => router.push("/briefing") }] : []),
    { key: "finance", label: "금융상품 한눈에, 금융감독원 사이트 열기", badge: "금융상품 한눈에", title: "예·적금이\n궁금하다면?", caption: "금융감독원 공시 정보를 확인해 보세요", image: CATEGORY_STYLE.finance.image, onPress: () => void openOfficialInfo(FSS_FINLIFE_URL, "home").then(opened => { if (!opened) notify("공식 페이지를 열지 못했어요."); }) },
    { key: "assistant", label: "복학·독립·취업 준비, 지금 필요한 혜택부터", badge: "상황별 추천", title: "복학·독립·취업 준비\n지금 필요한 혜택부터", caption: "상황별 후보 찾기 · 공통 서류 비교", image: figmaAssets.scholarship, onPress: () => router.push("/assistant") },
    { key: "search", label: "질문으로 혜택 찾기", badge: "질문 검색", title: "질문으로\n혜택 찾기", caption: "예: 부산 휴학생 장학금이 있을까?", image: figmaAssets.searchEmpty, onPress: () => router.push("/assistant-search") },
  ].slice(0, 5);
  if (survey.banner) {
    slides.splice(agentHidden ? 0 : 1, 0, survey.banner);
    slides.length = Math.min(slides.length, 5);
  }
  const carousel = slides.map(slide => slide.key).join("-");
  useEffect(() => { setSlide(0); }, [carousel]);
  const browseAll = () => router.navigate({ pathname: "/explore", params: { category: activeCategory } });
  // 홈 166:1024, top to bottom: hero, 마감 임박, banners, 내 조건 맞춤 추천.
  return <View style={ui.screen}>
    <ScreenHeader />
    {sessionProblem && <SessionErrorBanner inline />}
    <ScrollView showsVerticalScrollIndicator={false}
      onLayout={e => { viewport.current.height = e.nativeEvent.layout.height; checkVisibility(); }}
      onScroll={e => { viewport.current.top = e.nativeEvent.contentOffset.y; checkVisibility(); }} scrollEventThrottle={120}
      refreshControl={<RefreshControl {...pull} />} contentContainerStyle={{ paddingTop: 8, paddingBottom: 16, gap: 8 }}>
      <View style={s.heroSection}>
        <LockedSection locked={isGuest} message="로그인하면 내 조건에 맞는 혜택 수를 알려드려요">
          <Tappable accessibilityRole="button" accessibilityLabel="맞춤 혜택 확인" onPress={openRecommendation} style={s.hero}>
            <View style={{ flex: 1, gap: 8 }}>
              {largest ? <View style={{ gap: 4 }}><View><Text style={s.heroLabel}>지원금 최대</Text><Text style={s.heroAmount}>{largest}</Text></View><Text style={s.heroBody}>놓치지 말고{"\n"}간편하게 신청해보세요 !</Text></View>
                : <View style={{ gap: 4 }}><View><Text style={s.heroLabel}>나에게 맞는 혜택 후보</Text><Text lineBreakStrategyIOS="hangul-word" style={s.heroAmount}>{heroCount}</Text></View><Text style={s.heroBody}>조건과 준비 서류를{"\n"}함께 확인해보세요!</Text></View>}
              {largest ? <View style={s.heroNoteRow}><FigmaIcon name="info" size={12} color={fig.color.secondary32} /><Text style={s.heroNote}>실제 수령 금액은 달라질 수 있어요</Text></View> : null}
            </View>
            <Image source={figmaAssets.gift} style={{ width: 124, height: 124 }} resizeMode="contain" />
          </Tappable>
        </LockedSection>
      </View>
      <View style={s.section}><SectionTitle title="마감 임박 혜택" subtitle={`${IMMINENT_DAYS}일 안에 마감하는 혜택이에요`} onPress={() => router.navigate({ pathname: "/explore", params: { status: "open", sort: "deadline", category: ALL_TAB } })} />
        {imminent.length ? <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ paddingHorizontal: 16, gap: 16 }}>
          {imminent.map(p => { const art = categoryStyleOf(p); return <Tappable key={p.id} onPress={() => { noteDetailEntry("home", p.id); router.push(`/programs/${p.id}`); }} accessibilityRole="button" accessibilityLabel={`${displayTitle(p)} 상세 보기`} style={[s.deadlineCard, { width: tileWidth }]}>
            <View style={[s.art, { height: fig.component.tile.height * tileScale, backgroundColor: art.tile }]}><Image source={art.image} style={{ width: fig.component.tile.image * tileScale, height: fig.component.tile.image * tileScale }} resizeMode="contain" accessibilityIgnoresInvertColors /><DeadlineBadge program={p} style={s.deadline} /></View>
            <View style={{ gap: 8 }}><Text style={s.category}>{fieldLabelOf(p, programTypeLabel(p.program_type))}</Text><View style={{ gap: 4 }}><Text numberOfLines={1} style={s.smallTitle}>{displayTitle(p)}</Text><Text numberOfLines={2} style={ui.muted}>{summaryLine(p) || "신청 조건을 확인해보세요"}</Text></View></View>
          </Tappable>; })}
        </ScrollView> : deadlines.isLoading ? <HomeTileRowSkeleton width={tileWidth} scale={tileScale} /> : <EmptyState title={deadlines.isError ? "혜택을 불러오지 못했어요" : `${IMMINENT_DAYS}일 안에 마감하는 혜택이 없어요`} action={deadlines.isError ? "다시 시도" : "마감순 전체 보기"} onAction={() => { if (deadlines.isError) void deadlines.refetch(); else router.navigate({ pathname: "/explore", params: { status: "open", sort: "deadline", category: ALL_TAB } }); }} />}
      </View>
      {/* 34065:6235: one banner carousel with its page dots 34065:6259; a swipe moves one slide however hard (disableIntervalMomentum) */}
      <View style={s.banners} onLayout={e => {
        const { y, height } = e.nativeEvent.layout;
        Object.assign(viewport.current, { bannerTop: y, bannerHeight: height });
        checkVisibility();
      }}>
        <ScrollView key={carousel} horizontal pagingEnabled={false} snapToInterval={slideWidth + 12} disableIntervalMomentum decelerationRate="fast" showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: 12 }} onScroll={e => setSlide(Math.max(0, Math.round(e.nativeEvent.contentOffset.x / (slideWidth + 12))))} scrollEventThrottle={64}>
          {slides.map(slide => <Tappable key={slide.key} accessibilityRole="button" accessibilityLabel={slide.label} onPress={slide.onPress} style={[s.banner, { width: slideWidth }]}>
            <View style={s.bannerText}><View style={s.bannerBadge}><Text style={s.badgeText}>{slide.badge}</Text></View><Text style={s.bannerTitle} numberOfLines={2}>{slide.title}</Text><Text style={ui.muted} numberOfLines={1}>{slide.caption}</Text></View>
            <Image source={slide.image} style={{ width: 92, height: 92 }} resizeMode="contain" />
          </Tappable>)}
        </ScrollView>
        <View style={s.dots} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">{slides.map((slide, index) => <View key={slide.key} style={[s.dot, index === Math.min(activeSlide, slides.length - 1) && s.dotActive]} />)}</View>
      </View>
      <View style={s.reco}>
        {/* Shown to everyone so the layout never shifts when a restore ends; a guest's tap opens the login dialog (not a second lock) */}
        <Tappable accessibilityRole="button" accessibilityLabel="내 조건 맞춤 추천 보기" onPress={openRecommendation} style={s.recoEntry}>
          <View style={{ flex: 1, gap: 4 }}><Text style={ui.muted}>나에게 맞는 지원 정책</Text><Text accessibilityRole="header" style={ui.sectionTitle}>내 조건 맞춤 추천</Text></View>
          <View style={ui.sectionChevron}><FigmaIcon name="arrow" size={12} color={fig.color.primary} /></View>
        </Tappable>
        <CategoryTabs value={activeCategory} showCampus={school.showCampus} onChange={setCategory} line={fig.color.grayF1} />
        <View style={{ paddingHorizontal: 16, paddingTop: 12 }}>{cards.map(p => { const match = recommendationById.get(p.id); return <BenefitCard key={p.id} home program={p} eligibility={match ? cardEligibility(match, sectionEnabled) : undefined} />; })}{!cards.length && (!!user && !profile && activeCategory !== CAMPUS_TAB ? <ConditionsState state={profileStatus.state} onRetry={profileStatus.retry} onEnter={openRecommendation} /> : !cardsFailed && (cardsQuery.isLoading || categories === undefined || (showRecommended && (recommend.isLoading || topPrograms.isFetching))) ? <HomeBenefitListSkeleton /> : <EmptyState title={cardsFailed ? "혜택을 불러오지 못했어요" : "이 조건에 맞는 혜택이 아직 없어요"} description={cardsFailed ? errorCopy(cardsQuery.error) : undefined} action={cardsFailed ? "다시 시도" : "전체 혜택 보기"} onAction={() => { if (cardsFailed) void cardsQuery.refetch(); else router.push("/explore"); }} />)}</View>
        {/* 166:1156: a text button with the small arrow (166:1036) opens the full list */}
        <Tappable accessibilityRole="button" accessibilityLabel={moreLabel} onPress={browseAll} style={s.more}><Text style={s.moreText}>{moreLabel}</Text><View style={s.moreArrow}><FigmaIcon name="arrow" size={8} color={fig.color.primary} /></View></Tappable>
      </View>
    </ScrollView>
    {member.toastElement}
    {login.dialog}
    {survey.dialog}
    <ResumeApplicationDialog userId={user?.id} items={applications.data?.items} inProgress={item => IN_PROGRESS.has(item.display_status)} />
  </View>;
}

const C = fig.color, K = fig.component, T = fig.text;
const s = StyleSheet.create({
  // 166:1038 / 34065:6169; every block is 24 from the next (166:1024)
  heroSection: { paddingHorizontal: 16, paddingVertical: 8, gap: 8 },
  hero: { backgroundColor: C.input8, borderRadius: K.hero.radius, paddingTop: 16, paddingHorizontal: 16, paddingBottom: 12, minHeight: 156, flexDirection: "row", alignItems: "center", gap: 4, borderWidth: 1, borderColor: C.secondary4 }, heroLabel: { ...T.bold14, color: C.navy }, heroAmount: { ...T.bold24, color: C.navy }, heroBody: { ...T.body13, color: C.gray66 },
  heroNoteRow: { flexDirection: "row", alignItems: "center", gap: 4 }, heroNote: { ...T.caption10, color: C.gray99 },
  // 166:1046
  section: { paddingVertical: 8 },
  deadlineCard: { gap: 8, borderRadius: K.tile.radius },
  art: { borderRadius: K.tile.radius, alignItems: "center", justifyContent: "center" }, deadline: { position: "absolute", top: 8, left: 8 }, // 34065:6201
  category: { ...T.badge11, color: C.secondary }, smallTitle: { ...T.bold14, color: C.black },
  // 166:1075 / 34065:6237
  banners: { paddingHorizontal: 16, paddingVertical: 8, gap: 8 },
  dots: { flexDirection: "row", justifyContent: "center", gap: 4 }, dot: { width: 4, height: 4, borderRadius: 2, backgroundColor: C.deepGray }, dotActive: { width: 12, backgroundColor: C.primary }, // 34065:6259
  banner: { backgroundColor: C.secondary4, borderWidth: 1, borderColor: C.secondary4, borderRadius: K.banner.radius, padding: K.banner.padding, flexDirection: "row", alignItems: "center", gap: K.banner.gap, minHeight: 130 },
  bannerText: { flex: 1, gap: 4 }, bannerBadge: { alignSelf: "flex-start", borderRadius: K.badge.radius, backgroundColor: C.primary, paddingHorizontal: K.badge.paddingHorizontal, paddingVertical: K.badge.paddingVertical, boxShadow: `${fig.shadow.badge}, ${fig.shadow.badgeInner}` }, badgeText: { ...T.badge11, color: C.white }, bannerTitle: { ...T.bold16, color: C.black },
  // 166:1111 / 34065:6266
  reco: { paddingTop: 8, paddingBottom: 16 },
  recoEntry: { flexDirection: "row", alignItems: "flex-end", gap: 12, paddingHorizontal: 16, marginBottom: 4, minHeight: 50 },
  more: { flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 4, paddingHorizontal: 16, minHeight: 44 }, moreText: { ...T.medium13, color: C.secondary },
  moreArrow: { width: 12, height: 12, borderRadius: 6, backgroundColor: C.secondary4, borderWidth: 1, borderColor: C.secondary4, alignItems: "center", justifyContent: "center" }, // 166:1036
});
