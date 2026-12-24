import React, { useRef, useState } from "react";
import { ActivityIndicator, Image, Keyboard, Platform, Pressable, ScrollView, StyleSheet, useWindowDimensions, View, type ImageSourcePropType, type StyleProp, type TextStyle, type ViewStyle } from "react-native";
import Modal from "./Modal";
import MetaLine from "./MetaLine";
import TextInput from "@/components/TextInput";
import { usePathname, useRouter } from "expo-router";
import { noteDetailEntry, sourceOfPath } from "@/lib/analytics";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Text from "./Text";
import Tappable from "./Tappable";
import WebTitle from "./WebTitle";
import { LinearGradient } from "expo-linear-gradient";
import { colors, fig } from "@/constants/theme";
import { useQuery } from "@tanstack/react-query";
import { api, displayTitle, programTypeLabel, summaryLine, type ApiProgram } from "@/lib/api";
import { useAuthStore } from "@/store/auth";
import { notify } from "@/lib/notify";
import { openOfficialInfo, type ExternalInfo } from "@/lib/externalInfo";
import { DEADLINE_TONE_COLORS, deadlineLabel, deadlineTone } from "@/lib/deadline";
import { UNCHECKED_ELIGIBILITY, type CardEligibility } from "@/lib/verifiedSections";
import { categoryStyleOf, type CategoryStyle } from "@/constants/categoryStyle";
import { ALL_TAB, CAMPUS_TAB, FIELD_TABS, PROVIDER_TABS, fieldLabelOf, fieldTab, providerTab, type CategoryTab } from "@/constants/fields";

export { deadlineLabel };

export const figmaAssets = {
  logo: require("../assets/figma/logo.png"),
  gift: require("../assets/figma/gift.png"),
  scholarship: require("../assets/figma/scholarship.png"),
  benefit: require("../assets/figma/benefit.png"),
  books: require("../assets/figma/student-enrolled.png"),
  searchEmpty: require("../assets/figma/search-empty.png"),
  home: require("../assets/figma/icon-home.png"),
  search: require("../assets/figma/icon-search.png"),
  bookmark: require("../assets/figma/icon-bookmark.png"),
  archive: require("../assets/figma/icon-archive.png"),
  user: require("../assets/figma/icon-user.png"),
  bell: require("../assets/figma/icon-bell.png"),
  arrow: require("../assets/figma/icon-arrow.png"),
  back: require("../assets/figma/icon-back.png"),
  checkCircle: require("../assets/figma/icon-check-circle.png"),
  minusCircle: require("../assets/figma/icon-minus-circle.png"),
  info: require("../assets/figma/icon-info.png"),
  close: require("../assets/figma/icon-close.png"),
  kakao: require("../assets/figma/icon-kakao.png"),
  searchMono: require("../assets/figma/icon-search-mono.png"),
  xCircle: require("../assets/figma/icon-x-circle.png"),
  check: require("../assets/figma/icon-check.png"),
  link: require("../assets/figma/icon-link.png"),
  minus: require("../assets/figma/icon-minus.png"),
  pin: require("../assets/figma/icon-pin.png"),
  repeat: require("../assets/figma/icon-repeat.png"),
  document: require("../assets/figma/icon-document.png"),
  eyeOff: require("../assets/figma/icon-eye-off.png"),
  bookmarkMono: require("../assets/figma/icon-bookmark-mono.png"),
  setting: require("../assets/figma/icon-setting.png"),
  welcome: require("../assets/figma/welcome.png"),
} as const;

const C = fig.color;

/** Card icon box 34065:2933: the category glyph tinted with its accent on its tile (user decision 2026-10-31). */
export function CategoryIcon({ style }: { style: CategoryStyle }) {
  return <View style={[ui.providerIcon, { backgroundColor: style.tile, borderColor: style.tile }]}><Image source={style.glyph} style={{ width: K.cardIcon.icon, height: K.cardIcon.icon, tintColor: style.accent }} resizeMode="contain" /></View>;
}

/** `rotate`: degrees, as the Figma instance is turned (the down chevron is the right one at 90). */
export function FigmaIcon({ name, size = 16, color = colors.textSecondary, rotate }: { name: keyof typeof figmaAssets; size?: number; color?: string; rotate?: number }) {
  return <Image source={figmaAssets[name]} style={[{ width: size, height: size, tintColor: color }, rotate ? { transform: [{ rotate: `${rotate}deg` }] } : null]} resizeMode="contain" />;
}

