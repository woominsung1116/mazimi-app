import React from 'react';
import { useRouter } from 'expo-router';
import { useQuery } from '@tanstack/react-query';
import { EmptyState } from '@/components/FigmaUI';
import { api, ApiRequestError, displayTitle } from '@/lib/api';
import { deadlineLabel, deadlineTone, notOpenYet } from '@/lib/deadline';
import { NOT_FOUND_PROGRAM } from '@/lib/errorCopy';

/** 404: the programme takes no applications now, so asking again cannot help. */
export const isUnavailable = (error: unknown) => error instanceof ApiRequestError && error.status === 404;

/** Preparation and the assistant answer 404 for a programme that is not open. This says which it is, from the
 * programme's own state: not open yet (with the date), closed, or gone. `children`: shown when that state cannot be read or says open. */
export default function UnavailableProgram({ programId, children }: { programId: string; children: React.ReactNode }) {
  const router = useRouter();
  const program = useQuery({ queryKey: ['program', programId], queryFn: () => api.getProgram(programId), retry: false });
  if (program.data && (notOpenYet(program.data) || deadlineTone(program.data) === 'closed')) return <EmptyState title={deadlineLabel(program.data)} description={displayTitle(program.data)} action="혜택 상세 보기" onAction={() => router.replace(`/programs/${programId}`)} />;
  if (!program.data && isUnavailable(program.error)) return <EmptyState title={NOT_FOUND_PROGRAM} action="다른 혜택 보기" onAction={() => router.replace('/explore')} />;
  if (program.isLoading) return <EmptyState loading title="혜택을 불러오고 있어요" />;
  return <>{children}</>;
}
