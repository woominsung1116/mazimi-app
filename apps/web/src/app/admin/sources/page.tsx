"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import {
  adminApi,
  ApiError,
  MonitoredSourceProgram,
  SourceCandidateDetail,
  ReviewQueueItem,
  ReviewQueueResponse,
  ReviewQueueStatus,
  SourceReviewResolution,
} from "@/lib/api";
import CandidateApprovalForm from "./CandidateApprovalForm";
import ExpiringApprovals from "./ExpiringApprovals";

type QueueStatus = ReviewQueueStatus;
type QueueFilter = "all" | QueueStatus;

const STATUS_META: Record<
  QueueStatus,
  { label: string; badge: string; description: string }
> = {
  review: {
    label: "신규 후보",
    badge: "bg-violet-100 text-violet-700",
    description: "최근 30일 안에 발견하거나 다시 확인한 후보입니다.",
  },
  change_review: {
    label: "내용 변경",
    badge: "bg-amber-100 text-amber-800",
    description: "공식 페이지의 혜택 조건과 등록 내용을 대조해 주세요.",
  },
  unreachable_review: {
    label: "접속 실패",
    badge: "bg-red-100 text-red-700",
    description: "공식 페이지가 반복적으로 응답하지 않았습니다.",
  },
  verification_due: {
    label: "정기 검증",
    badge: "bg-blue-100 text-blue-700",
    description: "기존 혜택이 계속 제공되는지 확인해 주세요.",
  },
};

function formatDate(value: string | null): string {
  if (!value) return "-";
  return new Intl.DateTimeFormat("ko-KR", {
    dateStyle: "medium",
    timeZone: "Asia/Seoul",
  }).format(new Date(value));
}

/** Crawler-discovered URLs are rendered as links only when they are http(s). */
function isHttpUrl(value: string): boolean {
  try {
    const url = new URL(value);
    return url.protocol === "https:" || url.protocol === "http:";
  } catch {
    return false;
  }
}

function getErrorMessage(error: unknown): string {
  if (error instanceof ApiError) {
    const body = error.body as { error?: string } | undefined;
    return body?.error || "요청을 처리하지 못했습니다.";
  }
  return "요청을 처리하지 못했습니다.";
}

function StatusBadge({ status }: { status: QueueStatus }) {
  const meta = STATUS_META[status];
  return (
    <span
      className={
        "inline-flex items-center rounded-full px-2.5 py-1 text-xs font-semibold " +
        meta.badge
      }
    >
      {meta.label}
    </span>
  );
}

