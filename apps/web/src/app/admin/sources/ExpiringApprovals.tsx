"use client";

import { useEffect, useState } from "react";
import { adminApi, ExpiringApproval } from "@/lib/api";

const BASIS: Record<string, string> = {
  written_permission: "서면 허락",
  terms_explicit: "약관에서 허용",
  partner_contract: "제휴 계약",
  open_license: "공개 라이선스",
  public_facts_review: "공개 사실 검토",
};

function days(value: string, now: number): string {
  const left = Math.ceil((new Date(value).getTime() - now) / 86_400_000);
  return left > 0 ? `${left}일 남음` : "만료됨, 수집 멈춤";
}

/** Sites whose approval to be read has expired or expires within 30 days. */
export default function ExpiringApprovals() {
  const [answer, setAnswer] = useState<{ items: ExpiringApproval[]; now: number } | "error">();

  useEffect(() => {
    let live = true;
    adminApi.expiringApprovals().then(
      ({ items }) => { if (live) setAnswer({ items, now: Date.now() }); },
      () => { if (live) setAnswer("error"); },
    );
    return () => { live = false; };
  }, []);

  if (!answer) return null;
  if (answer === "error") return (
    <p role="alert" className="text-sm text-red-700">만료될 수집 승인을 불러오지 못했습니다.</p>
  );
  const { items, now } = answer;
  if (items.length === 0) return null;
  const expired = items.filter(item => new Date(item.approval_expires_at).getTime() <= now).length;
  return (
    <details className="rounded-xl border border-amber-300 bg-amber-50 p-4">
      <summary className="cursor-pointer text-sm font-semibold text-amber-900">
        수집 승인 다시 검토: 만료됨 {expired}건, 30일 안 만료 {items.length - expired}건
      </summary>
      <p className="mt-2 text-xs text-gray-700">
        승인이 만료된 사이트는 더 읽지 않습니다. 이용약관과 robots.txt를 다시 확인한 뒤 승인해 주세요. 승인은 자동으로 연장되지 않습니다.
      </p>
      <ul className="mt-3 max-h-80 divide-y divide-amber-200 overflow-y-auto">
        {items.map(item => (
          <li key={item.id} className="py-2 text-sm">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="font-semibold text-gray-900">{item.organization_name}</span>
              <span className="text-xs text-gray-700">{days(item.approval_expires_at, now)}</span>
            </div>
            <p className="break-all text-xs text-gray-600">
              {item.domain} {item.allowed_path_prefixes.join(", ")}
              {item.approval_basis && " · " + (BASIS[item.approval_basis] ?? item.approval_basis)}
            </p>
            {item.terms_url?.startsWith("https://") && (
              <a href={item.terms_url} target="_blank" rel="noreferrer"
                className="text-xs font-semibold text-teal-700 hover:underline">이용약관 열기 ↗</a>
            )}
          </li>
        ))}
      </ul>
    </details>
  );
}
