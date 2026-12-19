import type { Signal } from 'kerfjs';

import {
  applyKnownActiveTicketExpiries,
  claimEtaPresentation,
  claimExpiryWakeDelay,
  isTicketActivelyWorkedOn,
  nextActiveTicketExpiry,
  nextClaimEtaTick,
  nextPhaseEstimateTick,
} from '../active-ticket-work';
import type { CheckoutTicketCounts, TicketRow as WireTicketRow } from '../api';
import { claimHolderName, readableClaimHolder } from '../claim-holder';
import type { LiveClaimNoticeProps } from '../components/active-claim';
import type { Project } from '../interactions/types';
import { entryOf } from '../record-entry';

/** Live application bindings the claim clock reads (HS2-K7SYHQ). */
export interface ClaimClockDependencies {
  projects: Signal<Project[]>;
  selectedProjectId: Signal<string>;
  ticketCountsByProject: Signal<Record<string, CheckoutTicketCounts>>;
  activeTicketCount: Signal<number>;
  projectTabClaimClock: Signal<number>;
  claimEtaClock: Signal<number>;
  projectTabTicketRows: (projectId: string) => WireTicketRow[];
  projectTicketCounts: (projectId: string) => CheckoutTicketCounts;
  /** Refresh one project tab after one of its leases lapsed. */
  refreshProjectTab: (project: Project) => Promise<void>;
}

/**
 * Owns the local live-claim clocks: the ETA countdown tick and the lease-expiry wake-up that
 * refreshes only the projects whose claims lapsed. Both are local timers that never poll
 * (HS2-XQMDQB); extracted from the application runtime (HS2-K7SYHQ).
 */
export function createClaimClockController(dependencies: ClaimClockDependencies) {
  const {
    projects,
    selectedProjectId,
    ticketCountsByProject,
    activeTicketCount,
    projectTabClaimClock,
    claimEtaClock,
    projectTabTicketRows,
    projectTicketCounts,
    refreshProjectTab,
  } = dependencies;
  let claimLeaseExpiryTimer: number | undefined;
  let claimEtaTimer: number | undefined;
  // Bumped by dispose() so a refresh that settles afterwards cannot re-arm a disposed clock (HS2-3T458H).
  let generation = 0;
  /** The inspector/reader header's live-claim notice, on the same local ETA clock as rows (HS2-QKNQXC). */
  function liveClaimNotice(ticket: WireTicketRow): LiveClaimNoticeProps | undefined {
    return claimNotice(ticket, claimEtaClock.value);
  }
  /** Re-render ETA countdowns while a live claim or testing phase has a future estimate; a local timer only (HS2-XQMDQB, HS2-YDGM04). */
  function scheduleClaimEtaTick() {
    if (claimEtaTimer !== undefined) window.clearTimeout(claimEtaTimer);
    claimEtaTimer = undefined;
    const now = Date.now(),
      rows = projects.value.flatMap((item) => projectTabTicketRows(item.id)),
      // Testing-phase countdowns share the claim ETA's local tick (HS2-YDGM04).
      delays = [nextClaimEtaTick(rows, now), nextPhaseEstimateTick(rows, now)].filter(
        (value): value is number => value !== undefined,
      ),
      delay = delays.length ? Math.min(...delays) : undefined;
    claimEtaClock.value = now;
    if (delay === undefined) return;
    claimEtaTimer = window.setTimeout(() => {
      claimEtaTimer = undefined;
      scheduleClaimEtaTick();
    }, delay);
  }
  function scheduleClaimLeaseExpiry() {
    scheduleClaimEtaTick();
    if (claimLeaseExpiryTimer !== undefined) window.clearTimeout(claimLeaseExpiryTimer);
    claimLeaseExpiryTimer = undefined;
    const now = Date.now(),
      openProjectRows = projects.value.flatMap((item) => projectTabTicketRows(item.id));
    projectTabClaimClock.value = now;
    activeTicketCount.value = projectTicketCounts(selectedProjectId.value).active;
    const next = nextActiveTicketExpiry(openProjectRows, now);
    if (next !== undefined) {
      const expiringProjects = projects.value.filter(
        (item) => nextActiveTicketExpiry(projectTabTicketRows(item.id), now) === next,
      );
      claimLeaseExpiryTimer = window.setTimeout(
        () => {
          claimLeaseExpiryTimer = undefined;
          const expiredAt = Date.now();
          // A clamped wake-up (far-future lease) arrives before anything expired: reschedule without refreshing.
          if (expiredAt < next) {
            scheduleClaimLeaseExpiry();
            return;
          }
          const adjusted = { ...ticketCountsByProject.value };
          for (const current of expiringProjects) {
            const counts = entryOf(adjusted, current.id);
            if (!counts) continue;
            adjusted[current.id] = applyKnownActiveTicketExpiries(
              counts,
              projectTabTicketRows(current.id),
              now,
              expiredAt,
            );
          }
          ticketCountsByProject.value = adjusted;
          projectTabClaimClock.value = expiredAt;
          const armedGeneration = generation;
          void Promise.allSettled(expiringProjects.map((current) => refreshProjectTab(current))).finally(() => {
            if (armedGeneration === generation) scheduleClaimLeaseExpiry();
          });
        },
        claimExpiryWakeDelay(next, now),
      );
    }
  }
  /**
   * Clear both local timers with the app lifetime (HS2-3T458H). A later schedule call restarts
   * the clock cleanly; a refresh still in flight at dispose time does not re-arm it.
   */
  function dispose() {
    generation += 1;
    if (claimEtaTimer !== undefined) window.clearTimeout(claimEtaTimer);
    if (claimLeaseExpiryTimer !== undefined) window.clearTimeout(claimLeaseExpiryTimer);
    claimEtaTimer = undefined;
    claimLeaseExpiryTimer = undefined;
  }
  return { liveClaimNotice, scheduleClaimEtaTick, scheduleClaimLeaseExpiry, dispose };
}

/**
 * The inspector/reader header's claim notice as of `now` (HS2-QKNQXC). HS2-ZR8B4N: a claim this machine lost shows
 * whatever the lease, naming the session that lost it and the new holder; a provisional live claim says so.
 */
export function claimNotice(ticket: WireTicketRow, now: number): LiveClaimNoticeProps | undefined {
  const standing = ticket.claim_standing;
  if (standing?.kind === 'lost')
    return {
      agentName: standing.worker,
      standing: {
        kind: 'lost',
        holder: readableClaimHolder(standing.holder),
        ...(standing.holder_confirmed === false ? { holderConfirmed: false } : {}),
      },
    };
  if (!isTicketActivelyWorkedOn(ticket, now)) return undefined;
  return {
    agentName: claimHolderName(ticket),
    eta: claimEtaPresentation(ticket, now),
    ...(standing?.kind === 'provisional' ? { standing: { kind: 'provisional' as const } } : {}),
  };
}
