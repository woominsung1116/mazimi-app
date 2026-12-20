import type { AdminSurvey, SuppressedCount, SurveyDraft, SurveyQuestion, SurveyReport } from "@/lib/api";

export const artNames = { policy: "정책 안내", benefit: "혜택", books: "학습", welcome: "환영" };
export const newQuestion = (): SurveyQuestion => ({ text: "", options: ["", "", "", ""], next: [null, null, null, null] });

export function kst(offset = 0) {
  return new Date(Date.now() + 9 * 3600_000 + offset * 86_400_000).toISOString().slice(0, 10);
}
export function draftFor(source?: AdminSurvey, copy = false): SurveyDraft {
  return {
    starts: source && !copy ? source.starts : kst(),
    ends: source && !copy ? source.ends : kst(13),
    payload: source ? source.payload : {
      name: "", title: "", caption: "", art: "policy", interest: null, questions: [newQuestion()],
    },
  };
}
export function stateOf(row: AdminSurvey) {
  if (row.state === "draft") return "초안";
  if (row.state === "ended" || row.ends < kst()) return "종료";
  return row.starts > kst() ? "게시 예약" : "게시 중";
}

export function clean(draft: SurveyDraft): SurveyDraft {
  const p = draft.payload;
  return {
    ...draft,
    payload: {
      ...p, name: p.name.trim(), title: p.title.trim(), caption: p.caption.trim(),
      questions: p.questions.map(q => ({ ...q, text: q.text.trim(), options: q.options.map(s => s.trim()) })),
      interest: p.interest && { ...p.interest, program_id: p.interest.program_id.trim() },
    },
  };
}
export function questionDepths(rows: SurveyQuestion[]) {
  const depths: number[] = rows.map((_, i) => i === 0 ? 1 : 0);
  rows.forEach((row, i) => {
    if (!depths[i]) return;
    for (const next of row.next) if (next != null && next > i && next < rows.length) {
      depths[next] = Math.max(depths[next], depths[i] + 1);
    }
  });
  return depths;
}
// Keep shared follow-ups while they remain reachable. Re-index all edges
// once after removing an entire branch, never reinterpret an option.
export function withoutBranch(rows: SurveyQuestion[], index: number) {
  const pending = rows.map(q => ({ ...q, next: q.next.map(x => x === index ? null : x) }));
  const reachable = questionDepths(pending);
  const keep = rows.map((_, i) => i).filter(i => reachable[i]);
  return keep.map(i => ({ ...pending[i], next: pending[i].next.map(n => n == null ? null : keep.indexOf(n)) }));
}
export function invalid(draft: SurveyDraft, publish: boolean) {
  const { starts, ends, payload: p } = draft;
  if (!p.name) return "캠페인 이름을 입력해 주세요.";
  if (!starts || !ends || starts > ends || Date.parse(ends) - Date.parse(starts) > 365 * 86_400_000 || (publish && ends < kst())) {
    return "시작일과 종료일을 확인해 주세요. 게시 기간은 최대 366일입니다.";
  }
  if (!p.title || !p.caption) return "배너 문구와 이미지에서 제목과 버튼 문구를 확인해 주세요.";
  const depths = questionDepths(p.questions);
  for (const [i, q] of p.questions.entries()) {
    if (!q.text || !q.options.every(Boolean) || new Set(q.options).size !== 4) return `질문 ${i + 1}에 질문과 서로 다른 선택지 네 개를 입력해 주세요.`;
    if (depths[i] < 1 || depths[i] > 3) return `질문 ${i + 1}의 연결을 확인해 주세요. 한 경로에 최대 세 문항까지 넣을 수 있습니다.`;
  }
  const t = p.interest;
  if (t && (p.questions.length !== 1 || !/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(t.program_id)
    || ![t.min_days, t.days, t.gap_days].every(Number.isInteger) || t.min_days < 2 || t.min_days > t.days
    || t.days > 90 || t.gap_days < 1 || t.gap_days > 365)) return "공개 혜택 ID, 관심 기간, 활동 일수와 노출 간격을 확인해 주세요.";
  return "";
}
export const count = (v: SuppressedCount, unit = "명") => typeof v === "number" ? v.toLocaleString("ko-KR") + unit : `5${unit} 미만`;
export function share(n: SuppressedCount, d: SuppressedCount) {
  return typeof n === "number" && typeof d === "number" && d > 0 ? Math.round(n / d * 1000) / 10 : null;
}
export function reportRows(row: AdminSurvey, data: SurveyReport) {
  return [
    [row.payload.interest ? "팝업 노출" : "배너 노출", data.seen, null],
    ["설문 시작", data.started, data.seen],
    ["응답 완료", data.completed, data.started],
    ["시작 후 닫기", data.dismissed, data.started],
  ] as const;
}
export function toCsv(row: AdminSurvey, data: SurveyReport) {
  const rows: (string | number)[][] = [
    ["캠페인", row.payload.name, "버전", row.version], ["시작", row.starts, "종료", row.ends],
    ["집계 기준", "중복 제외 · 1~4명은 <5, 5명 이상은 5명 단위 반올림"],
    ["구분", "항목", "인원", "기준 인원", "비율(%)"],
    ...reportRows(row, data).map(([label, n, d]) => ["참여", label, n, d ?? "", d === null ? "" : share(n, d) ?? ""]),
    ...row.payload.questions.flatMap((q, i) => q.options.map((option, j) => {
      const { answered, options } = data.questions[i];
      return [q.text, option, options[j], answered, share(options[j], answered) ?? ""];
    })),
  ];
  const cell = (v: number | string) => {
    const value = String(v);
    const safe = /^[\s\u200B\uFEFF]*[=\-+@＝＋－＠]/.test(value) ? "'" + value : value;
    return '"' + safe.replaceAll('"', '""') + '"';
  };
  return "\ufeff" + rows.map(r => r.map(cell).join(",")).join("\r\n");
}