function ProgramReviewCard({
  candidateId,
  program,
  note,
  busy,
  onNoteChange,
  onResolve,
}: {
  candidateId: string;
  program: MonitoredSourceProgram;
  note: string;
  busy: boolean;
  onNoteChange: (value: string) => void;
  onResolve: (
    programId: string,
    candidateId: string,
    resolution: SourceReviewResolution
  ) => void;
}) {
  const reviewable = !["current", "retired"].includes(
    program.verification_state
  );

  return (
    <article className="rounded-xl border border-gray-200 bg-white p-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="font-semibold text-gray-900">{program.title}</h3>
            <span
              className={
                "rounded-full px-2 py-0.5 text-xs font-medium " +
                (program.is_active
                  ? "bg-green-100 text-green-700"
                  : "bg-gray-100 text-gray-600")
              }
            >
              {program.is_active ? "게시 중" : "게시 보류"}
            </span>
          </div>
          <p className="mt-1 text-xs text-gray-500">
            {program.provider_name || "제공처 미입력"} ·{" "}
            {program.benefit_category || "분류 미입력"}
          </p>
        </div>
        <Link
          href={"/admin/programs/" + program.program_id}
          target="_blank"
          className="shrink-0 text-sm font-medium text-teal-700 hover:text-teal-900"
        >
          혜택 편집 ↗
        </Link>
      </div>

      {program.summary && (
        <div className="mt-4 rounded-lg bg-gray-50 p-3">
          <p className="mb-1 text-xs font-semibold text-gray-500">
            등록된 내용
          </p>
          <p className="whitespace-pre-wrap text-sm leading-6 text-gray-700">
            {program.summary}
          </p>
        </div>
      )}

      <dl className="mt-4 grid grid-cols-2 gap-x-4 gap-y-2 text-xs">
        <div>
          <dt className="text-gray-400">검증 상태</dt>
          <dd className="mt-0.5 font-medium text-gray-700">
            {program.verification_state === "change_detected" ? "내용 변경" : program.verification_state === "unreachable" ? "접속 실패" : "정기 검증"}
          </dd>
        </div>
        <div>
          <dt className="text-gray-400">다음 검증일</dt>
          <dd className="mt-0.5 font-medium text-gray-700">
            {formatDate(program.review_due_at)}
          </dd>
        </div>
      </dl>

      {program.last_error && (
        <p className="mt-3 rounded-lg bg-red-50 px-3 py-2 text-xs text-red-700">
          {program.last_error}
        </p>
      )}

      {reviewable ? (
        <div className="mt-4 border-t border-gray-100 pt-4">
          <label className="block text-xs font-semibold text-gray-600">
            검토 근거 메모
          </label>
          <textarea
            value={note}
            onChange={(event) => onNoteChange(event.target.value)}
            maxLength={1000}
            rows={2}
            placeholder="공식 페이지에서 확인한 내용과 판단 근거를 남겨주세요."
            className="mt-2 w-full resize-y rounded-lg border border-gray-300 px-3 py-2 text-sm outline-none transition focus:border-teal-500 focus:ring-2 focus:ring-teal-100"
          />
          <div className="mt-3 flex flex-wrap gap-2">
            <button
              type="button"
              disabled={busy}
              onClick={() =>
                onResolve(
                  program.program_id,
                  candidateId,
                  "confirmed_unchanged"
                )
              }
              className="rounded-lg bg-teal-600 px-3 py-2 text-xs font-semibold text-white hover:bg-teal-700 disabled:opacity-50"
            >
              변경 없음 확인
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() =>
                onResolve(program.program_id, candidateId, "program_updated")
              }
              className="rounded-lg border border-blue-300 bg-blue-50 px-3 py-2 text-xs font-semibold text-blue-700 hover:bg-blue-100 disabled:opacity-50"
            >
              수정 완료 후 재게시
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() =>
                onResolve(program.program_id, candidateId, "retired")
              }
              className="rounded-lg border border-red-300 bg-red-50 px-3 py-2 text-xs font-semibold text-red-700 hover:bg-red-100 disabled:opacity-50"
            >
              혜택 종료
            </button>
          </div>
        </div>
      ) : (
        <p className="mt-4 border-t border-gray-100 pt-3 text-xs text-gray-500">
          이 출처는 검토를 마쳤습니다.
        </p>
      )}
    </article>
  );
}

const filters: QueueFilter[] = ["all", "review", "change_review", "unreachable_review", "verification_due"];

