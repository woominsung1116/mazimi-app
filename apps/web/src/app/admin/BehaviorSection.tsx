"use client";

import { useEffect, useState } from "react";
import { adminApi, BehaviorSummary, SuppressedCount } from "@/lib/api";

// App behaviour, from the server's daily counts and pseudonymous events.
// Counts of 1-4 arrive as "<5" and the rest rounded to a multiple of 5;
// nothing here identifies a member.

const PERIODS = [
  { label: "최근 7일", days: 7 },
  { label: "최근 28일", days: 28 },
  { label: "최근 90일", days: 90 },
];
const STEP_LABELS: Record<string, string> = {
  detail_view: "상세 조회",
  save: "저장",
  outbound_click: "공식 사이트 이동",
  self_reported_applied: "신청 완료(직접 기록)",
};
const EVENT_LABELS: Record<string, string> = {
  signup: "가입",
  app_open: "앱 열기",
  detail_view: "상세 조회",
  search: "검색",
  search_failed: "검색 결과 없음",
  save: "저장",
  unsave: "저장 해제",
  outbound_click: "공식 사이트 이동",
  apply_assistant_started: "신청 도우미 시작",
  documents_step_reached: "서류 단계",
  notification_open: "알림으로 들어옴",
  self_reported_applied: "신청 완료(직접 기록)",
  benefit_result: "수혜 결과(직접 기록)",
};

/** A KST calendar day, `days` before today. */
function kstDay(daysAgo: number): string {
  return new Date(Date.now() + 9 * 3600_000 - daysAgo * 86_400_000).toISOString().slice(0, 10);
}
const show = (n: SuppressedCount | null) => (n === null ? "—" : typeof n === "number" ? n.toLocaleString() : n);
/** A share of two counts, only when both are numbers (each rounded to 5). */
function rate(part: SuppressedCount | null, whole: SuppressedCount) {
  return typeof part === "number" && typeof whole === "number" && whole > 0 ? ` (${Math.round((part / whole) * 100)}%)` : "";
}

const card = "bg-white rounded-xl border border-gray-200 shadow-sm overflow-hidden";
const head = "flex items-center justify-between px-5 py-4 border-b border-gray-100";
const th = "text-left px-5 py-3 font-medium text-gray-500";
const td = "px-5 py-3 text-gray-900";
const control = "border border-gray-300 rounded-lg px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-teal-500";

