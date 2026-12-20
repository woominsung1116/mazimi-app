"use client";

import Link from "next/link";
import { useSearchParams } from "next/navigation";
import { Suspense, useEffect, useRef, useState } from "react";
import { adminApi, type AdminProgramListResponse, type AdminProgramRow } from "@/lib/api";
import { PROGRAM_TYPES, programTypeLabel, regionsLabel } from "@/lib/displayLabels";
import { lifecycleLabels, listSources, sourceLabel } from "../sourceLabels";

const filters = { working: "관리 중", ...lifecycleLabels, all: "전체 상태" } as const;
const filterKeys = Object.keys(filters) as (keyof typeof filters)[];
const pageSize = 25;
const field = "min-w-0 rounded-xl border border-gray-200 bg-white px-3 py-2.5 text-sm text-gray-800 focus:border-emerald-600 focus:outline-none";
const day = new Intl.DateTimeFormat("ko-KR", {
  year: "numeric", month: "numeric", day: "numeric", timeZone: "Asia/Seoul",
});

function deadline(program: AdminProgramRow) {
  const dates = [program.deadline_at, program.application_end_at, program.benefit_valid_until]
    .flatMap(value => value ? [Date.parse(value)] : []).filter(Number.isFinite);
  return dates.length ? day.format(Math.min(...dates)) : null;
}

function ProgramRow({ program }: { program: AdminProgramRow }) {
  const date = deadline(program);
  const source = sourceLabel(program.source_type);
  const provider = program.provider_name?.trim();
  const region = regionsLabel(program.regions);
  return (
    <li>
      <Link href={`/admin/programs/${program.id}`} prefetch={false}
        className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1 px-4 py-4 hover:bg-gray-50 sm:px-5">
        <div className="min-w-0">
          <p className="break-words text-sm font-semibold text-gray-900">{program.title}</p>
          <p className="mt-1 truncate text-xs text-gray-600">
            {[source, provider !== source && provider].filter(Boolean).join(" · ")}
          </p>
        </div>
        <span className="flex items-center gap-2">
          <span className={program.lifecycle === "published" ? "text-xs text-emerald-700" :
            program.lifecycle === "review" ? "text-xs text-amber-700" : "text-xs text-gray-500"}>
            {lifecycleLabels[program.lifecycle] ?? "상태 확인"}
          </span>
          <span aria-hidden="true" className="text-gray-400">›</span>
          <span className="sr-only">편집</span>
        </span>
        <p className="col-span-2 truncate text-xs text-gray-500">
          {[programTypeLabel(program.program_type), region, date && "마감 " + date].filter(Boolean).join(" · ")}
        </p>
      </Link>
    </li>
  );
}

