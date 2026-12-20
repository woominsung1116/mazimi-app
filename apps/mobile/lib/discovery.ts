import type { ApiProgram } from "./api";
import { deadlineEndMs, effectiveDeadline } from "./deadline";

// Vocabulary helps us find a wider set in the public catalogue. A word is
// shown as a shortcut only when at least one returned row contains it.
const purposes = [
  ["어학 시험 준비", ["토익", "토플", "어학", "오픽", "영어", "응시료", "교재비", "회화", "TOEIC", "TOEFL"]],
  ["자격증 준비", ["자격증", "자격시험", "자격 취득", "응시료", "시험료"]],
  ["취업 준비", ["면접", "취업", "정장", "구직", "인턴", "채용"]],
  ["주거비", ["월세", "주거비", "전세", "보증금", "임차료", "임대료", "이사비"]],
  ["학비", ["장학금", "등록금", "학자금", "학비"]],
  ["교통비", ["교통비", "대중교통", "교통카드", "기후동행", "K-패스"]],
  ["해외 연수", ["교환학생", "해외연수", "유학", "어학연수"]],
  ["학습 도구", ["AI 구독", "학생 할인", "교육용", "소프트웨어", "학생 인증"]],
  ["문화생활", ["문화비", "공연", "전시", "영화", "관람료"]],
] as const;
const fold = (text: string) => text.trim().replace(/\s+/g, " ").toLowerCase();
const contains = (text: string, search: string) => {
  const value = fold(text);
  return fold(search).split(" ").every(word => value.includes(word));
};
export function discoverable(p: ApiProgram, now = Date.now()) {
  const end = effectiveDeadline(p);
  return !!p.id && !!p.title?.trim() && !["closed", "review_required"].includes(p.program_status)
    && (!end || deadlineEndMs(end) > now);
}
export function topicFor(text: string) {
  if (!text.trim()) return null;
  const topic = purposes.find(([, terms]) => terms.some(term => contains(text, term)));
  if (!topic) return null;
  const [label, terms] = topic;
  const keys = terms.filter(term => fold(term) !== fold(text));
  const matches = keys.filter(term => contains(text, term));
  return { label, terms, queries: [...new Set([...matches, ...keys])].slice(0, 2) };
}
type Suggestion = { text: string; kind: "혜택" | "브랜드" | "목적" };
export function suggestions(search: string, items: ApiProgram[]) {
  const rows: Suggestion[] = [];
  const q = fold(search);
  if (!q) return rows;
  function add(text: string, kind: Suggestion["kind"]) {
    const key = fold(text);
    if (key && key !== q && text.length <= 80 && !rows.some(row => fold(row.text) === key)) rows.push({ text, kind });
  }
  const visible = items.filter(p => discoverable(p));
  for (const item of visible) {
    // provider_name and title are searched by the API. Never promise a
    // result for a brand alias that only occurs in the detail metadata.
    if (item.program_type === "corporate_benefit" && item.provider_name && contains(item.provider_name, q)) add(item.provider_name, "브랜드");
  }
  for (const item of visible) {
    if (rows.length >= 3) break;
    if (contains(item.title, q)) add(item.title, "혜택");
  }
  const topic = topicFor(search);
  if (topic) {
    for (const term of topic.terms) {
      if (visible.some(item => contains(item.title, term))) add(term, "목적");
    }
  }
  for (const item of visible) add(item.title, "혜택");
  return rows.slice(0, 4);
}

export function nearby(search: string, pages: ApiProgram[][], exclude: ReadonlySet<string>) {
  const topic = topicFor(search);
  const seen = new Set(exclude);
  const results: ApiProgram[] = [];
  const terms = new Set<string>();
  if (!topic) return { items: results, terms: [] as string[] };
  // Interleave searches so a large programme family doesn't monopolize the list.
  for (let i = 0; i < Math.max(0, ...pages.map(page => page.length)); i++) {
    for (const page of pages) {
      const item = page[i];
      if (!item || seen.has(item.id) || !discoverable(item)) continue;
      const supported = topic.terms.filter(word => contains(item.title, word));
      if (!supported.length) continue;
      seen.add(item.id);
      results.push(item);
      for (const word of supported) if (fold(word) !== fold(search)) terms.add(word);
    }
  }
  return { items: results, terms: [...terms].slice(0, 3) };
}