/**
 * Figma headers: logo 34065:6393 (no title), title 34065:3106 (a tab screen's name) and
 * back 34065:14632 (back arrow, centred title; 24px arrow as on 06 알림 166:1439). `tabs`: CategoryTabs follow and draw the line.
 * `left`: 계정 관리 172:710 and the 대학 인증 screens, a back chevron and a left-aligned 17px title over the mint line.
 */
export function ScreenHeader({ title, back = false, action, tabs = false, left = false, onBack }: { title?: string; back?: boolean; action?: React.ReactNode; tabs?: boolean; left?: boolean; /** In place of the history's back (a hidden tab returns to the tab it came from). */ onBack?: () => void }) {
  const router = useRouter();
  const insets = useSafeAreaInsets();
  const goBack = onBack ?? (() => router.canGoBack() ? router.back() : router.replace("/(tabs)"));
  if (left) return <View style={{ backgroundColor: C.white, paddingTop: insets.top }}>
    <WebTitle title={title} />
    <View style={[ui.header, ui.headerLeft]}>
      <Tappable accessibilityRole="button" accessibilityLabel="뒤로 가기" hitSlop={{ top: 10, bottom: 10, left: 14, right: 14 }} onPress={goBack} style={ui.headerChevron}><FigmaIcon name="arrow" size={16} color={C.deepGreen} rotate={180} /></Tappable>
      <Text style={ui.headerTitleLeft} numberOfLines={1}>{title}</Text>
      {action && <View style={{ marginLeft: "auto", marginRight: -12 }}>{action}</View>}
    </View>
  </View>;
  const line = tabs ? null : back ? fig.component.headerLine.back : fig.component.headerLine.logo;
  return <View style={{ backgroundColor: C.white, paddingTop: insets.top }}>
    {title && <WebTitle title={title} />}
    <View style={[ui.header, line ? { borderBottomWidth: 1, borderBottomColor: line } : null]}>
      {back && <Tappable accessibilityRole="button" accessibilityLabel="뒤로 가기" onPress={goBack} style={[ui.iconButton, { marginLeft: -12, marginRight: 4 }]}><FigmaIcon name="back" size={24} color={C.secondary} /></Tappable>}
      {title ? <Text style={[ui.headerTitle, back && { position: "absolute", left: 60, right: 60, textAlign: "center" }]}>{title}</Text> : <Image source={figmaAssets.logo} style={{ width: 68, height: 20 }} accessibilityLabel="마지미" />}
      <View style={{ marginLeft: "auto", marginRight: -12 }}>{action ?? (!back && <NotificationBell />)}</View>
    </View>
  </View>;
}

// 읽지 않은 알림이 있으면 종에 점을 표시한다
export function NotificationBell() {
  const router = useRouter();
  const user = useAuthStore(s => s.user);
  const unread = useQuery({ queryKey: ["alerts-unread", user?.id], queryFn: async () => ({ unread: (await api.getAlerts({ limit: 1 })).unread ?? 0 }), enabled: !!user });
  const count = user ? unread.data?.unread ?? 0 : 0;
  return <Tappable onPress={() => router.push("/notifications")} accessibilityRole="button" accessibilityLabel={count ? `알림, 새 알림 ${count}개` : "알림"} style={ui.iconButton}>
    <View style={{ width: 20, height: 20 }}>
      <FigmaIcon name="bell" size={20} color="#C9CCCECC" />
      {count > 0 && <View style={ui.bellDot} />}
    </View>
  </Tappable>;
}

// Subset of mazimi_core::PROGRAM_TYPES with the same labels; a core test
// asserts every entry is a canonical type. The tabs no longer filter by
// program_type (see CategoryTabs); deep links that still carry one of these
// values are mapped by constants/fields.tabFromLegacy.
export const benefitCategories = [
  { label: "전체", value: "" }, { label: "정책", value: "policy" },
  { label: "장학금", value: "scholarship" }, { label: "주거", value: "housing" },
  { label: "생활", value: "benefit" }, { label: "기업혜택", value: "corporate_benefit" },
  { label: "복지", value: "welfare" },
  { label: "금융", value: "financial_product" }, { label: "취업", value: "employment" },
];

/**
 * F5.1 order: 전체 · 정책 장학금 기업혜택 (provider) | 주거 생활 교육 복지 금융 취업 (field).
 * Every tab is the Figma tab 34065:3116; the two axes are split by the Figma row divider 34065:4533.
 */
