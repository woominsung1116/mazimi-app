"use client";

import { useEffect, useState } from "react";
import Link from "next/link";
import { useRouter, useParams } from "next/navigation";
import { adminApi, type AdminProgram, type UpdateProgramInput } from "@/lib/api";
import ProgramFields, { changedFields, fieldName, formOf, refusal, valueText, type FormState } from "../ProgramFields";
import ApplicationResources from './ApplicationResources';
import AiExtractionReview from './AiExtractionReview';
import ProgramHistory from './ProgramHistory';

const HIDDEN_WHY: Record<string, string> = {
  manual: "운영자가 숨겼어요.",
  duplicate: "같은 혜택이 있어 숨겨졌어요.",
  expired: "신청 기간이 끝나 숨겨졌어요.",
  source_removed: "원본에서 사라져 숨겨졌어요.",
  provider_withdrawn: "기관이 내려 숨겨졌어요.",
  source_invalid: "원본 값이 맞지 않아 숨겨졌어요.",
  source_unreadable: "원본을 읽지 못해 숨겨졌어요.",
};

export default function EditProgramPage() {
  const router = useRouter();
  const params = useParams();
  const id = params.id as string;

  // `program` is what the form was filled from: an edit is judged against it.
  const [program, setProgram] = useState<AdminProgram | null>(null);
  const [form, setForm] = useState<FormState | null>(null);
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ReturnType<typeof refusal> | null>(null);
  const [success, setSuccess] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    adminApi.getProgram(id).then(
      (loaded) => { if (live) { setProgram(loaded); setForm(formOf(loaded)); } },
      (failure) => { if (live) setError(refusal(failure)); },
    );
    return () => { live = false; };
  }, [id]);

  if (!program || !form) {
    return error
      ? <p role="alert" className="text-red-600 text-sm">{error.error}</p>
      : <p className="text-gray-500 text-sm">불러오는 중...</p>;
  }

  /** The server's newer copy, under the edits that are not saved yet. */
  const adopt = (next: AdminProgram) => {
    const edited = changedFields(form, formOf(program));
    const fresh = formOf(next);
    for (const field of Object.keys(edited)) {
      if (field === "regions") fresh.regions = form.regions;
      else fresh.text[field] = form.text[field];
    }
    setProgram(next);
    setForm(fresh);
  };

  const run = async (action: () => Promise<string>, refused?: (why: ReturnType<typeof refusal>) => void | Promise<void>) => {
    setBusy(true);
    setError(null);
    setSuccess(null);
    try {
      setSuccess(await action());
    } catch (failure) {
      const why = refusal(failure);
      setError(why);
      await refused?.(why);
    } finally {
      setBusy(false);
    }
  };

  const save = (e: React.FormEvent) => {
    e.preventDefault();
    const fields = changedFields(form, formOf(program));
    if (!Object.keys(fields).length) {
      setError(null);
      setSuccess("바뀐 내용이 없어요.");
      return;
    }
    const stored = program as unknown as Record<string, unknown>;
    const base = Object.fromEntries(Object.keys(fields).map(field => [field, stored[field] ?? null]));
    void run(async () => {
      const saved = await adminApi.updateProgram(id, { ...fields, base, note: note.trim() || undefined } as UpdateProgramInput);
      setProgram(saved);
      setForm(formOf(saved));
      setNote("");
      return "저장했어요.";
    }, ({ conflicts }) => {
      // The operator has now seen these values: saving again is their decision.
      if (conflicts) adopt({ ...program, ...Object.fromEntries(conflicts.map(c => [c.field, c.current])) });
    });
  };

  const publish = () => void run(async () => {
    const saved = await adminApi.setPublished(id, !program.is_active, program.retired_at);
    adopt(saved);
    return saved.is_active ? "활성화했어요." : "비활성화했어요.";
  }, ({ retired_at, retirement_reason }) => {
    if (retired_at !== undefined) adopt({ ...program, is_active: false, retired_at, retirement_reason: retirement_reason ?? null });
  });

  const settle = (field: string, action: "keep" | "use_source", sourceValue: unknown) => void run(async () => {
    adopt(await adminApi.settleCorrection(id, field, action, sourceValue));
    return action === "keep" ? "수정한 값을 유지해요." : "원본 값으로 바꿨어요.";
  }, () => adminApi.getProgram(id).then(adopt, () => {}));

  return (
    <div className="max-w-2xl mx-auto space-y-6">
      <div className="flex items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold text-gray-900">프로그램 편집</h1>
          {!program.is_active && program.retirement_reason && (
            <p className="mt-1 text-sm text-gray-500">{HIDDEN_WHY[program.retirement_reason] ?? program.retirement_reason}</p>
          )}
        </div>
        <button type="button" onClick={publish} disabled={busy}
          className={`shrink-0 px-4 py-2 text-sm font-medium rounded-lg transition-colors disabled:opacity-50 ${
            program.is_active
              ? "bg-red-100 text-red-700 hover:bg-red-200"
              : "bg-green-100 text-green-700 hover:bg-green-200"
          }`}>
          {program.is_active ? "비활성화" : "활성화"}
        </button>
      </div>

      {error && (
        <div role="alert" className="space-y-1 rounded-lg border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-700">
          <p>{error.field ? "빨간 글이 있는 칸을 고쳐 주세요." : error.error}</p>
          {error.conflicts?.map(({ field, seen, current }) => (
            <p key={field}>{fieldName(field)}: {valueText(field, seen)} → {valueText(field, current)}</p>
          ))}
          {error.conflicts && <p>확인한 뒤 다시 눌러 주세요.</p>}
          {error.duplicate_of && (
            <Link href={`/admin/programs/${error.duplicate_of.id}`} className="underline">{error.duplicate_of.title}</Link>
          )}
        </div>
      )}
      {success && <p role="status" className="text-green-700 text-sm">{success}</p>}

      <form onSubmit={save} className="bg-white rounded-xl border border-gray-200 p-6 space-y-5 shadow-sm">
        <fieldset disabled={busy} className="space-y-5">
          <ProgramFields form={form} onChange={setForm} invalid={error} />
        </fieldset>
        <label className="block text-sm font-medium text-gray-700">
          <span className="mb-1 block">수정 이유 (선택)</span>
          <input value={note} onChange={(e) => setNote(e.target.value)} maxLength={1000}
            className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-teal-500" />
        </label>
        <div className="flex gap-3 pt-2">
          <button type="button" onClick={() => router.push("/admin/programs")}
            className="flex-1 px-4 py-2 border border-gray-300 text-gray-700 text-sm font-medium rounded-lg hover:bg-gray-50 transition-colors">
            목록으로
          </button>
          <button type="submit" disabled={busy}
            className="flex-1 px-4 py-2 bg-teal-600 text-white text-sm font-medium rounded-lg hover:bg-teal-700 disabled:opacity-50 transition-colors">
            {busy ? "처리 중..." : "저장"}
          </button>
        </div>
      </form>
      <ProgramHistory corrections={program.corrections} changes={program.changes} busy={busy} onSettle={settle} />
      <ApplicationResources programId={id} />
      <AiExtractionReview programId={id} />
    </div>
  );
}