function Detail({ item, onDone }: {
  item: ReviewQueueItem;
  onDone: (message: string) => void;
}) {
  const [detail, setDetail] = useState<SourceCandidateDetail>();
  const [error, setError] = useState<string>();
  const [notes, setNotes] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    adminApi.getSourceCandidate(item.id, signal).then(
      value => { if (!signal.aborted) setDetail(value); },
      reason => { if (!signal.aborted) setError(getErrorMessage(reason)); },
    );
    return () => controller.abort();
  }, [item.id]);

  const resolveSource = async (programId: string, candidateId: string, resolution: SourceReviewResolution) => {
    if (busy) return;
    const note = (notes[programId] || "").trim();
    if (note.length < 2) {
      setError("판단 근거를 두 글자 이상 남겨주세요.");
      return;
    }
    if (resolution === "program_updated" && !window.confirm("혜택 내용을 먼저 수정했나요?")) return;
    if (resolution === "retired" && !window.confirm("이 출처의 혜택을 종료할까요?")) return;
    setBusy(true);
    setError(undefined);
    try {
      const outcome = await adminApi.reviewProgramSource(programId, {
        candidate_id: candidateId, resolution, note,
      });
      onDone(outcome.is_active ? "검토한 혜택을 다시 게시했습니다."
        : resolution === "retired" ? "이 출처의 혜택을 종료했습니다."
        : "검토를 저장했습니다. 아직 게시 보류 중입니다.");
    } catch (reason) {
      setError(getErrorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  if (!detail) return (
    <p role={error ? "alert" : "status"} className="p-6 text-sm text-gray-600">
      {error || "출처를 불러오는 중…"}
    </p>
  );
  const programs = detail.monitored_programs.filter(program =>
    item.program_ids.includes(program.program_id) && !["current", "retired"].includes(program.verification_state)
  );
  const isNew = item.status === "review";
  const changed = detail.id !== item.id || (isNew
    ? detail.status !== "review" || detail.monitored_programs.length > 0 || detail.program_id
    : programs.length === 0);
  if (changed) return <p className="p-5 text-sm text-gray-600">검토 상태가 바뀌었습니다. 목록을 새로고침해 주세요.</p>;
  return (
    <div className="space-y-4 p-4 sm:p-5">
      <div className="flex flex-wrap items-center gap-2">
        <StatusBadge status={item.status} />
        {isHttpUrl(detail.url) && <a href={detail.url} target="_blank" rel="noreferrer"
          className="ml-auto text-sm font-semibold text-teal-700 hover:underline">공식 페이지 열기 ↗</a>}
      </div>
      <div>
        <h2 className="break-words text-lg font-bold">{isNew ? item.title : detail.organization_name || item.domain}</h2>
        <p className="mt-1 text-sm text-gray-600">{STATUS_META[item.status].description}</p>
      </div>
      {detail.review_text && <details className="rounded-lg bg-gray-50 p-3">
        <summary className="cursor-pointer text-sm font-medium">공식 페이지 내용</summary>
        <p className="mt-3 max-h-64 overflow-y-auto whitespace-pre-wrap break-words text-sm leading-6">{detail.review_text}</p>
      </details>}
      {detail.last_error && <details className="break-words text-sm text-amber-800">
        <summary className="cursor-pointer">최근 확인 오류</summary>{detail.last_error}
      </details>}
      {error && <p role="alert" className="text-sm text-red-700">{error}</p>}
      {isNew ? (
        <CandidateApprovalForm candidate={detail} onCompleted={() => onDone("후보 검토를 저장했습니다.")} />
      ) : programs.map(program => (
        <ProgramReviewCard key={program.program_id} candidateId={detail.id} program={program}
          note={notes[program.program_id] || ""} busy={busy}
          onNoteChange={value => setNotes(current => ({ ...current, [program.program_id]: value }))}
          onResolve={(programId, candidateId, resolution) => void resolveSource(programId, candidateId, resolution)}
        />
      ))}
    </div>
  );
}

export default function SourceReviewPage() {
  const [filter, setFilter] = useState<QueueFilter>("all");
  const [page, setPage] = useState(1);
  const [revision, setRevision] = useState(0);
  const [selectedId, setSelectedId] = useState<string>();
  const [message, setMessage] = useState<string>();
  const [answer, setAnswer] = useState<{ key: string; data?: ReviewQueueResponse; error?: string }>();
  const key = [filter, page, revision].join("/");
  const current = answer?.key === key ? answer : undefined;
  const data = current?.data;
  const selected = data && (data.items.find(row => row.id === selectedId) || data.items[0]);
  const reload = (message?: string) => {
    setMessage(message);
    setRevision(previous => previous + 1);
  };

  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    adminApi.reviewQueue(filter, page, signal).then(
      value => { if (!signal.aborted) setAnswer({ key, data: value }); },
      reason => { if (!signal.aborted) setAnswer({ key, error: getErrorMessage(reason) }); },
    );
    return () => controller.abort();
  }, [key, filter, page]);

  function move(next: number, status: QueueFilter) {
    setFilter(status);
    setPage(next);
    setSelectedId(undefined);
    setMessage(undefined);
  }
  return (
    <div className="space-y-4">
      <div className="flex items-center justify-between gap-3">
        <h1 className="text-xl font-bold text-gray-900">출처 검토</h1>
        <button type="button" onClick={() => reload()} disabled={!current}
          className="rounded-lg border border-gray-200 bg-white px-3 py-2 text-sm font-medium text-gray-700 disabled:opacity-50">
          새로고침
        </button>
      </div>
      <ExpiringApprovals />
      <div className="flex flex-wrap gap-2">
        {filters.map(status => (
          <button key={status} type="button" aria-pressed={filter === status}
            onClick={() => move(1, status)} className={
              "whitespace-nowrap rounded-full px-3 py-2 text-xs font-semibold " +
              (status === filter ? "bg-gray-900 text-white" : "border border-gray-200 bg-white text-gray-700 hover:bg-gray-50")
            }>
            {status === "all" ? "전체" : STATUS_META[status].label} {data?.counts[status]?.toLocaleString()}
          </button>
        ))}
      </div>
      {message && <p role="status" className="text-sm text-emerald-700">{message}</p>}
      {current?.error && <p role="alert" className="text-sm text-red-700">{current.error}</p>}
      {!current && <p role="status" className="p-5 text-sm text-gray-600">목록을 불러오는 중…</p>}
      {data && !selected && <p className="rounded-xl border bg-white p-10 text-center text-sm text-gray-600">
        검토할 출처가 없습니다.
      </p>}
      {data && selected && (
        <div className="grid items-start gap-4 lg:grid-cols-[340px_minmax(0,1fr)]">
          <section className="min-w-0 overflow-hidden rounded-xl border border-gray-200 bg-white">
            <ul key={key} aria-label="검토 대기 목록"
              className="max-h-60 divide-y divide-gray-100 overflow-y-auto lg:max-h-[680px]">
              {data.items.map(item => (
                <li key={item.id}>
                  <button type="button" aria-pressed={selected.id === item.id}
                    onClick={() => { setSelectedId(item.id); setMessage(undefined); }}
                    className={"w-full p-4 text-left transition hover:bg-gray-50 " + (selected.id === item.id ? "bg-teal-50" : "")}>
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <StatusBadge status={item.status} />
                      <time dateTime={item.review_at} className="text-xs text-gray-500">{formatDate(item.review_at)}</time>
                    </div>
                    <p className="mt-2 line-clamp-2 break-words text-sm font-semibold text-gray-900">{item.title}</p>
                    <p className="mt-1 truncate text-xs text-gray-500">{item.domain}
                      {item.program_ids.length > 1 && " · 혜택 " + item.program_ids.length + "개"}
                    </p>
                  </button>
                </li>
              ))}
            </ul>
            {data.total > data.per_page && <nav aria-label="출처 목록 페이지" className="flex items-center justify-between border-t p-3 text-sm">
              <button type="button" disabled={data.page <= 1} className="px-2 py-1 disabled:opacity-40" onClick={() => move(data.page - 1, filter)}>이전</button>
              <span>{data.page} / {Math.ceil(data.total / data.per_page)}</span>
              <button type="button" disabled={!data.has_next} className="px-2 py-1 disabled:opacity-40" onClick={() => move(data.page + 1, filter)}>다음</button>
            </nav>}
          </section>
          <section className="min-w-0 rounded-xl border border-gray-200 bg-white">
            <Detail key={key + selected.id} item={selected} onDone={reload} />
          </section>
        </div>
      )}
    </div>
  );
}
