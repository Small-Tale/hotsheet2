import { ChangeEvidenceDialog } from './change-evidence-dialog';

export type ChangeEvidenceDialogProps = Parameters<typeof ChangeEvidenceDialog>[0];

export function ChangeEvidenceSurface({ evidence }: { evidence?: ChangeEvidenceDialogProps }) {
  return evidence ? <ChangeEvidenceDialog {...evidence} /> : null;
}