export function CategoryTabs({ value, onChange, showCampus = false, line = fig.component.tabs.lineColor }: { value: CategoryTab; onChange: (value: CategoryTab) => void; showCampus?: boolean; line?: string }) {
  const providers = [...PROVIDER_TABS.map(tab => ({ label: tab.label, value: providerTab(tab.value) })), ...(showCampus ? [{ label: "대학", value: CAMPUS_TAB }] : [])];
  const fields = FIELD_TABS.map(tab => ({ label: tab.label, value: fieldTab(tab.value) }));
  const tab = (item: { label: string; value: string }, label: string) => {
    const selected = value === item.value;
    return <Tappable key={item.value || "all"} onPress={() => onChange(item.value)} accessibilityRole="tab" accessibilityLabel={label} accessibilityState={{ selected }} style={[ui.tab, selected && ui.tabSelected]}>
      <Text style={[ui.tabText, selected && ui.tabTextSelected]}>{item.label}</Text>
    </Tappable>;
  };
  return <View style={[ui.tabs, { borderBottomColor: line }]}><ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ paddingHorizontal: 16, alignItems: "center" }}>
    {tab({ label: "전체", value: ALL_TAB }, "전체")}
    {providers.map(item => tab(item, `${item.label}, 제공 주체`))}
    <View style={ui.tabDivider} accessibilityElementsHidden importantForAccessibility="no" />
    {fields.map(item => tab(item, `${item.label}, 분야`))}
  </ScrollView></View>;
}

export type BenefitCardProgram = Pick<ApiProgram, "id" | "title" | "program_type"> & Partial<Pick<ApiProgram, "title_display" | "summary" | "provider_name" | "company_name" | "deadline_at" | "application_end_at" | "benefit_valid_until" | "effective_deadline" | "deadline_date" | "program_status" | "summary_display" | "provider_category" | "provider_categories" | "field_category" | "field_label" | "corporate_category">> & {
  /** Saved list only: false once the programme left the catalogue (its detail page is gone). */
  available?: boolean;
  /** Saved list only: no longer provided at all; the card opens this official page instead (금융 콘텐츠 운영 E안). */
  withheld?: boolean;
  external_info?: ExternalInfo;
};

/**
 * `eligibility`: the 자격 상태 line (lib/verifiedSections), tone "verified" only while the 조건 확인됨 section is on.
 * The body is the programme's own summary (34065:2930); without one the card is title and meta only.
 */
