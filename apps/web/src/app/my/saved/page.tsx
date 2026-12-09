"use client";

import { useEffect, useState } from "react";
import Link from "next/link";
import { api, type SavedProgram, displayTitle, formatBenefit } from "@/lib/api";
import { programTypeLabel } from "@/lib/displayLabels";
import DeadlineBadge from "@/components/DeadlineBadge";
import { effectiveDeadline } from "@/lib/deadline";
import BookmarkButton from "@/components/BookmarkButton";
import { safeHttpsUrl } from "@/lib/safeUrl";

export default function SavedPage() {
  const [saved, setSaved] = useState<SavedProgram[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);

  useEffect(() => {
    api
      .getSaved()
      .then((res) => setSaved(res.items))
      .catch(() => setError(true))
      .finally(() => setLoading(false));
  }, []);

  return (
    <main className="max-w-md mx-auto px-4 py-6">
      {/* Header */}
      <div className="flex items-center gap-3 mb-6">
        <Link href="/dashboard" className="text-gray-500 hover:text-gray-700">
          <svg className="h-5 w-5" fill="none" stroke="currentColor" viewBox="0 0 24 24">
            <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M15 19l-7-7 7-7" />
          </svg>
        </Link>
        <h1 className="text-xl font-bold text-gray-900">저장한 항목</h1>
      </div>

      {loading && (
        <div className="animate-pulse space-y-3">
          {[1, 2, 3].map((i) => (
            <div key={i} className="h-20 bg-gray-200 rounded-xl" />
          ))}
        </div>
      )}

      {error && (
        <p className="text-center text-gray-500 py-12">데이터를 불러오지 못했습니다.</p>
      )}

      {!loading && !error && saved.length === 0 && (
        <div className="text-center py-16 space-y-3">
          <p className="text-gray-500">저장한 항목이 없습니다.</p>
          <Link
            href="/programs"
            className="inline-flex items-center gap-1 text-sm text-teal-600 hover:text-teal-700"
          >
            프로그램 둘러보기
            <svg className="h-4 w-4" fill="none" stroke="currentColor" viewBox="0 0 24 24">
              <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M9 5l7 7-7 7" />
            </svg>
          </Link>
        </div>
      )}

      {!loading && !error && saved.length > 0 && (
        <div className="space-y-3">
          {saved.map((program) => {
            const deadline = effectiveDeadline(program);
            // No longer provided (금융 콘텐츠 운영 E안): its approved official page instead of the detail.
            const official = program.withheld && program.external_info ? program.external_info : null;
            const officialUrl = official ? safeHttpsUrl(official.url) : null;
            const body = (
              <>
                <div className="flex items-center gap-2 mb-1">
                  <span className="text-xs text-gray-500 bg-gray-50 px-2 py-0.5 rounded font-medium">
                    {programTypeLabel(program.program_type)}
                  </span>
                  {program.available === false ? (
                    <span className="inline-flex items-center rounded-full bg-gray-100 px-2.5 py-0.5 text-xs font-medium text-gray-500">
                      마감·종료
                    </span>
                  ) : (
                    deadline && <DeadlineBadge deadline={deadline} />
                  )}
                </div>
                <p className="font-semibold text-gray-900 truncate">{displayTitle(program)}</p>
                {official ? null : <p className="text-sm text-gray-500 mt-0.5">{program.provider_name || program.company_name}</p>}
                <p className="text-sm font-medium text-teal-600 mt-1">
                  {official
                    ? `더 이상 제공하지 않는 상품이에요. ${official.institution} ‘${official.button_label}’에서 확인해 주세요.`
                    : program.available === false
                    ? "마감되었거나 종료된 혜택이에요. 저장 목록에는 남겨 둘게요."
                    : formatBenefit(program)}
                </p>
              </>
            );
            return (
              <div
                key={program.id}
                className={`rounded-xl bg-white border border-gray-100 px-4 py-4 shadow-sm ${program.available === false ? "opacity-75" : ""}`}
              >
                <div className="flex items-start justify-between gap-3">
                  {/* A closed or retired programme has no detail page: no link to a 404. */}
                  {officialUrl ? (
                    <a href={officialUrl} target="_blank" rel="noopener noreferrer" className="flex-1 min-w-0">
                      {body}
                    </a>
                  ) : program.available === false ? (
                    <div className="flex-1 min-w-0">{body}</div>
                  ) : (
                    <Link href={`/programs/${program.id}`} className="flex-1 min-w-0">
                      {body}
                    </Link>
                  )}
                  <BookmarkButton programId={program.id} initialBookmarked={true} />
                </div>
              </div>
            );
          })}
        </div>
      )}
    </main>
  );
}
