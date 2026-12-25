import { useState } from "react";
import { Pressable, ScrollView, View } from "react-native";
import TextInput from "@/components/TextInput";
import { notify } from "@/lib/notify";
import { useRouter } from "expo-router";
import { useQueryClient } from "@tanstack/react-query";
import Text from "@/components/Text";
import { ScreenHeader, ui } from "@/components/FigmaUI";
import { fig } from "@/constants/theme";
import { ACCOUNT_DELETE_FAILED, VAULT_NOT_CLEARED, deleteAccount, isDeletionCancelled } from "@/lib/accountDeletion";
import { useAuthStore } from "@/store/auth";
import NonMemberState from "@/components/NonMemberState";

export default function AccountScreen() {
  const { user } = useAuthStore();
  const router = useRouter();
  const cache = useQueryClient();
  const [confirmation, setConfirmation] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const remove = async () => {
    if (!user || confirmation !== "탈퇴" || busy) return;
    setBusy(true); setError("");
    let vaultCleared;
    try { vaultCleared = await deleteAccount(user.id, cache); }
    catch (e) { if (!isDeletionCancelled(e)) setError(ACCOUNT_DELETE_FAILED); setBusy(false); return; }
    setBusy(false);
    if (!vaultCleared) notify("계정은 삭제됐어요", VAULT_NOT_CLEARED);
    router.replace("/login");
  };
  // No frame: the 계정 관리 family (172:710) by role, 회원 탈퇴 in its Danger colour.
  const ready = confirmation === "탈퇴" && !busy;
  return <View style={ui.screen}><ScreenHeader title="회원 탈퇴" left /><ScrollView contentContainerStyle={ui.accountContent}>
    <Text style={ui.pageTitle}>마지미 계정을 삭제할까요?</Text>
    <Text style={ui.pageDescription}>프로필, 관심 혜택, 신청 기록과 이 기기의 보관 서류를 삭제해요. 삭제된 기록은 복구할 수 없어요. 외부 기관에 접수한 신청은 취소되지 않아요.</Text>
    <Text style={ui.pageDescription}>다른 기기나 외부 앱에 따로 보관한 서류는 해당 기기에서 삭제해 주세요. 복구용 백업은 기본 7일 보관 후 정기 정리돼요.</Text>
    {user ? <><Text style={ui.fieldLabel}>계속하려면 아래에 ‘탈퇴’를 입력해 주세요.</Text>
      <TextInput accessibilityLabel="탈퇴 확인" value={confirmation} onChangeText={setConfirmation} editable={!busy} autoCorrect={false} placeholder="탈퇴" placeholderTextColor={fig.color.slate} style={{ minHeight: 46, borderRadius: 14, backgroundColor: fig.color.mintFill, paddingHorizontal: 14, paddingVertical: 13, fontFamily: "Pretendard", ...fig.text.body13, color: fig.color.ink }} />
      {!!error && <Text accessibilityRole="alert" style={{ ...fig.text.body13, color: fig.color.danger }}>{error}</Text>}
      <Pressable accessibilityRole="button" accessibilityState={{ disabled: !ready, busy }} disabled={!ready} onPress={() => void remove()} style={[ui.primaryAction, { backgroundColor: ready ? fig.color.danger : fig.color.grayE1, borderColor: ready ? fig.color.danger : fig.color.grayE1 }]}><Text style={ui.primaryActionText}>{busy ? "삭제 중…" : "계정과 내 기록 삭제"}</Text></Pressable>
    </> : <NonMemberState title="로그인 후 계정을 삭제할 수 있어요" />}
  </ScrollView></View>;
}