export function BenefitCard({ program, saved, onSave, eligibility, home = false }: { program: BenefitCardProgram; saved?: boolean; onSave?: () => void; eligibility?: CardEligibility; home?: boolean }) {
  const router = useRouter(); const pathname = usePathname();
  const gone = program.available === false;
  // A saved row no longer provided (금융 콘텐츠 운영 E안): the same closed card, opening the approved official page.
  const official = gone && program.withheld ? program.external_info : undefined;
  const { tone: status, label } = eligibility ?? UNCHECKED_ELIGIBILITY;
  const urgent = deadlineTone(program) === "urgent";
  const category = categoryStyleOf(program);
  // 폭 390 미만에서는 자격·서류 상태 아이콘을 빼야 배지가 칸 안에 들어감
  const statusIcons = useWindowDimensions().width >= 390;
  const summary = official ? `더 이상 제공하지 않는 상품이에요. ${official.institution} ‘${official.button_label}’에서 확인해 주세요.` : gone ? "마감되었거나 종료된 혜택이에요." : summaryLine(program);
  const provider = program.provider_name ?? program.company_name;
  const open = () => { if (official) void openOfficialInfo(official.url, "saved").then(opened => { if (!opened) notify("공식 페이지를 열지 못했어요."); }); else if (!gone) { noteDetailEntry(sourceOfPath(pathname), program.id); router.push(`/programs/${program.id}`); } };
  // 34059:2829: only 조건 확인됨 gets the highlighted card.
  return <Tappable onPress={open} accessibilityRole={official ? "link" : "button"} accessibilityLabel={official ? `${displayTitle(program)}, 더 이상 제공하지 않는 상품, ${official.button_label} 열기` : gone ? `${displayTitle(program)}, 마감·종료된 혜택` : `${displayTitle(program)} 상세 보기`} accessibilityState={{ disabled: gone && !official }} style={[ui.benefitCard, home && { borderRadius: fig.component.card.radiusHome }, status === "verified" && !gone && ui.benefitCardVerified, gone && { opacity: 0.72 }]}>
    <View style={ui.cardTop}>
      <View style={ui.row}>
        <CategoryIcon style={category} />
        <View style={{ flex: 1, gap: 2 }}>
          <View style={ui.cardTitleRow}><Text style={[ui.cardTitle, { flex: 1 }]} numberOfLines={2}>{displayTitle(program)}</Text><View style={[ui.typeBadge, { backgroundColor: category.tile }]}><Text style={[ui.typeBadgeText, { color: category.accent }]}>{fieldLabelOf(program, programTypeLabel(program.program_type))}</Text></View></View>
          <MetaLine provider={provider} date={deadlineLabel(program)} separator="・" style={ui.muted} separatorStyle={ui.metaDot} dateStyle={urgent && { color: DEADLINE_TONE_COLORS.urgent.text }} />
        </View>
        {onSave && <Tappable hitSlop={12} accessibilityRole="button" accessibilityLabel={saved ? "관심 혜택 해제" : "관심 혜택 저장"} style={ui.cardSave} onPress={e => { e.stopPropagation(); onSave(); }}><FigmaIcon name={saved ? "close" : "bookmarkMono"} size={16} color={C.grayC8} /></Tappable>}
      </View>
      {summary ? <Text style={ui.cardSummary} numberOfLines={2}>{summary}</Text> : null}
    </View>
    {!gone && <View style={ui.cardFooter}>
      {/* "met" is no verified eligibility: neutral colours, never a success state. Only "verified" (조건 확인됨) is. */}
      <View style={[ui.cardFooterCell, { paddingLeft: 0 }]}><View style={ui.statusGroup}><View style={ui.statusCaption}>{statusIcons && <FigmaIcon name={status === "open" ? "minusCircle" : "checkCircle"} size={16} color={status === "verified" ? C.primary : status === "met" ? C.grayE8 : C.grayE1} />}<Text style={ui.statusLabel}>자격 상태</Text></View><View style={[ui.statusBadge, status === "verified" && ui.statusPass]}><Text style={[ui.statusText, status === "met" && { color: C.gray66 }, status === "verified" && { color: C.primary }]}>{label}</Text></View></View></View>
      {/* 서류 상태 34065:6314: no document status reaches the card, so it says where to check, never 구비/미구비 */}
      <FadeDivider /><View style={ui.cardFooterCell}><View style={ui.statusGroup}><View style={ui.statusCaption}>{statusIcons && <FigmaIcon name="minusCircle" size={16} color={C.grayE1} />}<Text style={ui.statusLabel}>서류 상태</Text></View><View style={ui.statusBadge}><Text style={ui.statusText}>공고 확인</Text></View></View></View>
    </View>}
  </Tappable>;
}

/** The .fig search bar (34061:3131): rounded field, clear button, Primary search button. Used by 탐색 and 서류 보관함. */
export function SearchBar({ value, onChange, onSubmit, placeholder, label }: { value: string; onChange: (text: string) => void; onSubmit: () => void; placeholder: string; label: string }) {
  return <View style={searchStyles.bar}>
    <TextInput autoFocus style={searchStyles.input} value={value} onChangeText={onChange} placeholder={placeholder} placeholderTextColor={C.deepGray} accessibilityLabel={label} returnKeyType="search" onSubmitEditing={onSubmit} />
    {value !== "" && <Tappable accessibilityLabel="검색어 지우기" accessibilityRole="button" onPress={() => onChange("")} hitSlop={6} style={searchStyles.clear}><FigmaIcon name="xCircle" size={16} color={C.grayC8} /></Tappable>}
    <Tappable accessibilityRole="button" accessibilityLabel="검색" hitSlop={6} onPress={onSubmit} style={searchStyles.button}><FigmaIcon name="searchMono" size={16} color={C.white} /></Tappable>
  </View>;
}
const searchStyles = StyleSheet.create({
  bar: { marginHorizontal: 16, marginTop: 12, paddingVertical: 8, paddingLeft: 20, paddingRight: 8, borderRadius: 30, borderWidth: 1, borderColor: C.secondary4, backgroundColor: C.white, minHeight: 48, flexDirection: "row", alignItems: "center", gap: 8 },
  input: { flex: 1, fontFamily: "Pretendard", ...fig.text.body13, color: C.black, height: 32 },
  clear: { width: 32, height: 32, alignItems: "center", justifyContent: "center" },
  button: { width: 32, height: 32, borderRadius: 16, backgroundColor: C.primary, alignItems: "center", justifyContent: "center", boxShadow: "0px 12px 12px 0px #34BB841F" },
});

