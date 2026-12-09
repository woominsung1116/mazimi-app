import { useState } from "react";
import { Platform } from "react-native";
import * as AppleAuthentication from "expo-apple-authentication";
import { useRouter } from "expo-router";
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { api } from "./api";
import { clearAccountVault } from "./vault";
import { clearResumeDismissed } from "./resumeDismissal";
import { confirmAction, notify } from "./notify";
import { BIRTH_DATE_MESSAGES } from "./birthDate";
import { useAuthStore } from "@/store/auth";

export const ACCOUNT_DELETE_FAILED = "계정 삭제를 완료하지 못했어요. 이 기기의 보관 서류와 계정은 그대로 유지됩니다. 연결을 확인하고 다시 시도해 주세요.";
export const VAULT_NOT_CLEARED = "이 기기의 보관 서류를 정리하지 못했어요. 기기 저장공간에서 직접 삭제해 주세요.";

/** The member closed the Apple sheet: deletion stopped by choice, so no error is shown. */
export const isDeletionCancelled = (e: unknown) => (e as { code?: string } | null)?.code === "ERR_REQUEST_CANCELED";

/**
 * Apple requires revoking the app's Apple grant on deletion: an Apple account signs in with
 * Apple once more for a fresh authorization code. Cancelling the Apple sheet cancels the
 * deletion (throws; see isDeletionCancelled) unless `deleteIfCancelled`. Where the sheet is
 * unavailable or fails (not iOS, no Apple ID on the device) the account is deleted without
 * a code; the server skips revocation and logs it.
 */
async function appleAuthorizationCode(deleteIfCancelled: boolean): Promise<string | undefined> {
  if (useAuthStore.getState().user?.provider !== "apple" || Platform.OS !== "ios" || !(await AppleAuthentication.isAvailableAsync())) return undefined;
  try { return (await AppleAuthentication.signInAsync({ requestedScopes: [] })).authorizationCode ?? undefined; }
  catch (e) { if (isDeletionCancelled(e) && !deleteIfCancelled) throw e; return undefined; }
}

/**
 * Deletes the account on the server first: a failure throws before anything on this device
 * changes. Then the vault (best-effort) and the session always end. False: the vault stayed.
 * `deleteIfCancelled`: closing the Apple sheet does not stop this deletion (under-14 accounts).
 */
export async function deleteAccount(userId: string, cache: QueryClient, { deleteIfCancelled = false } = {}): Promise<boolean> {
  await api.deleteAccount(await appleAuthorizationCode(deleteIfCancelled));
  let vaultCleared = true;
  try { await clearAccountVault(userId); } catch { vaultCleared = false; }
  await useAuthStore.getState().logout(); cache.clear();
  await clearResumeDismissed();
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
      // 만 14세 미만 계정은 Apple 창을 닫아도 삭제한다(정보 삭제 의무가 우선)
      void deleteAccount(user.id, cache, { deleteIfCancelled: true }).then(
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
