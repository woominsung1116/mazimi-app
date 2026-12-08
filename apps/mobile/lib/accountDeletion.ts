import { useState } from "react";
import { useRouter } from "expo-router";
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { api } from "./api";
import { clearAccountVault } from "./vault";
import { confirmAction, notify } from "./notify";
import { BIRTH_DATE_MESSAGES } from "./birthDate";
import { useAuthStore } from "@/store/auth";

export const ACCOUNT_DELETE_FAILED = "계정 삭제를 완료하지 못했어요. 이 기기의 보관 서류와 계정은 그대로 유지됩니다. 연결을 확인하고 다시 시도해 주세요.";
export const VAULT_NOT_CLEARED = "이 기기의 보관 서류를 정리하지 못했어요. 기기 저장공간에서 직접 삭제해 주세요.";

/**
 * Deletes the account on the server first: a failure throws before anything on this device
 * changes. Then the vault (best-effort) and the session always end. False: the vault stayed.
 */
export async function deleteAccount(userId: string, cache: QueryClient): Promise<boolean> {
  await api.deleteAccount();
  let vaultCleared = true;
  try { await clearAccountVault(userId); } catch { vaultCleared = false; }
  await useAuthStore.getState().logout(); cache.clear();
  return vaultCleared;
}

/**
 * 만 14세 미만으로 확인된 회원(약관 제4조, 방침 제11조): 생년월일이 맞는지 한 번 묻고, 계정과 정보를
 * 삭제해 로그아웃한 뒤 로그인 화면에서 이유를 알린다. 서버는 이 생년월일을 받지 않으므로 앱이 탈퇴 API를 부른다.
 */
export function useUnderAgeDeletion() {
  const router = useRouter();
  const cache = useQueryClient();
  const user = useAuthStore(s => s.user);
  const [busy, setBusy] = useState(false);
  const offer = () => {
    if (!user || busy) return;
    confirmAction(BIRTH_DATE_MESSAGES.too_young, "생년월일이 맞으면 계정과 저장된 정보를 삭제하고 로그아웃해요.", "계정 삭제", () => {
      setBusy(true);
      void deleteAccount(user.id, cache).then(
        vaultCleared => {
          router.replace("/login");
          notify("계정과 정보를 삭제했어요", vaultCleared ? BIRTH_DATE_MESSAGES.too_young : `${BIRTH_DATE_MESSAGES.too_young}\n${VAULT_NOT_CLEARED}`);
        },
        () => notify(ACCOUNT_DELETE_FAILED),
      ).finally(() => setBusy(false));
    }, { destructive: true });
  };
  return { offer, busy };
}