/** Empty state 166:1439 (06 알림 0건): 32px icon at 80%, 16/24 title, 13/20 Gray66 line, white outline button. */
export function EmptyState({ title, description, action, onAction, loading = false, icon = "searchMono" }: { title: string; description?: string; action?: string; onAction?: () => void; loading?: boolean; icon?: keyof typeof figmaAssets }) {
  return <View style={ui.empty}>{loading ? <ActivityIndicator color={colors.primary} /> : <View style={{ opacity: 0.8 }}><FigmaIcon name={icon} size={32} color={C.deepGray} /></View>}<Text style={ui.emptyTitle}>{title}</Text>{description && <Text style={ui.emptyDescription}>{description}</Text>}{action && onAction && <Tappable accessibilityRole="button" onPress={onAction} style={ui.emptyButton}><Text style={ui.emptyButtonText}>{action}</Text></Tappable>}</View>;
}

export type MenuOption = { label: string; value: string; description?: string };

export function Dropdown({ options, value, onSelect, children, accessibilityLabel, accessibilityValue, style }: { options: MenuOption[]; value: string; onSelect: (value: string) => void; children: React.ReactNode; accessibilityLabel: string; /** What is chosen, read after the name (the label hides the button text). */ accessibilityValue?: { text: string }; style?: StyleProp<ViewStyle> }) {
  const anchor = useRef<View>(null);
  const picked = useRef<string | null>(null);
  const [menu, setMenu] = useState<{ x: number; top: number; bottom: number; width: number } | null>(null);
  const screen = useWindowDimensions();
  // iOS는 모달이 닫히는 중에 띄운 Alert를 버리므로 닫힌 뒤에 선택을 반영한다
  const flush = () => { const value = picked.current; picked.current = null; if (value !== null) onSelect(value); };
  const open = () => { picked.current = null; Keyboard.dismiss(); anchor.current?.measureInWindow((x, y, width, height) => setMenu({ x, top: y, bottom: y + height, width })); };
  const width = menu ? Math.min(Math.max(menu.width, 163), screen.width - 32) : 0;
  // 아래 공간이 모자라면 버튼 위로 펼친다
  const below = menu ? screen.height - menu.bottom - 24 : 0;
  const above = menu ? menu.top - 48 : 0;
  const up = below < 240 && above > below;
  const place = menu && (up ? { bottom: screen.height - menu.top + 4, maxHeight: above } : { top: menu.bottom + 4, maxHeight: below });
  return <>
    <Tappable ref={anchor} accessibilityRole="button" accessibilityLabel={accessibilityLabel} accessibilityValue={accessibilityValue} accessibilityState={{ expanded: !!menu }} onPress={open} style={style}>{children}</Tappable>
    <Modal visible={!!menu} transparent animationType="none" onRequestClose={() => setMenu(null)} onDismiss={flush} statusBarTranslucent>
      <Pressable style={StyleSheet.absoluteFill} onPress={() => setMenu(null)} accessibilityLabel="닫기" />
      {menu && <View style={[ui.menu, place, { left: Math.min(menu.x, screen.width - width - 16), width }]}>
        <ScrollView bounces={false} keyboardShouldPersistTaps="handled">{options.map(option => { const selected = option.value === value; return <Tappable key={option.value} accessibilityRole="radio" accessibilityState={{ checked: selected }} onPress={() => { picked.current = option.value; setMenu(null); if (Platform.OS !== "ios") flush(); }} style={ui.menuOption}>
          <View style={{ flex: 1 }}><Text style={selected ? ui.menuOptionSelected : ui.menuOptionText}>{option.label}</Text>{option.description && <Text style={ui.muted}>{option.description}</Text>}</View>
        </Tappable>; })}</ScrollView>
      </View>}
    </Modal>
  </>;
}

/** Section header 34065:6189: kicker, title and the round chevron 34065:6196. */
export function SectionTitle({ title, subtitle, onPress, accessibilityLabel }: { title: string; subtitle?: string; onPress?: () => void; accessibilityLabel?: string }) {
  return <View style={ui.sectionHeader}>
    <View style={{ flex: 1, gap: fig.component.section.kickerGap }}>{subtitle && <Text style={ui.muted}>{subtitle}</Text>}<Text style={ui.sectionTitle}>{title}</Text></View>
    {onPress && <Tappable accessibilityRole="button" accessibilityLabel={accessibilityLabel ?? `${title} 전체 보기`} onPress={onPress} style={ui.sectionChevronTarget}><View style={ui.sectionChevron}><FigmaIcon name="arrow" size={12} color={C.primary} /></View></Tappable>}
  </View>;
}