export default function BehaviorSection() {
  const [days, setDays] = useState(28);
  const [cohort, setCohort] = useState<"signup" | "app_open">("signup");
  const [data, setData] = useState<BehaviorSummary | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    adminApi
      .getBehavior({ from: kstDay(days - 1), to: kstDay(0), cohort })
      .then((summary) => { if (current) { setData(summary); setError(null); } })
      .catch(() => { if (current) setError("이용 통계를 불러오지 못했습니다."); });
    return () => { current = false; };
  }, [days, cohort]);

  const totals = new Map<string, { member: SuppressedCount; anonymous: SuppressedCount; users: SuppressedCount }>();
  const entry = (type: string) => totals.get(type) ?? { member: 0, anonymous: 0, users: 0 };
  for (const row of data?.totals ?? []) totals.set(row.event_type, { ...entry(row.event_type), [row.audience]: row.events });
  for (const row of data?.members ?? []) totals.set(row.event_type, { ...entry(row.event_type), users: row.users });

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 className="text-lg font-bold text-gray-900">앱 이용 통계</h2>
        <div className="flex gap-3">
          <select value={days} onChange={(e) => setDays(Number(e.target.value))} className={control} aria-label="기간">
            {PERIODS.map((p) => <option key={p.days} value={p.days}>{p.label}</option>)}
          </select>
          <select value={cohort} onChange={(e) => setCohort(e.target.value as "signup" | "app_open")} className={control} aria-label="유지율 기준">
            <option value="signup">유지율: 가입일 기준</option>
            <option value="app_open">유지율: 첫 앱 열기 기준</option>
          </select>
        </div>
      </div>
      <p className="text-xs text-gray-500">
        한국 시간 기준 {data ? `${data.from} ~ ${data.to}` : ""}. 회원 집계는 매시간 갱신되며, 1~4는 &quot;&lt;5&quot;로, 나머지는 5 단위로 반올림해 표시합니다.
        신청 완료와 수혜 결과는 회원이 직접 기록한 값이며 기관 확인이 아닙니다.
      </p>
      {error && <p className="text-red-500 text-sm">{error}</p>}

      {data && (
        <div className="grid gap-4 lg:grid-cols-2">
          <div className={card}>
            <div className={head}><h3 className="text-sm font-semibold text-gray-900">전환 단계 (회원)</h3></div>
            <table className="w-full text-sm">
              <thead className="bg-gray-50 border-b border-gray-100">
                <tr><th className={th}>단계</th><th className={th}>이 단계를 한 회원</th><th className={th}>기간 내 해당 단계를 모두 한 회원</th></tr>
              </thead>
              <tbody className="divide-y divide-gray-50">
                {data.funnel.map((row) => (
                  <tr key={row.step}>
                    <td className={td}>{STEP_LABELS[row.step] ?? row.step}</td>
                    <td className={td}>{show(row.users)}</td>
                    <td className={td}>{show(row.through)}{rate(row.through, data.funnel[0].through)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>

          <div className={card}>
            <div className={head}><h3 className="text-sm font-semibold text-gray-900">유지율 (주별 코호트)</h3></div>
            <table className="w-full text-sm">
              <thead className="bg-gray-50 border-b border-gray-100">
                <tr><th className={th}>코호트 주</th><th className={th}>회원</th><th className={th}>D7 (7~13일)</th><th className={th}>D30 (30~36일)</th></tr>
              </thead>
              <tbody className="divide-y divide-gray-50">
                {data.retention.length === 0 && <tr><td className={td} colSpan={4}>기간 안에 시작한 회원이 없습니다.</td></tr>}
                {data.retention.map((row) => (
                  <tr key={row.cohort_week}>
                    <td className={td}>{row.cohort_week}</td>
                    <td className={td}>{show(row.users)}</td>
                    <td className={td}>{show(row.d7)}{rate(row.d7, row.users)}</td>
                    <td className={td}>{show(row.d30)}{rate(row.d30, row.users)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>

          <div className={card}>
            <div className={head}><h3 className="text-sm font-semibold text-gray-900">검색 결과 없음 (필터별 상위 20)</h3></div>
            <table className="w-full text-sm">
              <thead className="bg-gray-50 border-b border-gray-100">
                <tr><th className={th}>필터</th><th className={th}>건수</th></tr>
              </thead>
              <tbody className="divide-y divide-gray-50">
                {data.search_failures.length === 0 && <tr><td className={td} colSpan={2}>없음</td></tr>}
                {data.search_failures.map((row) => (
                  <tr key={row.dimension}><td className={td}>{row.dimension || "필터 없음"}</td><td className={td}>{show(row.events)}</td></tr>
                ))}
              </tbody>
            </table>
          </div>

          <div className={card}>
            <div className={head}><h3 className="text-sm font-semibold text-gray-900">공식 사이트 이동 (화면별)</h3></div>
            <table className="w-full text-sm">
              <thead className="bg-gray-50 border-b border-gray-100">
                <tr><th className={th}>화면</th><th className={th}>건수</th></tr>
              </thead>
              <tbody className="divide-y divide-gray-50">
                {data.outbound_by_source.length === 0 && <tr><td className={td} colSpan={2}>없음</td></tr>}
                {data.outbound_by_source.map((row) => (
                  <tr key={row.source}><td className={td}>{row.source || "알 수 없음"}</td><td className={td}>{show(row.events)}</td></tr>
                ))}
              </tbody>
            </table>
          </div>

          <div className={`${card} lg:col-span-2`}>
            <div className={head}><h3 className="text-sm font-semibold text-gray-900">이벤트별 건수</h3></div>
            <table className="w-full text-sm">
              <thead className="bg-gray-50 border-b border-gray-100">
                <tr><th className={th}>이벤트</th><th className={th}>회원 건수</th><th className={th}>회원 수</th><th className={th}>비회원 건수</th></tr>
              </thead>
              <tbody className="divide-y divide-gray-50">
                {totals.size === 0 && <tr><td className={td} colSpan={4}>없음</td></tr>}
                {/* 신청 완료(직접 기록) is read as members who reported, not how often they changed the status. */}
                {[...totals].map(([type, row]) => (
                  <tr key={type}><td className={td}>{EVENT_LABELS[type] ?? type}</td><td className={td}>{type === "self_reported_applied" ? "—" : show(row.member)}</td><td className={td}>{show(row.users)}</td><td className={td}>{show(row.anonymous)}</td></tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </div>
  );
}
