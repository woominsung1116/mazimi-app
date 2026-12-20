"use client";

import { useEffect, useState } from "react";
import { adminApi, type AdminSurvey, type SurveyReport } from "@/lib/api";
import { count, reportRows, share, toCsv } from "./surveyModel";
import s from "./survey.module.css";

function download(row: AdminSurvey, report: SurveyReport) {
  const url = URL.createObjectURL(new Blob([toCsv(row, report)], { type: "text/csv;charset=utf-8" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = `마지미_설문집계_${row.starts}_v${row.version}.csv`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 3000);
}

export default function SurveyResults({ row }: { row: AdminSurvey }) {
  const [data, setData] = useState<SurveyReport>();
  const [error, setError] = useState(false);
  useEffect(() => {
    let current = true;
    adminApi.surveyReport(row.id).then(report => {
      if (current) setData(report);
    }).catch(() => { if (current) setError(true); });
    return () => { current = false; };
  }, [row.id]);
  if (error || (data && data.questions.length !== row.payload.questions.length)) {
    return <p role="alert" className={s.error}>설문 결과를 불러올 수 없습니다. 새로 고침을 눌러 다시 시도해 주세요.</p>;
  }
  if (!data) return <p role="status">응답을 집계하고 있습니다.</p>;
  return <div className={s.stack}>
    <header className={s.row}>
      <div><h3>{row.payload.name} <span className={s.badge}>v{row.version}</span></h3>
        <p className={s.note}>{row.starts} – {row.ends} · {row.surface === "home" ? "홈 배너" : "관심 사용자 팝업"}</p>
      </div>
      <button className={s.outline} onClick={() => download(row, data)}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true"><path d="M12 3v12m-5-5 5 5 5-5M4 14v6h16v-6" /></svg>
        집계 내려받기
      </button>
    </header>
    <div className={s.metrics}>{reportRows(row, data).map(([label, n, d], i) => {
      const pct = d === null ? null : share(n, d);
      return <div className={s.metric} key={label}><span>{label}</span><strong>{count(n)}</strong>
        <small>{i === 0 ? "회원별 중복 제외" : pct == null ? "비율 미표시" : `${i === 1 ? "노출" : "시작"} 대비 ${pct}%`}</small></div>;
    })}</div>
    <div className={s.columns}>
      <div className={s.stack}>
        {row.payload.questions.map((q, i) => {
          const item = data.questions[i];
          return <div className={s.card} key={i}>
            <h3>{q.text}</h3>
            <p className={s.note}>한 가지 선택 · 이 질문에 답한 {count(item.answered)} 기준</p>
            {q.options.map((label, j) => {
              const percent = share(item.options[j], item.answered);
              return <div key={j} className={s.plot}>
                <div className={s.row}><strong>{label}</strong><span>{count(item.options[j])} {percent !== null && <b> 　{percent}%</b>}</span></div>
                {percent !== null && <div className={s.track} aria-hidden="true"><div style={{ width: `${percent}%` }} /></div>}
              </div>;
            })}
          </div>;
        })}
      </div>
      <aside className={s.stack}>
        <div className={s.card}>
          <h3>결과를 읽는 법</h3>
          <p>노출과 시작은 같은 회원을 한 번만 셉니다. 시작 후 닫기는 설문을 닫고 아직 제출하지 않은 회원입니다.</p>
          <p>후속 질문은 해당 선택지를 따라와 답한 회원만 집계합니다. 설문만으로 실제 신청이나 구매 여부는 알 수 없습니다.</p>
        </div>
        <p className={s.notice}>1~4명은 ‘5명 미만’으로 표시하고 비율을 감춥니다. 5명 이상은 5명 단위로 반올림해서 비율의 합이 100%와 다를 수 있습니다.</p>
      </aside>
    </div>
  </div>;
}
