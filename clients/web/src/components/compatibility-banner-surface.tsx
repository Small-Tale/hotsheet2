import type { CompatibilityAssessment } from '../compatibility';
import { isStaleSourceOnly } from '../source-stale-notice';
import { type ConnectionState, ConnectionStateBanner } from './connection-state-banner';

export function CompatibilityBannerSurface({
  assessment,
  revisionMismatchExplained = false,
}: {
  assessment?: CompatibilityAssessment;
  /**
   * The host already explained a compatible revision mismatch through its deferred-restart notice
   * (HS2-46BKH7), so the alert-toned "different build" banner would only duplicate it.
   */
  revisionMismatchExplained?: boolean;
}) {
  if (
    !assessment ||
    (assessment.kind === 'compatible' && (!assessment.revisionMismatch || revisionMismatchExplained)) ||
    // Newer local source alone is the informational SourceStaleNoticeBanner, not an alert (HS2-B84P1S).
    isStaleSourceOnly(assessment)
  )
    return null;
  const state: ConnectionState =
    assessment.kind === 'compatible'
      ? 'revision-mismatch'
      : assessment.kind === 'unknown'
        ? 'compatibility-unknown'
        : (assessment.kind.replaceAll('_', '-') as ConnectionState);
  const recovery =
    assessment.kind === 'server_too_old' && !assessment.canRestartServer
      ? ' Safe restart is unavailable because this server cannot verify that active work will be preserved.'
      : '';
  const revision = assessment.sourceStale
    ? ' The running server was built from older local source. Rebuild if needed, then restart it to pick up your latest build.'
    : assessment.revisionMismatch
      ? ' The protocol is compatible, but this detached server was built from another revision.'
      : '';
  return <ConnectionStateBanner state={state} detail={`${assessment.detail ?? ''}${recovery}${revision}`.trim()} />;
}