/** Figma toggle 34065:4967: 36x20, radius 10, 2px inset, 16px white knob; on is Charcoal (166:1407), off GrayE1. Replaces RN Switch. */
export function FigmaToggle({ value, onValueChange, disabled = false, accessibilityLabel }: { value: boolean; onValueChange: (value: boolean) => void; disabled?: boolean; accessibilityLabel: string }) {
  return <Tappable feedback="opacity" accessibilityRole="switch" accessibilityLabel={accessibilityLabel} accessibilityState={{ checked: value, disabled }} aria-checked={value} disabled={disabled} hitSlop={12} onPress={() => onValueChange(!value)} style={[ui.toggle, { backgroundColor: value ? C.charcoal : C.grayE1, alignItems: value ? "flex-end" : "flex-start" }, disabled && { opacity: 0.6 }]}>
    <View style={ui.toggleKnob} />
  </Tappable>;
}

/** Figma input 34005:2937 as a picker: 9/12 label over the 12/18 value, Secondary 32% down chevron. */
export function FigmaSelect({ label, options, value, onSelect, accessibilityLabel, placeholder = "선택 안 함" }: { label: string; options: MenuOption[]; value: string; onSelect: (value: string) => void; accessibilityLabel: string; placeholder?: string }) {
  const chosen = options.find(option => option.value === value && option.value !== "");
  // Screen readers hear the label and the current choice, as the visible field shows them.
  return <Dropdown accessibilityLabel={`${accessibilityLabel}, ${chosen?.label ?? placeholder}`} options={options} value={value} onSelect={onSelect} style={ui.select}>
    <View style={{ flex: 1, gap: 4 }}><Text style={ui.selectLabel}>{label}</Text><Text style={[ui.selectValue, !chosen && { color: C.deepGray }]}>{chosen?.label ?? placeholder}</Text></View>
    <FigmaIcon name="arrow" size={16} color={C.secondary32} rotate={90} />
  </Dropdown>;
}

/** A text link with the Figma arrow (34065:6163 / 34065:2926), in place of a "›" glyph. */
export function LinkLabel({ children, style, color = C.secondary }: { children: React.ReactNode; style?: StyleProp<TextStyle>; color?: string }) {
  return <View style={ui.linkLabel}><Text style={[ui.linkLabelText, { color }, style]}>{children}</Text><FigmaIcon name="arrow" size={12} color={color} /></View>;
}

/** A row of 계정 관리 172:721: 13px Ink label and the arrow in place of the drawn "›"; 44 high for the drawn 36. */
export function MenuRow({ label, onPress, value }: { label: string; onPress: () => void; value?: string }) {
  return <Tappable accessibilityRole="button" onPress={onPress} style={ui.menuRow}><Text style={ui.menuRowLabel}>{label}</Text>{value ? <Text style={ui.menuRowValue}>{value}</Text> : null}<FigmaIcon name="arrow" size={12} color={C.slate} /></Tappable>;
}

/** A list line with a drawn 4px dot, centred on the text's first line, in place of a "•" glyph. */
export function BulletRow({ children, style, color = C.primary }: { children: React.ReactNode; style?: StyleProp<TextStyle>; color?: string }) {
  const lineHeight = StyleSheet.flatten(style)?.lineHeight ?? fig.text.body13.lineHeight ?? 20;
  return <View style={ui.bulletRow}><View style={[ui.bulletDot, { backgroundColor: color, marginTop: (lineHeight - 4) / 2 }]} /><Text style={[{ flex: 1 }, style]}>{children}</Text></View>;
}

/** A selected option's Figma check (icon-check-mono 34060:4233), in place of a "✓" glyph. */
export function CheckMark({ color = C.primary }: { color?: string }) {
  return <FigmaIcon name="check" size={12} color={color} />;
}

/** Card footer divider 34065:6307: a 1px Secondary color line fading out at both ends. */
export function FadeDivider() {
  return <LinearGradient colors={["#23996900", "#23996952", "#23996900"]} style={{ width: 1, alignSelf: "stretch" }} accessibilityElementsHidden importantForAccessibility="no" />;
}

