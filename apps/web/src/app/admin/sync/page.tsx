"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import { adminApi, type CollectionStatus } from "@/lib/api";

const providers: Record<string, string> = {
  "daily:youth": "온통청년",
  "daily:government": "정부24",
  "daily:scholarship": "한국장학재단",
  "daily:national_welfare": "복지로 · 중앙부처",
  "daily:local_welfare": "복지로 · 지자체",
  "daily:brand_catalog": "공정거래위원회",
};

const labels: Record<string, string> = {
  pending: "수집 전", requested: "대기 중", running: "수집 중",
  success: "완료", degraded: "확인 필요", failed: "실패", disabled: "사용 중지",
};

const clock = new Intl.DateTimeFormat("ko-KR", {
  timeZone: "Asia/Seoul", month: "numeric", day: "numeric",
  hour: "2-digit", minute: "2-digit", hourCycle: "h23",
});

function datasetDate(value: string | null) {
  return value && /^\d{8}$/.test(value)
    ? value.replace(/^(\d{4})(\d{2})(\d{2})$/, "$1.$2.$3")
    : null;
}

function SourceRow({ source }: { source: CollectionStatus }) {
  const date = datasetDate(source.dataset_date);
  const tone = source.status === "success" ? "text-emerald-700" :
    ["failed", "degraded"].includes(source.status) ? "text-amber-700" : "text-gray-500";
  return (
    <li className="flex flex-wrap items-center justify-between gap-3 py-5">
      <div>
        <h2 className="font-semibold text-gray-900">{providers[source.name] || "기타 기관"}</h2>
        <p className="mt-1 text-xs text-gray-500">
          {source.last_success_at ? "최근 완료 " + clock.format(new Date(source.last_success_at)) : "완료 기록 없음"}
        </p>
        {date && <p className="mt-1 text-xs font-medium text-gray-700">자료 기준일 {date}</p>}
      </div>
      <div className="sm:text-right">
        <span className={"text-sm font-semibold " + tone}>{labels[source.status] || "확인 필요"}</span>
        {source.seen != null && source.kept != null && (
          <p className="mt-1 text-xs tabular-nums text-gray-600">
            원본 {source.seen.toLocaleString("ko-KR")} · 수집 {source.kept.toLocaleString("ko-KR")}
          </p>
        )}
      </div>
    </li>
  );
}

export default function AdminSyncPage() {
  const [rows, setRows] = useState<CollectionStatus[] | null>(null);
  const [sending, setSending] = useState(false);
  const [revision, setRevision] = useState(0);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const refresh = async () => {
      try {
        const { sources } = await adminApi.syncStatus();
        if (!active) return;
        setRows(sources);
        setError("");
        const busy = sources.some((s) => ["running", "requested"].includes(s.status));
        if (!busy) setNotice("");
        timer = setTimeout(refresh, busy ? 15000 : 60000);
      } catch {
        if (active) setError("수집 상태를 불러오지 못했어요.");
      }
    };
    void refresh();
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [revision]);

  async function request() {
    setSending(true);
    setNotice("");
    try {
      const result = await adminApi.triggerSync();
      setNotice(result.message);
      setRevision((n) => n + 1);
    } catch {
      setError("동기화 요청을 확인하지 못했어요.");
    } finally {
      setSending(false);
    }
  }

  const ready = rows?.some((row) => row.can_request);
  const busy = rows?.some((row) => ["running", "requested"].includes(row.status));
  return (
    <section className="max-w-2xl">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <h1 className="text-xl font-bold text-gray-900">데이터 동기화</h1>
        <button className="rounded-xl bg-emerald-600 px-4 py-2.5 text-sm font-medium text-white hover:bg-emerald-700 disabled:bg-gray-200 disabled:text-gray-600"
          onClick={request} disabled={sending || !ready || busy || !!error}>
          {sending ? "요청 중" : busy ? "동기화 중" : "지금 동기화"}
        </button>
      </div>
      {error ? (
        <p role="alert" className="mt-4 text-sm text-red-700">
          {error} <button className="underline" onClick={() => setRevision((n) => n + 1)}>다시 확인</button>
        </p>
      ) : (
        <p role="status" className="mt-3 text-sm text-gray-600">
          {notice || (!rows ? "수집 상태를 확인하고 있어요." : busy ? "작업이 끝나면 자동으로 갱신돼요." :
            !ready ? "지금은 수집처별 재요청 제한이 적용돼요." : "수집 건수에는 중복되거나 마감된 항목도 포함돼요.")}
        </p>
      )}
      <ul className="mt-5 divide-y divide-gray-100 rounded-2xl border border-gray-200 bg-white px-5">
        {rows?.map((source) => <SourceRow key={source.name} source={source} />)}
      </ul>
      <Link href="/admin/operations" className="mt-5 inline-block text-sm text-gray-600 underline underline-offset-4">운영 기록 보기</Link>
    </section>
  );
}
