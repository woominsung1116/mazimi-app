"use client";

import { useState } from "react";
import { useRouter } from "next/navigation";
import { adminApi, type CreateProgramInput } from "@/lib/api";
import { PROGRAM_TYPES } from "@/lib/displayLabels";
import ProgramFields, { changedFields, formOf, refusal, type FormState } from "../ProgramFields";

const EMPTY = formOf({});

export default function NewProgramPage() {
  const router = useRouter();
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<ReturnType<typeof refusal> | null>(null);
  const [form, setForm] = useState<FormState>(() => ({ ...EMPTY, text: { ...EMPTY.text, program_type: PROGRAM_TYPES[0].value } }));
  const [active, setActive] = useState(false);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSubmitting(true);
    setError(null);
    try {
      // Only what was filled in; the server reads a missing field as empty.
      await adminApi.createProgram({ ...changedFields(form, EMPTY), is_active: active } as CreateProgramInput);
      router.push("/admin/programs");
    } catch (failure) {
      setError(refusal(failure));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="max-w-2xl mx-auto space-y-6">
      <h1 className="text-xl font-bold text-gray-900">새 프로그램 등록</h1>
      <form onSubmit={handleSubmit} className="bg-white rounded-xl border border-gray-200 p-6 space-y-5 shadow-sm">
        <ProgramFields form={form} onChange={setForm} invalid={error} />

        <div className="flex items-center gap-2">
          <input type="checkbox" id="is_active" checked={active} onChange={(e) => setActive(e.target.checked)}
            className="w-4 h-4 text-teal-600 rounded border-gray-300 focus:ring-teal-500" />
          <label htmlFor="is_active" className="text-sm font-medium text-gray-700">즉시 활성화</label>
        </div>

        {error && <p role="alert" className="text-red-600 text-sm">{error.field ? "빨간 글이 있는 칸을 고쳐 주세요." : error.error}</p>}
        <div className="flex gap-3 pt-2">
          <button type="button" onClick={() => router.back()}
            className="flex-1 px-4 py-2 border border-gray-300 text-gray-700 text-sm font-medium rounded-lg hover:bg-gray-50 transition-colors">
            취소
          </button>
          <button type="submit" disabled={submitting}
            className="flex-1 px-4 py-2 bg-teal-600 text-white text-sm font-medium rounded-lg hover:bg-teal-700 disabled:opacity-50 transition-colors">
            {submitting ? "등록 중..." : "등록"}
          </button>
        </div>
      </form>
    </div>
  );
}
