import { cleanDocumentName } from '../documentName';

// Keep the public title off URL params. A deep link alone cannot attach,
// save a file, infer completion or supply a document name.
let pending: { owner: string; programId: string; name: string; until: number } | null = null;
export function receiptScreen(owner: string, programId: string, title?: string) {
  const name = cleanDocumentName(title ?? '', 50);
  pending = { owner, programId, name: name ? name + ' · 접수증' : '신청 접수증', until: Date.now() + 60000 };
  return { pathname: '/document-vault' as const, params: { receipt: '1', receiptProgram: programId } };
}
export function receiptName(owner: string, programId?: string) {
  const draft = pending;
  pending = null;
  return draft && draft.owner === owner && draft.programId === programId && draft.until > Date.now()
    ? draft.name
    : '신청 접수증';
}