function List() {
  const params = useSearchParams();
  const source = listSources.find(s => s.key === params.get("source"))?.key ?? "";
  const type = PROGRAM_TYPES.find(t => t.value === params.get("type"))?.value ?? "";
  // Old bookmarks used the raw toggle. Keep them readable until a new filter is chosen.
  const legacy = params.has("state") ? undefined : ["true", "false"].find(v => v === params.get("active"));
  const state = filterKeys.find(value => value === params.get("state")) ?? (legacy ? "all" : "working");
  const search = (params.get("q") || "").slice(0, 160);
  // Next updates useSearchParams in a transition. Do not feed an older
  // value back to the input while a user is typing or composing Korean.
  const queryInput = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const input = queryInput.current;
    const current = (new URLSearchParams(window.location.search).get("q") || "").slice(0, 160);
    if (input && search === current && input.value !== current) input.value = current;
  }, [search]);
  const index = Number(params.get("page"));
  const page = Number.isSafeInteger(index) && index > 0 && index <= 1000000 ? index : 1;
  const [retry, setRetry] = useState(0);
  const key = JSON.stringify([source, type, state, legacy, search, page, retry]);
  const [answer, setAnswer] = useState<{ key: string; result: AdminProgramListResponse | null }>();

  function change(name: string, value: string) {
    const next = new URLSearchParams(window.location.search);
    if (name !== "page") next.delete("page");
    if (name === "state") next.delete("active");
    if (value) next.set(name, value);
    else next.delete(name);
    const qs = next.toString();
    window.history.replaceState(null, "", window.location.pathname + (qs ? "?" + qs : ""));
    if (name === "page") window.scrollTo(0, 0);
  }

  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    const timeout = setTimeout(async () => {
      try {
        const result = await adminApi.listPrograms({
          limit: pageSize, offset: (page - 1) * pageSize, q: search.trim(),
          program_type: type, source_type: source,
          lifecycle: state === "all" ? undefined : state,
          is_active: legacy ? legacy === "true" : undefined,
        }, signal);
        if (!signal.aborted) setAnswer({ key, result });
      } catch {
        if (!signal.aborted) setAnswer({ key, result: null });
      }
    }, search ? 230 : 0);
    return () => { clearTimeout(timeout); controller.abort(); };
  }, [key, legacy, page, search, source, state, type]);

  const result = answer?.key === key ? answer.result : undefined;
  const lastPage = result ? Math.max(1, Math.ceil(result.total / pageSize)) : 1;

  return (
    <section className="max-w-4xl space-y-4">
      <div className="flex items-center justify-between gap-2">
        <h1 className="text-xl font-bold text-gray-900">프로그램 관리</h1>
        <Link href="/admin/programs/new" className="rounded-xl bg-emerald-600 px-4 py-2.5 text-sm font-medium text-white hover:bg-emerald-700">
          추가
        </Link>
      </div>
      <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
        <input type="search" aria-label="프로그램 검색" maxLength={160}
          className={field + " col-span-full w-full"} placeholder="제목, 기관명, 원본 번호 검색"
          ref={queryInput} defaultValue={search} onChange={event => change("q", event.target.value)} />
        <select value={source} aria-label="수집처" onChange={event => change("source",event.target.value)}
          className={field + " col-span-full sm:col-span-1"}>
          <option value="">전체 수집처</option>
          {listSources.map(item => <option key={item.key} value={item.key}>{item.label}</option>)}
        </select>
        <select value={type} aria-label="유형" onChange={event => change("type",event.target.value)} className={field}>
          <option value="">전체 유형</option>
          {PROGRAM_TYPES.map(t => <option key={t.value} value={t.value}>{t.label}</option>)}
        </select>
        <select value={legacy ? "legacy" : state} aria-label="게시 상태" onChange={event => change("state",event.target.value)} className={field}>
          {legacy && <option value="legacy">{legacy === "true" ? "활성 설정" : "비활성 설정"}</option>}
          {filterKeys.map(key => <option key={key} value={key}>{filters[key]}</option>)}
        </select>
      </div>
      {result === undefined && <p role="status" className="py-6 text-sm text-gray-600">불러오는 중</p>}
      {result === null && (
        <p role="alert" className="text-sm text-red-700">
          프로그램을 불러오지 못했어요. <button className="underline" onClick={() => setRetry(n => n + 1)}>다시 시도</button>
        </p>
      )}
      {result && (
        <>
          <div className="flex items-center justify-between gap-2 text-sm text-gray-600">
            <span role="status">{result.total.toLocaleString("ko-KR")}건</span>
            {(lastPage > 1 || page > 1) && (
              <div className="flex items-center gap-2">
                <button className="px-2 py-2 disabled:text-gray-400" disabled={page === 1}
                  onClick={() => change("page", String(Math.min(lastPage, page - 1)))}>이전</button>
                <span className="text-xs tabular-nums">{page} / {lastPage}</span>
                <button className="px-2 py-2 disabled:text-gray-400" disabled={page >= lastPage}
                  onClick={() => change("page", String(page + 1))}>다음</button>
              </div>
            )}
          </div>
          {result.items.length === 0 ? (
            <p className="rounded-2xl bg-white p-8 text-center text-sm text-gray-600">
              {page > lastPage ? "이 페이지에 남은 프로그램이 없어요." : "검색 결과가 없어요."}
              {state === "working" && page === 1 && search && (
                <button className="ml-2 underline" onClick={() => change("state","all")}>보관 자료까지 검색</button>
              )}
            </p>
          ) : (
            <ul className="divide-y divide-gray-100 rounded-2xl border border-gray-200 bg-white">
              {result.items.map(program => <ProgramRow key={program.id} program={program} />)}
            </ul>
          )}
        </>
      )}
    </section>
  );
}

export default function AdminProgramsPage() {
  return <Suspense fallback={null}><List /></Suspense>;
}
