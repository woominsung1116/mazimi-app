import { ApiError, type AdminProgram, type CreateProgramInput } from "@/lib/api";
import { PROGRAM_TYPES, programTypeLabel, regionLabel } from "@/lib/displayLabels";
import { DISTRICT_REGION_LABELS } from "@/lib/districts.generated";

const FIELD_NAMES: Record<string, string> = {
  program_type: "유형",
  title: "제목",
  summary: "요약",
  provider_name: "제공 기관",
  official_url: "공식 URL",
  program_status: "상태",
  benefit_amount_monthly: "월 지원금",
  benefit_amount_semester: "학기 지원금",
  benefit_amount_once: "일시 지원금",
  min_age: "최소 나이",
  max_age: "최대 나이",
  regions: "지역",
  deadline_at: "마감일",
  application_start_at: "신청 시작일",
  application_end_at: "신청 종료일",
  company_name: "기업명",
  benefit_category: "혜택 분류",
  provider_kind: "기관 종류",
  benefit_valid_until: "혜택 종료일",
};
const NUMBERS = ["benefit_amount_monthly", "benefit_amount_semester", "benefit_amount_once", "min_age", "max_age"];
const DATES = ["deadline_at", "application_start_at", "application_end_at"];
const TEXTS = ["program_type", "title", "summary", "provider_name", "official_url"];
const UNKNOWN = ["unknown"];
const SIDO = Object.entries(DISTRICT_REGION_LABELS);

export const fieldName = (field: string) => FIELD_NAMES[field] ?? field;

/** A stored value as the history and the conflicts show it. */
export function valueText(field: string, value: unknown): string {
  if (value === null || value === undefined || value === "") return "없음";
  if (Array.isArray(value)) return value.length ? value.map(regionText).join(", ") : "전국";
  if (field === "program_type") return programTypeLabel(String(value));
  if (field.startsWith("benefit_amount_")) return `${Number(value).toLocaleString()}원`;
  if (field.endsWith("_age")) return `${value}세`;
  if (field.endsWith("_at") || field.endsWith("_until")) {
    const at = new Date(String(value));
    return Number.isNaN(at.getTime()) ? String(value) : at.toLocaleString("ko-KR", { dateStyle: "medium", timeStyle: "short" });
  }
  return String(value);
}

const regionText = (region: unknown) =>
  region === "unknown" ? "확인 필요" : regionLabel(String(region)) || String(region);

/** What the inputs hold: "" is an empty field, `regions` null is not stated, ["unknown"] not known and [] nationwide. */
export interface FormState {
  text: Record<string, string>;
  regions: string[] | null;
}

function toLocalDatetime(iso: string): string {
  const d = new Date(iso);
  const pad = (n: number) => n.toString().padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function formOf(program: Partial<AdminProgram>): FormState {
  const stored = program as Record<string, unknown>;
  const text: Record<string, string> = {};
  for (const field of [...TEXTS, ...NUMBERS]) text[field] = String(stored[field] ?? "");
  for (const field of DATES) text[field] = stored[field] ? toLocalDatetime(String(stored[field])) : "";
  return { text, regions: program.regions ?? null };
}

/** The fields whose input differs from `from`, as the API takes them. */
export function changedFields(form: FormState, from: FormState): Partial<CreateProgramInput> & Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [field, value] of Object.entries(form.text)) {
    if (value === from.text[field]) continue;
    out[field] = !value.trim() ? null
      : NUMBERS.includes(field) ? Number(value)
      : DATES.includes(field) ? new Date(value).toISOString()
      : value;
  }
  if (JSON.stringify(form.regions) !== JSON.stringify(from.regions)) out.regions = form.regions;
  return out;
}

/** The server's answer to a refused request. */
export function refusal(error: unknown): {
  error: string;
  field?: string;
  conflicts?: { field: string; seen: unknown; current: unknown }[];
  duplicate_of?: { id: string; title: string };
  retired_at?: string | null;
  retirement_reason?: string | null;
} {
  if (error instanceof ApiError) {
    const body = error.body as { error?: unknown } | null | undefined;
    if (body && typeof body === "object" && typeof body.error === "string" && error.status < 500) return body as { error: string };
    return { error: "서버가 처리하지 못했어요. 잠시 후 다시 시도해 주세요." };
  }
  return { error: "서버에 연결하지 못했어요. 연결을 확인해 주세요." };
}

