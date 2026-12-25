import React from "react";
import { EmptyState } from "./FigmaUI";
import type { ProfileState } from "@/lib/useBenefitProfile";

/** What a member's list shows without saved conditions to work with: reading them, a failed read (retry), or none yet (invite). */
export default function ConditionsState({ state, onRetry, onEnter }: { state: ProfileState; onRetry: () => void; onEnter: () => void }) {
  if (state === "loading") return <EmptyState loading title="저장된 조건을 불러오고 있어요" />;
  if (state === "error") return <EmptyState title="저장된 정보를 불러오지 못했어요" action="다시 시도" onAction={onRetry} />;
  return <EmptyState title="맞춤 혜택을 찾아볼까요?" description="지역과 나이를 입력하면 받을 수 있는 혜택을 찾아드려요." action="내 조건 입력" onAction={onEnter} />;
}
