import { Tabs } from "expo-router";
import { Platform } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { FigmaIcon } from "@/components/FigmaUI";
import { fig } from "@/constants/theme";

export default function TabLayout() {
  const insets = useSafeAreaInsets();
  // Tab bar 170:1027: four items 51 high (padding 5, 24px icon box with a 16px icon, 11px label),
  // 6 above and 9 below; inactive items are Gray66 at 60%. 비서 and 관심 혜택 have no tab: /agent opens
  // from the home banner carousel (lib/useAgentEntry), /manage from 마이페이지.
  // The library's tab button already has the padding 5, so another 5 on the item puts the icon 5px under the
  // frame and leaves the label on the bar's bottom edge. iOS keeps that extra 5 above its home-indicator inset.
  const bar = fig.component.tabBar;
  const item = 51, top = 6, bottom = Math.max(insets.bottom, 9);
  return <Tabs screenOptions={{ headerShown: false, tabBarActiveTintColor: fig.color.primary, tabBarInactiveTintColor: "#5D5D6299", tabBarStyle: { height: top + item + bottom, paddingTop: top, paddingBottom: bottom, backgroundColor: bar.backgroundColor, borderTopWidth: 1, borderTopColor: bar.borderTopColor, borderTopLeftRadius: bar.radius, borderTopRightRadius: bar.radius, elevation: 0, shadowOpacity: 0 }, tabBarItemStyle: Platform.OS === "ios" ? { height: item, padding: 5 } : { height: item }, tabBarLabelStyle: { fontFamily: "Pretendard", ...fig.text.body11 }, tabBarIconStyle: { width: bar.iconBox, height: bar.iconBox } }}>
    <Tabs.Screen name="index" options={{ title: "홈", tabBarIcon: ({ color }) => <FigmaIcon name="home" color={color} /> }} />
    <Tabs.Screen name="explore" options={{ title: "탐색", tabBarIcon: ({ color }) => <FigmaIcon name="search" color={color} /> }} />
    <Tabs.Screen name="agent" options={{ title: "비서", href: null }} />
    <Tabs.Screen name="manage" options={{ title: "관심 혜택", href: null }} />
    <Tabs.Screen name="vault" options={{ title: "서류 보관함", tabBarIcon: ({ color }) => <FigmaIcon name="archive" color={color} /> }} />
    <Tabs.Screen name="profile" options={{ title: "마이페이지", tabBarIcon: ({ color }) => <FigmaIcon name="user" color={color} /> }} />
  </Tabs>;
}
