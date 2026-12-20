export type BrowserProps = { embedded?: boolean; url: string; plan?:import('../lib/api').ApplicationPreparation; login?: string; information?: boolean; programId: string; source?: 'assistant' | 'apply_assistant'; onClose: () => void;
  loadRows?: () => Promise<import('../lib/formFill/fields').GuidedRow[]>;
  onReceipt?: () => void };
// On web, the existing guarded opener takes the user to the agency directly.
export default function ApplicationBrowser(_props: BrowserProps) { return null; }
