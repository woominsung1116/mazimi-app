"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import { adminApi, type CollectionStatus } from "@/lib/api";
import { listSources } from "../sourceLabels";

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

function inProgress(row: CollectionStatus) {
  return row.status === "requested" || (row.status === "running" && !row.can_request);
}

function SourceRow({ source }: { source: CollectionStatus }) {
  const provider = listSources.find(item => "job" in item && item.job === source.name);
  const date = datasetDate(source.dataset_date);
  const missing = Math.max(0, (source.seen ?? 0) - (source.kept ?? 0));
  const duplicate = source.duplicate_ids ?? 0;
  const held = (source.quarantined ?? 0) + (source.rejected ?? 0);
  const incomplete = source.complete === false || missing > 0 || duplicate > 0;
  const stalled = source.status === "running" && source.can_request;
  const status = incomplete || stalled ? "degraded" : source.status;
  const tone = status === "success" ? "text-emerald-700" :
    ["failed", "degraded"].includes(status) ? "text-amber-700" : "text-gray-500";
  return (
    <li className="grid grid-cols-[minmax(0,1fr)_auto] items-start gap-x-2 gap-y-2 py-4">
      <div>
        <h2 className="font-semibold text-gray-900">
          {provider ? (
            <Link className="inline-flex items-center gap-1 hover:text-emerald-800 hover:underline"
              href={"/admin/programs?source=" + provider.key + "&state=all"} prefetch={false}>
              {provider.label}<span aria-hidden="true" className="text-gray-400">›</span>
            </Link>
          ) : source.name === "daily:brand_catalog" ? "공정거래위원회" : "기타 기관"}
        </h2>
        <p className="mt-1 text-xs text-gray-500">
          {source.last_success_at ? "최근 완료 " + clock.format(new Date(source.last_success_at)) : "완료 기록 없음"}
        </p>
        {date && <p className="mt-1 text-xs font-medium text-gray-700">자료 기준일 {date}</p>}
      </div>
      <div className="text-right">
        <span className={"text-sm font-semibold " + tone}>{labels[status] || "확인 필요"}</span>
        {source.current != null && (
          <p className="mt-1 text-xs tabular-nums text-gray-700">공개 {source.current.toLocaleString("ko-KR")}건</p>
        )}
      </div>
      {source.seen != null && source.kept != null && (
        <p className="col-span-2 text-xs tabular-nums text-gray-600">
          원본 {source.seen.toLocaleString("ko-KR")} · 수집 {source.kept.toLocaleString("ko-KR")}
          {held > 0 && <span className="ml-2 text-amber-800">검토 보류 {held.toLocaleString("ko-KR")}건</span>}
        </p>
      )}
      {(incomplete || stalled) && (
        <p className="col-span-2 text-xs text-amber-800">
          {stalled ? "수집이 중단됐어요. 다시 요청할 수 있어요." :
            duplicate ? "원본 번호가 " + duplicate.toLocaleString("ko-KR") + "건 겹쳐요." :
            missing ? "수집하지 않은 자료가 " + missing.toLocaleString("ko-KR") + "건 있어요." :
            "기관이 제공한 전체 건수와 대조하지 못했어요."}
        </p>
      )}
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
        const busy = sources.some(inProgress);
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
  const busy = rows?.some(inProgress);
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
            !ready ? "지금은 수집처별 재요청 제한이 적용돼요." : "수집에는 중복·마감 자료가, 공개에는 신청 예정 혜택도 포함돼요.")}
        </p>
      )}
      <ul className="mt-5 divide-y divide-gray-100 rounded-2xl border border-gray-200 bg-white px-5">
        {rows?.map((source) => <SourceRow key={source.name} source={source} />)}
      </ul>
      <Link href="/admin/operations" className="mt-5 inline-block text-sm text-gray-600 underline underline-offset-4">운영 기록 보기</Link>
    </section>
  );
}
