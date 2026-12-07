import { CatalogExample } from '@kerfjs/ui/catalog';

import { OrchestrationDecisionsDialog } from '../components/orchestration-decisions-dialog';
import { OrchestrationInspector } from '../components/orchestration-inspector';
import { findTimelineItem } from '../orchestration-timeline-board';
import type { DemoModule } from './demo-module';
import {
  DEMO_SIGNED_OUT,
  demoCiGate,
  OrchestrationDemoSettings,
  orchestrationDemoSettings,
  resetOrchestrationDemo,
  runningTimeline,
} from './orchestration-demo';
import {
  DEMO_NOW,
  demoClock,
  demoContention,
  demoDecisions,
  demoIntegrator,
  demoRoles,
  demoSummary,
  demoTriggers,
} from './orchestration-fixtures';

/** The inspector of the selected card, in the state the settings choose. */
export function OrchestrationInspectorDemo() {
  const timeline = runningTimeline(),
    found = findTimelineItem(timeline, orchestrationDemoSettings.selected.value),
    basisReview = orchestrationDemoSettings.basisReview.value,
    milestoneSuccessor = findTimelineItem(timeline, 'step-9')?.item;
  return (
    <>
      <CatalogExample label="Selected Card" viewport={{ width: 'compact', height: 'app', frame: 'solid' }}>
        <OrchestrationInspector
          item={found?.item}
          timeline={timeline}
          busy={orchestrationDemoSettings.busy.value}
          clock={demoClock}
          details={{
            loading: false,
            ci: 'pending',
            gates: [
              demoCiGate(),
              // HS2-GD3NNK: a requested code review, in the review's own words.
              { kind: 'review', state: 'requested', provider: 'review', commit: '3f9c2a1d00' },
            ],
            validations: [
              {
                step_id: 'contract-check',
                check: 'profile',
                state: 'passed',
                at_ms: timeline.now_ms - 120_000,
                exit_code: 0,
                evidence: '4f2a91c',
              },
              {
                step_id: 'smoke',
                check: 'command',
                state: 'failed',
                reason: 'exit_code_mismatch',
                at_ms: timeline.now_ms - 60_000,
                exit_code: 1,
                evidence: '9c03be1',
              },
              { step_id: 'e2e-login', check: 'profile', state: 'skipped', reason: 'prerequisite_not_passed' },
            ],
            runRead: true,
            // HS2-65AD6J: the project's integrator for a card with a run.
            integrator: demoIntegrator(orchestrationDemoSettings.integrator.value),
            // HS2-9FS7YX: what the scheduler says of API-12 while it holds it back.
            held:
              orchestrationDemoSettings.selected.value === 'step-3' &&
              orchestrationDemoSettings.runCondition.value === 'held'
                ? {
                    standing: 'not_placed',
                    reason: 'never_joined',
                    detail: 'replacements_exhausted',
                    retry_at_ms: DEMO_NOW + 58 * 60_000,
                  }
                : undefined,
            // HS2-77SRHC, HS2-5GRXFN: DOC-9 is ready and waits for the VM someone holds.
            explanation:
              orchestrationDemoSettings.selected.value !== 'step-8'
                ? undefined
                : orchestrationDemoSettings.docWait.value === 'template_plan_not_accepted'
                  ? { standing: 'not_placed', reason: 'template_plan_not_accepted' }
                  : orchestrationDemoSettings.docWait.value === 'tool_signed_out'
                    ? {
                        // HS2-ZRPZJJ: Claude is signed out on this machine and on API's Build host.
                        standing: 'not_placed',
                        reason: 'no_tool_available',
                        detail: DEMO_SIGNED_OUT,
                        sites: [{ target_id: 'api', reason: 'no_tool_available', detail: DEMO_SIGNED_OUT }],
                      }
                    : orchestrationDemoSettings.docWait.value !== 'resource_held'
                      ? {
                          // HS2-747WQA: a pattern-only Models list on both of Docs's sites resolves to no model.
                          standing: 'not_placed',
                          reason: 'no_tool_available',
                          detail: orchestrationDemoSettings.docWait.value,
                          retry_at_ms: timeline.now_ms + 10 * 60_000,
                          sites: [{ target_id: 'api', reason: 'no_tool_available', detail: 'model_unresolved' }],
                        }
                      : {
                          standing: 'not_placed',
                          reason: 'resource_held',
                          retry_at_ms: timeline.now_ms + 40 * 60_000,
                          now_ms: timeline.now_ms,
                          due: {
                            due_on: '2026-11-14',
                            source: 'milestone',
                            time_zone: 'UTC',
                            at_ms: Date.UTC(2026, 10, 15) - 1,
                          },
                          resources: [
                            {
                              namespace: 'vm',
                              resource: 'macos-vm',
                              state: 'held',
                              expires_at_ms: timeline.now_ms + 40 * 60_000,
                            },
                          ],
                        },
            // HS2-0D60T8: DOC-7 was built ahead of WEB-33's CI, which failed.
            builtAhead:
              orchestrationDemoSettings.selected.value === 'step-5'
                ? {
                    state: 'at_risk',
                    depth: 1,
                    max_depth: 2,
                    recovery: basisReview ? undefined : 'rebase_onto_fix',
                    basis_review_required: basisReview,
                    held: true,
                    gates: [
                      {
                        target_id: basisReview ? '' : 'web',
                        connection_id: basisReview ? '' : 'web-tickets',
                        native_id: 'ticket-WEB-33',
                        commit: '3f9c2a1d00',
                        result: basisReview ? 'unknown' : 'red',
                      },
                    ],
                  }
                : undefined,
            reconciliation: {
              at_ms: timeline.now_ms - 120_000,
              disposition: 'continue',
              findings: [{ source: 'ci_run', verification: 'unverifiable', reason: 'provider_unreachable' }],
            },
            events: [
              // HS2-7NJN7S: a gate event says which gate and the state it entered.
              {
                at_ms: timeline.now_ms - 60_000,
                kind: 'gate',
                gate_state: 'pending',
                gate_kind: 'ci',
                source: 'target',
              },
              // HS2-N9BFHW: a reconciliation reads its disposition in words.
              { at_ms: timeline.now_ms - 120_000, kind: 'reconciled', reason: 'continue', source: 'orchestrator' },
              { at_ms: timeline.now_ms - 300_000, kind: 'session', reason: 'started', source: 'orchestrator' },
              { at_ms: timeline.now_ms - 300_000, kind: 'state', state: 'dispatched', source: 'orchestrator' },
            ],
          }}
        />
      </CatalogExample>
      {milestoneSuccessor && (
        <CatalogExample label="Waiting for Milestone Confirmation" viewport={{ width: 'compact', height: 'app' }}>
          <OrchestrationInspector
            item={{
              ...milestoneSuccessor,
              reasons: ['prerequisite_speculation_held'],
              waits_on: milestoneSuccessor.waits_on?.map((wait) => ({
                ...wait,
                reason: 'prerequisite_speculation_held',
              })),
            }}
            timeline={timeline}
            clock={demoClock}
            details={{ loading: false }}
          />
        </CatalogExample>
      )}
      <CatalogExample label="Nothing Selected: Overview" viewport={{ width: 'compact', height: 'app', frame: 'solid' }}>
        <OrchestrationInspector
          timeline={timeline}
          projectName="Launch"
          clock={demoClock}
          overview={{
            decisions: demoDecisions(),
            contention: demoContention(),
            summary: demoSummary(),
            roles: demoRoles(),
            // HS2-X3FZJE: the Triggers row, with the next scheduled run.
            triggers: demoTriggers(),
          }}
        />
      </CatalogExample>
      <CatalogExample label="No Timeline Yet" viewport={{ width: 'compact', height: 'app', frame: 'solid' }}>
        <OrchestrationInspector />
      </CatalogExample>
      {/* HS2-77SRHC: Show All Decisions… opens this dialog over the view; the catalog shows it in place. */}
      <CatalogExample label="Show All Decisions…" viewport={{ width: 'full' }}>
        <OrchestrationDecisionsDialog
          presentation="embedded"
          state={{ entries: demoDecisions().entries, more: true, loading: false }}
          timeline={timeline}
          clock={demoClock}
        />
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders; orchestration-demo.tsx wires the card actions (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: {
    'orchestration-inspector': {
      catalogExamples: true,
      Demo: OrchestrationInspectorDemo,
      Settings: OrchestrationDemoSettings,
      reset: resetOrchestrationDemo,
    },
  },
};
