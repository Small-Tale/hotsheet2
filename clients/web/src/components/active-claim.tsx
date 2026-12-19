import './live-claim-notice.css';

import { foregroundColorVar } from '@kerfjs/ui/css-values';
import { StateBanner } from '@kerfjs/ui/state-banner';

import type { ClaimEtaPresentation } from '../active-ticket-work';
import { ActiveClaimIndicator } from './active-claim-indicator';
import { ClaimEta } from './claim-eta';

export interface LiveClaimNoticeProps {
  /** Who holds the live claim (worker label, else worker id). */
  agentName: string;
  eta?: ClaimEtaPresentation;
  /**
   * HS2-ZR8B4N: `provisional` for a claim taken while the claim backend was unreachable, not confirmed and never
   * exclusive; `lost` for a claim this machine's `agentName` can no longer use.
   * HS2-92BV6R: `holderConfirmed: false` means no current holder can be named.
   */
  standing?: { kind: 'provisional' } | { kind: 'lost'; holder: string; holderConfirmed?: boolean };
}

function visibleClaimHolder(agentName: string): string {
  const generated = /^(codex|claude|opencode|antigravity)-[0-9A-HJKMNP-TV-Z]{26}$/i.exec(agentName)?.[1];
  if (generated) {
    const names: Record<string, string> = {
      codex: 'Codex',
      claude: 'Claude',
      opencode: 'OpenCode',
      antigravity: 'Antigravity',
    };
    return names[generated.toLowerCase()] ?? agentName;
  }
  const characters = Array.from(agentName);
  return characters.length > 22 ? `${characters.slice(0, 19).join('')}…` : agentName;
}

/** Header status line for a ticket someone is actively working on (HS2-QKNQXC). */
export function LiveClaimNotice({ agentName, eta, standing }: LiveClaimNoticeProps) {
  // HS2-ZR8B4N, HS2-92BV6R: name the losing worker and only a confirmed replacement holder.
  if (standing?.kind === 'lost') {
    const unconfirmed = standing.holderConfirmed === false;
    const label = unconfirmed
      ? `${agentName}'s claim on this ticket is no longer confirmed`
      : `${agentName} lost the claim on this ticket to ${standing.holder}`;
    return (
      <div class="live-claim-notice" data-component="live-claim-notice" data-claim-standing="lost" title={label}>
        <StateBanner
          title={
            unconfirmed
              ? `${visibleClaimHolder(agentName)} no longer has a confirmed claim.`
              : `${visibleClaimHolder(agentName)} lost this claim.`
          }
          detail={
            unconfirmed
              ? 'Stop work on this ticket. Ownership could not be confirmed after sync.'
              : `Another machine holds it now (${standing.holder}).`
          }
          copyLayout="stacked"
          tone="danger"
          urgency="status"
        />
      </div>
    );
  }
  // HS2-ZR8B4N: a provisional claim never reads as exclusive work.
  if (standing?.kind === 'provisional') {
    const label = `${agentName} holds a provisional claim on this ticket`;
    return (
      <div class="live-claim-notice" data-component="live-claim-notice" data-claim-standing="provisional" title={label}>
        <StateBanner
          title={`${visibleClaimHolder(agentName)} is working on this provisionally.`}
          detail="Not confirmed yet; another machine may hold it."
          tone="warning"
          urgency="status"
          icon={
            <ActiveClaimIndicator
              label={label}
              eta={eta}
              color={foregroundColorVar('--kui-state-banner-warning-foreground')}
            />
          }
          action={eta ? <ClaimEta eta={eta} /> : undefined}
        />
      </div>
    );
  }
  const label = `${agentName} is actively working on this ticket`;
  return (
    <div class="live-claim-notice" data-component="live-claim-notice" title={label}>
      <StateBanner
        title={`${visibleClaimHolder(agentName)} is working on this.`}
        tone="info"
        urgency="status"
        icon={
          <ActiveClaimIndicator
            label={label}
            eta={eta}
            color={foregroundColorVar('--kui-state-banner-info-foreground')}
          />
        }
        action={eta ? <ClaimEta eta={eta} /> : undefined}
      />
    </div>
  );
}
