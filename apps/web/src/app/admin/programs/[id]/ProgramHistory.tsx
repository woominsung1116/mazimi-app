import type { ProgramChange, ProgramCorrection } from "@/lib/api";
import { fieldName, valueText } from "../ProgramFields";

const ACTIONS: Record<string, string> = {
  create: "등록",
  edit: "수정",
  keep: "수정 유지",
  lift: "원본 값으로",
  publish: "활성화",
  hide: "비활성화",
  source_changed: "원본 바뀜",
  source_agreed: "원본과 같아짐",
  set_aside: "수정한 값 보류",
  ended: "기간이 되어 끝남",
};
const at = (iso: string) => new Date(iso).toLocaleString("ko-KR", { dateStyle: "medium", timeStyle: "short" });

/** The operator corrections in force and the last changes. */
export default function ProgramHistory({ corrections, changes, busy, onSettle }: {
  corrections: ProgramCorrection[];
  changes: ProgramChange[];
  busy: boolean;
  onSettle: (field: string, action: "keep" | "use_source", sourceValue: unknown) => void;
}) {
  if (!corrections.length && !changes.length) return null;
  const button = "rounded-lg border border-gray-300 bg-white px-3 py-1.5 text-sm text-gray-700 hover:bg-gray-50 disabled:opacity-50";
  return (
    <section className="space-y-4 rounded-xl border border-gray-200 bg-white p-6 text-sm">
      {corrections.length > 0 && (
        <div className="space-y-3">
          <h2 className="text-lg font-semibold">수정한 값</h2>
          {corrections.map(c => {
            const waiting = c.source_changed_at !== null;
            const source = waiting ? c.source_now : c.source_value;
            return (
              <div key={c.field} className={`space-y-2 rounded-lg border p-3 ${waiting ? "border-amber-300 bg-amber-50" : "border-gray-200"}`}>
                <p className="break-words font-medium">{fieldName(c.field)}: {valueText(c.field, c.value)}</p>
                <p className="break-words text-gray-600">
                  {c.set_aside ? "원본이 바뀌어 맞지 않아요. 지금은 원본 값을 써요. " : waiting && "원본이 바뀌었어요. "}
                  원본: {waiting && `${valueText(c.field, c.source_value)} → `}{valueText(c.field, source)}
                </p>
                <p className="text-xs text-gray-500">{[c.corrected_by, at(c.corrected_at), c.note].filter(Boolean).join(" · ")}</p>
                <div className="flex gap-2">
                  {waiting && <button type="button" disabled={busy} className={button} onClick={() => onSettle(c.field, "keep", source)}>{c.set_aside ? "수정한 값 쓰기" : "수정한 값 유지"}</button>}
                  <button type="button" disabled={busy} className={button} onClick={() => onSettle(c.field, "use_source", source)}>원본 값 쓰기</button>
                </div>
              </div>
            );
          })}
        </div>
      )}
      {changes.length > 0 && (
        <details>
          <summary className="cursor-pointer text-lg font-semibold">변경 기록</summary>
          <ul className="mt-3 divide-y divide-gray-100">
            {changes.map(c => (
              <li key={c.id} className="space-y-1 py-2">
                <p className="break-words">
                  {ACTIONS[c.action] ?? c.action}
                  {c.field && ` · ${fieldName(c.field)}: ${valueText(c.field, c.old_value)} → ${valueText(c.field, c.new_value)}`}
                </p>
                <p className="text-xs text-gray-500">{[at(c.changed_at), c.changed_by ?? "자동", c.note].filter(Boolean).join(" · ")}</p>
              </li>
            ))}
          </ul>
        </details>
      )}
    </section>
  );
}
