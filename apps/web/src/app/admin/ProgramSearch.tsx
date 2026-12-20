"use client";

import { useEffect, useState } from "react";
import { adminApi, api, type ApiProgram } from "@/lib/api";
import s from "./survey.module.css";

export default function ProgramSearch({
  value,
  onChange,
  locked,
}: {
  value: string;
  onChange: (value: string) => void;
  locked: boolean;
}) {
  const [query, type] = useState("");
  const [results, setResults] = useState<ApiProgram[]>([]);
  const [message, note] = useState("");
  const [selected, select] = useState<{ id: string; title: string }>();
  useEffect(() => {
    if (!value || value === selected?.id) return;
    let current = true;
    adminApi
      .getProgram(value)
      .then((item) => {
        if (current) select({ id: value, title: item.title });
      })
      .catch(() => {
        if (current) note("선택한 혜택을 불러오지 못했어요.");
      });
    return () => {
      current = false;
    };
  }, [value, selected?.id]);
  useEffect(() => {
    if (value || !query.trim()) return;
    const abort = new AbortController();
    const timer = window.setTimeout(async () => {
      try {
        const { items } = await api.getPrograms({ q: query.trim(), per_page: 6 }, abort.signal);
        if (abort.signal.aborted) return;
        setResults(items);
        note(items.length ? "" : "일치하는 혜택이 없어요.");
      } catch {
        if (!abort.signal.aborted) note("혜택을 불러오지 못했어요. 다시 검색해 주세요.");
      }
    }, 250);
    return () => {
      window.clearTimeout(timer);
      abort.abort();
    };
  }, [query, value]);
  if (value)
    return (
      <div className={s.form}>
        <span>관심 혜택</span>
        <div className={s.row}>
          <strong>{selected?.id === value ? selected.title : message || "불러오는 중…"}</strong>
          {!locked && (
            <button
              type="button"
              className={s.outline}
              onClick={() => {
                select(undefined);
                type("");
                onChange("");
                note("");
                setResults([]);
              }}
            >
              변경
            </button>
          )}
        </div>
      </div>
    );
  return (
    <div className={s.form}>
      <label>
        관심 혜택
        <input
          type="search"
          value={query}
          maxLength={80}
          placeholder="혜택 이름으로 검색"
          onChange={(e) => {
            type(e.target.value);
            setResults([]);
            note("");
          }}
        />
      </label>
      {message && (
        <p role="status" className={s.note}>
          {message}
        </p>
      )}
      {results.length > 0 && (
        <ul className={s.options}>
          {results.map((row) => (
            <li key={row.id}>
              <button
                type="button"
                onClick={() => {
                  select({ id: row.id, title: row.title_display || row.title });
                  onChange(row.id);
                }}
              >
                {row.title_display || row.title} <small>{row.provider_name}</small>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