const control = "w-full border border-gray-300 rounded-lg px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-teal-500";
const chip = (on: boolean) =>
  `px-3 py-1 rounded-full text-sm border transition-colors ${on ? "bg-teal-600 text-white border-teal-600" : "bg-white text-gray-600 border-gray-300 hover:border-teal-400"}`;

export default function ProgramFields({ form, onChange, invalid }: {
  form: FormState;
  onChange: (form: FormState) => void;
  /** The field the server refused, and why. */
  invalid: { field?: string; error: string } | null;
}) {
  const problem = (field: string) => invalid?.field === field
    && <span id={`${field}-error`} className="mt-1 block text-sm font-normal text-red-600">{invalid.error}</span>;
  const input = (field: string) => ({
    name: field,
    value: form.text[field],
    className: control,
    "aria-invalid": invalid?.field === field || undefined,
    "aria-describedby": invalid?.field === field ? `${field}-error` : undefined,
    onChange: (e: React.ChangeEvent<HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>) =>
      onChange({ ...form, text: { ...form.text, [field]: e.target.value } }),
  });
  const label = (field: string, box: React.ReactNode, suffix = "") => (
    <label className="block text-sm font-medium text-gray-700">
      <span className="mb-1 block">{fieldName(field)}{suffix}</span>
      {box}
      {problem(field)}
    </label>
  );
  // A legacy free-text type stays selectable until the admin picks a canonical key.
  const type = form.text.program_type;
  const legacyType = type && !PROGRAM_TYPES.some(t => t.value === type) ? type : null;

  const regions = form.regions;
  const nationwide = regions !== null && (regions.length === 0 || regions.some(r => regionLabel(r) === "전국"));
  // Stored values without a button of their own stay visible and removable.
  const others = (regions ?? []).filter(r => !(r in DISTRICT_REGION_LABELS) && regionLabel(r) !== "전국");
  const setRegions = (next: string[] | null) => onChange({ ...form, regions: next });
  const toggle = (region: string) => {
    const next = regions?.includes(region)
      ? regions.filter(r => r !== region)
      // A chosen region answers "unknown" and narrows nationwide.
      : [...(nationwide ? [] : (regions ?? []).filter(r => r !== "unknown")), region].sort();
    // Removing the last one leaves the region unknown: without any the
    // benefit would show everywhere.
    setRegions(next.length ? next : UNKNOWN);
  };

  return (
    <>
      {label("title", <input {...input("title")} required maxLength={300} />, " *")}
      {label("program_type", (
        <select {...input("program_type")}>
          {legacyType && <option value={legacyType}>{legacyType} (비표준 값, 유형을 다시 선택하세요)</option>}
          {PROGRAM_TYPES.map(t => <option key={t.value} value={t.value}>{t.label}</option>)}
        </select>
      ), " *")}
      {label("summary", <textarea {...input("summary")} rows={3} />)}
      {label("provider_name", <input {...input("provider_name")} />)}
      {label("official_url", <input {...input("official_url")} type="url" />)}
      <div className="grid grid-cols-3 gap-3">
        {["benefit_amount_monthly", "benefit_amount_semester", "benefit_amount_once"].map(field =>
          <div key={field}>{label(field, <input {...input(field)} type="number" min={0} />, " (원)")}</div>)}
      </div>
      <div className="grid grid-cols-2 gap-3">
        {["min_age", "max_age"].map(field =>
          <div key={field}>{label(field, <input {...input(field)} type="number" min={0} max={100} />)}</div>)}
      </div>
      <fieldset>
        <legend className="block text-sm font-medium text-gray-700 mb-2">지역</legend>
        <div className="flex flex-wrap gap-2">
          <button type="button" aria-pressed={nationwide} onClick={() => setRegions(nationwide ? UNKNOWN : [])} className={chip(nationwide)}>전국</button>
          {SIDO.map(([code, name]) => {
            const on = !nationwide && !!regions?.includes(code);
            return <button type="button" key={code} aria-pressed={on} onClick={() => toggle(code)} className={chip(on)}>{name}</button>;
          })}
          {others.map(region =>
            <button type="button" key={region} aria-pressed onClick={() => toggle(region)} className={chip(true)}>{regionText(region)}</button>)}
        </div>
        {problem("regions")}
      </fieldset>
      {label("deadline_at", <input {...input("deadline_at")} type="datetime-local" />)}
      <div className="grid grid-cols-2 gap-3">
        {["application_start_at", "application_end_at"].map(field =>
          <div key={field}>{label(field, <input {...input(field)} type="datetime-local" />)}</div>)}
      </div>
    </>
  );
}