const K = fig.component;
const T = fig.text;
export const ui = StyleSheet.create({
  screen: { flex: 1, backgroundColor: C.white },
  content: { paddingHorizontal: 16, paddingBottom: 32 },
  // Headers 34065:6393 / 34065:3106 / 34065:14632
  header: { height: K.header.height, paddingHorizontal: K.header.paddingHorizontal, flexDirection: "row", alignItems: "center", backgroundColor: K.header.backgroundColor },
  headerTitle: { ...T.bold16, color: C.black },
  headerLeft: { backgroundColor: C.white, borderBottomWidth: 1, borderBottomColor: C.mintLine, gap: 11 }, // 172:711
  headerChevron: { width: 16, height: 24, marginHorizontal: -3, alignItems: "center", justifyContent: "center" },
  headerTitleLeft: { ...T.bold17, color: C.ink, flexShrink: 1 },
  iconButton: { minWidth: 44, minHeight: 44, alignItems: "center", justifyContent: "center" },
  bellDot: { position: "absolute", top: 0, right: 0, width: 4, height: 4, borderRadius: 2, backgroundColor: C.red }, // 34065:6407
  row: { flexDirection: "row", alignItems: "center", gap: 8 },
  muted: { ...T.body12, color: C.deepGray },
  bulletRow: { flexDirection: "row", gap: 8 }, bulletDot: { width: 4, height: 4, borderRadius: 2, flexShrink: 0 },
  linkLabel: { flexDirection: "row", alignItems: "center", gap: 4 },
  select: { minHeight: K.input.height, borderRadius: K.input.radius, backgroundColor: C.secondary4, paddingHorizontal: K.input.paddingHorizontal, paddingVertical: K.input.paddingVertical, flexDirection: "row", alignItems: "center", gap: 8 }, // 34005:2937
  selectLabel: { ...T.label9, color: C.deepGray }, selectValue: { ...T.body12, color: C.black },
  toggle: { width: 36, height: 20, borderRadius: 10, padding: 2, justifyContent: "center" }, toggleKnob: { width: 16, height: 16, borderRadius: 8, backgroundColor: C.white }, // 34065:4967
  linkLabelText: { ...T.semibold12 },
  // Section header 34065:6189
  sectionHeader: { flexDirection: "row", alignItems: "flex-end", gap: 12, paddingHorizontal: 16, marginBottom: 12 },
  sectionTitle: { ...T.bold18, color: C.black },
  sectionChevronTarget: { width: 44, height: 44, marginRight: -12, marginBottom: -8, alignItems: "center", justifyContent: "center" },
  sectionChevron: { width: K.section.chevron, height: K.section.chevron, borderRadius: 10, padding: 4, backgroundColor: C.input2, borderWidth: 1, borderColor: C.secondary4, alignItems: "center", justifyContent: "center" }, // 34065:6196
  // Category tabs 34065:3115
  tabs: { height: K.tabs.height, borderBottomWidth: 1, borderBottomColor: K.tabs.lineColor, backgroundColor: C.white92 },
  tab: { minWidth: 57, height: K.tabs.height, paddingHorizontal: K.tabs.paddingHorizontal, alignItems: "center", justifyContent: "center", borderBottomWidth: K.tabs.underline, borderBottomColor: "transparent" },
  tabSelected: { borderBottomColor: C.navy },
  tabText: { ...T.body13, color: C.deepGray },
  tabTextSelected: { ...T.semibold13, color: C.navy },
  tabDivider: { width: 1, height: 12, backgroundColor: C.secondary8, marginHorizontal: 8 }, // 34065:4533
  // Benefit card 34065:2930 (home 34065:6288 has radius 20)
  benefitCard: { borderWidth: 1, borderColor: K.card.borderColor, borderRadius: K.card.radius, paddingTop: K.card.padding, paddingHorizontal: K.card.padding, paddingBottom: K.card.paddingBottom, gap: K.card.gap, backgroundColor: C.white, boxShadow: fig.shadow.card, marginBottom: 16 },
  benefitCardVerified: { backgroundColor: C.secondary4, borderColor: C.secondary32 }, // 34059:2829
  cardTop: { gap: 12, paddingBottom: 12, borderBottomWidth: 1, borderBottomColor: C.grayF7 }, // 34065:2931
  providerIcon: { width: K.cardIcon.size, height: K.cardIcon.size, borderRadius: K.cardIcon.radius, backgroundColor: C.secondary4, borderWidth: 1, borderColor: C.secondary4, alignItems: "center", justifyContent: "center" }, // 34065:2933
  cardTitleRow: { flexDirection: "row", alignItems: "flex-start", gap: 8 },
  cardTitle: { ...T.bold16, color: C.title },
  metaDot: { color: C.grayE1 },
  typeBadge: { backgroundColor: C.navy, borderRadius: K.badge.radius, paddingHorizontal: K.badge.paddingHorizontal, paddingVertical: K.badge.paddingVertical, alignSelf: "flex-start", boxShadow: fig.shadow.badgeInner }, // 34065:2938
  typeBadgeText: { ...T.badge11, color: C.white },
  cardSummary: { ...T.body13, color: C.gray66 },
  cardFooter: { flexDirection: "row", alignItems: "center", minHeight: 44 }, // 34065:2951
  cardFooterCell: { flex: 1, paddingVertical: 4, paddingHorizontal: 12, justifyContent: "center" }, // 34065:2952
  statusGroup: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between", gap: 4 }, // 큰 글씨 설정에서는 배지가 다음 줄로
  statusCaption: { flexDirection: "row", alignItems: "center", gap: 4 },
  cardSave: { width: 20, height: 20, padding: 2, alignItems: "center", justifyContent: "center", alignSelf: "flex-start" }, // 34059:3452
  statusLabel: { ...T.semibold12, color: C.black },
  statusBadge: { backgroundColor: C.grayF7, borderRadius: K.badge.radius, paddingHorizontal: K.badge.paddingHorizontal, paddingVertical: K.badge.paddingVertical, boxShadow: fig.shadow.badgeInner }, // 34065:6345
  statusPass: { backgroundColor: C.primary2 }, // 34065:6312
  countBadge: { backgroundColor: C.grayF7, borderRadius: K.badge.radius, paddingHorizontal: K.badge.paddingHorizontal, paddingVertical: K.badge.paddingVertical },
  countText: { ...T.badge11, color: C.deepGray },
  statusText: { ...T.badge11, color: C.deepGray },
  // Empty and loading states 166:1444
  empty: { paddingTop: 40, paddingBottom: 32, paddingHorizontal: 24, alignItems: "center", gap: 8 },
  emptyTitle: { ...T.bold16, color: C.black, textAlign: "center" },
  emptyDescription: { ...T.body13, color: C.gray66, textAlign: "center" },
  emptyButton: { marginTop: 8, height: 44, paddingHorizontal: 20, borderRadius: 12, borderWidth: 1, borderColor: C.grayE8, backgroundColor: C.white, alignItems: "center", justifyContent: "center" }, // 166:1449
  emptyButtonText: { ...T.bold14, color: C.black, textAlign: "center" },
  // Buttons: secondary 34068:5423, primary 34002:3832
  outlineButton: { minHeight: 44, paddingHorizontal: 20, borderRadius: 8, borderWidth: 1, borderColor: C.secondary4, backgroundColor: C.secondary4, alignItems: "center", justifyContent: "center" },
  outlineButtonText: { ...T.bold12, color: C.gray66 },
  primaryButton: { height: K.button.height, backgroundColor: C.primary, borderRadius: K.button.radius, justifyContent: "center", alignItems: "center", paddingHorizontal: 16 },
  primaryButtonText: { ...T.bold14, color: C.white },
  // 계정 관리 172:710 and the 대학 인증 screens 172:740 / 172:759 / 172:779
  accountContent: { paddingHorizontal: 16, paddingTop: 19, paddingBottom: 18, gap: 15 },
  accountSection: { ...T.bold15, color: C.ink },
  menuRow: { minHeight: 44, flexDirection: "row", alignItems: "center", gap: 8 },
  menuRowLabel: { flex: 1, ...T.body13, color: C.ink }, menuRowValue: { ...T.body13, color: C.slate },
  mintCard: { backgroundColor: C.mintFill, borderRadius: 14, paddingHorizontal: 14, paddingVertical: 13, gap: 9 },
  mintCardRow: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8, paddingVertical: 10 },
  mintCardCaption: { ...T.body12, color: C.slate },
  pageTitle: { ...T.bold19, color: C.ink }, pageDescription: { ...T.body13, color: C.slate }, fieldLabel: { ...T.bold14, color: C.ink },
  outlineAction: { height: 46, borderRadius: 11, borderWidth: 1, borderColor: C.mintLine, backgroundColor: C.white, alignItems: "center", justifyContent: "center", paddingHorizontal: 12 },
  outlineActionText: { ...T.bold14, color: C.ink, textAlign: "center" },
  primaryAction: { height: 46, borderRadius: 11, borderWidth: 1, borderColor: C.primary, backgroundColor: C.primary, alignItems: "center", justifyContent: "center" },
  primaryActionText: { ...T.bold14, color: C.white },
  // Menu 175:1024 (정렬 기준 선택); rows stay 44 high in place of the drawn 8px gap
  menu: { position: "absolute", backgroundColor: C.white, borderRadius: 10, borderWidth: 1, borderColor: C.mintLine2, paddingHorizontal: 11, paddingVertical: 6 },
  menuOption: { minHeight: 44, flexDirection: "row", alignItems: "center", gap: 8, paddingVertical: 12 },
  menuOptionText: { ...T.body13, color: C.ink }, menuOptionSelected: { ...T.bold13, color: C.ink },
});
