"use client";

import { useEffect, useState } from "react";
import { adminApi, BehaviorSummary, SuppressedCount } from "@/lib/api";
import { count, share } from "./surveyModel";
import s from "./survey.module.css";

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
  brand_favorite: "브랜드 즐겨찾기",
  brand_unfavorite: "브랜드 즐겨찾기 해제",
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

const card = "bg-white rounded-xl border border-gray-200 shadow-sm overflow-x-auto";
const head = "flex items-center justify-between px-5 py-4 border-b border-gray-100";
const th = "text-left px-5 py-3 font-medium text-gray-500";
const td = "px-5 py-3 text-gray-900";
const control = "border border-gray-300 rounded-lg px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-teal-500";

export default function BehaviorSection() {
  const [days, setDays] = useState(28);
  const [cohort, setCohort] = useState<"signup" | "app_open">("signup");
  const [summary, setData] = useState<BehaviorSummary | null>(null);
  const data = summary && summary.from === kstDay(days - 1) && summary.cohort === cohort ? summary : null;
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
        <h3>혜택을 찾고 다시 방문한 회원</h3>
        <div className={s.tools}>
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
        <>
          {data.active !== undefined && <BehaviorOverview summary={data} />}
          <details className={s.drawer}>
            <summary>전환 단계, 주간 유지율과 이벤트별 상세 통계</summary>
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
          </details>
        </>
      )}
      {!data && !error && <p role="status">통계를 불러오는 중입니다.</p>}
    </div>
  );
}

function BehaviorOverview({ summary: d }: { summary: BehaviorSummary }) {
  const people = (type: string) => d.members.find(r => r.event_type === type)?.users ?? 0;
  const events = (type: string, audience: "anonymous" | "member" = "anonymous") =>
    count(d.totals.find(r => r.event_type === type && r.audience === audience)?.events ?? 0, "회");
  const returned = (n: SuppressedCount | null, users: SuppressedCount) => {
    if (n === null) return "관찰 중";
    const ratio = share(n, users);
    return ratio == null ? count(n) : `${count(n)} · ${ratio}%`;
  };
  const rank = (rows: BehaviorSummary["brands"]) => !rows?.length ? <p className={s.note}>집계된 회원이 없습니다.</p> :
    rows.map(({ label, users }, i) => <div key={i} className={s.listRow}><span>{label}</span><strong>{count(users)}</strong></div>);
  const facts = [
    ["기간 신규 가입", count(people("signup")), "중복 가입 제외"],
    ["유효 활성 회원", count(d.active ?? 0), "기간 내 중복 제외"],
    ["공식 사이트 이동", count(people("outbound_click")), `회원 ${events("outbound_click", "member")}`],
    ["신청 완료 직접 기록", count(people("self_reported_applied")), "회원 자기 보고"],
  ];
  const first = d.cohort === "signup" ? "가입" : "첫 앱 열기";
  return <div className={s.stack}>
    <div className={s.metrics}>{facts.map(([label, value, note]) =>
      <div key={label} className={s.metric}><span>{label}</span><strong>{value}</strong><small>{note}</small></div>)}</div>
    <div className={s.columns}>
      <div className={s.card}>
        <h3>{first} 후 다시 방문한 회원</h3>
        <p className={s.note}>{first} 기준 정확히 7일째와 30일째 앱을 연 회원</p>
        <div className={s.table}><table>
          <thead><tr><th>시작 주</th><th>회원</th><th>7일째</th><th>30일째</th></tr></thead>
          <tbody>
            {!d.exact_retention?.length && <tr><td colSpan={4}>해당 기간의 기록이 없습니다.</td></tr>}
            {d.exact_retention?.map(r => <tr key={r.cohort_week}>
              <td>{r.cohort_week}</td><td>{count(r.users)}</td><td>{returned(r.d7, r.users)}</td><td>{returned(r.d30, r.users)}</td>
            </tr>)}
          </tbody>
        </table></div>
        <p className={s.notice}>해당 주의 모든 회원이 관찰 기간을 지나야 집계합니다.</p>
      </div>
      <div className={s.stack}>
        <div className={s.card}><h3>검색 분야별 관심 회원</h3>
          <p className={s.note}>검색할 때 선택한 분류별로 같은 회원을 한 번만 셉니다.</p>{rank(d.interests)}</div>
        <div className={s.card}><h3>비회원 이용</h3>
          <div className={s.listRow}>결과가 있는 검색<strong>{events("search")}</strong></div>
          <div className={s.listRow}>결과가 없는 검색<strong>{events("search_failed")}</strong></div>
          <div className={s.listRow}>공식 사이트 이동<strong>{events("outbound_click")}</strong></div>
        </div>
      </div>
    </div>
    <p className={s.note}>유효 활성 회원은 검색, 상세 조회, 저장, 공식 사이트 이동 중 하나 이상을 한 회원입니다. 비회원은 건수만 따로 셉니다.</p>
    <details className={s.drawer}><summary>가입 당일 행동과 브랜드별 관심 보기</summary>
      <div className={s.columns}>
        {d.signup_day && <div className={s.card}><h3>가입 당일 행동</h3>
          <p className={s.note}>가입 후 당일 자정까지 · 두 행동을 모두 할 수 있습니다.</p>
          <div className={s.listRow}>혜택 저장<strong>{returned(d.signup_day.save, people("signup"))}</strong></div>
          <div className={s.listRow}>공식 사이트 이동<strong>{returned(d.signup_day.outbound_click, people("signup"))}</strong></div>
        </div>}
        <div className={s.card}><h3>브랜드별 관심 회원</h3><p className={s.note}>현재 공개된 혜택을 열거나 저장한 회원을 브랜드별로 한 번만 셉니다.</p>{rank(d.brands)}</div>
      </div>
    </details>
  </div>;
}
