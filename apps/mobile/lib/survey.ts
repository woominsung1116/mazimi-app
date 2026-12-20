import type { Survey } from "./api";

/** A stale cache can outlive a KST midnight or a server deployment. */
export function availableSurvey(value: Survey | null | undefined, now = Date.now()): Survey | null {
  const today = new Date(now + 9 * 3_600_000).toISOString().slice(0, 10);
  if (!value?.id || !value.starts || !value.ends || value.starts > today || value.ends < today
      || !["policy", "books", "benefit", "welcome"].includes(value.art)
      || !Array.isArray(value.questions) || !value.questions.length || value.questions.length > 21) return null;
  const depth = Array(value.questions.length).fill(0);
  depth[0] = 1;
  for (const [i, q] of value.questions.entries()) {
    if (!depth[i] || depth[i] > 3 || !q?.text || !Array.isArray(q.options)
        || q.options.length !== 4 || !q.options.every(o => typeof o === "string" && !!o.trim())
        || new Set(q.options).size !== 4 || !Array.isArray(q.next) || q.next.length !== 4) return null;
    for (const next of q.next) {
      if (next === null) continue;
      if (!Number.isInteger(next) || next <= i || next >= depth.length) return null;
      depth[next] = Math.max(depth[next], depth[i] + 1);
    }
  }
  return value;
}

/** The client sends option positions only. The server derives question IDs. */
export function surveyQuestion(survey: Survey, previous: number[]) {
  let index = 0;
  for (const answer of previous) {
    const next = survey.questions[index]?.next[answer];
    if (next == null) return null;
    index = next;
  }
  return survey.questions[index];
}
