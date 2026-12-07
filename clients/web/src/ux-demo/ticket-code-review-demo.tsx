import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketCodeReview } from '../components/ticket-code-review';
import type { DemoModule } from './demo-module';

export function TicketCodeReviewDemo() {
  return (
    <>
      <CatalogExample
        label="Configured — Disjoint Bundles"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview
          review={{
            difftool: 'Glassbox',
            truncated: false,
            summary: {
              files: { total: 9, docs: 2, tests: 3, source: 3, other: 1 },
              tests_added: 2,
              tests_modified: 1,
            },
            ranges: [
              { from: 'aaa1111', to: 'bbb2222', count: 2 },
              { from: 'ccc3333', to: 'ddd4444', count: 2 },
            ],
            commits: [
              {
                sha: 'eee5555',
                short_sha: 'eee5555',
                subject: 'HS2-DEMO: follow-up still in a worktree',
                committed_at: '2026-09-02T11:00:00Z',
                unmerged: { branch: 'worktree-review-follow-up', worktree: '/repo/.worktrees/review-follow-up' },
              },
              {
                sha: 'ddd4444',
                short_sha: 'ddd4444',
                subject: 'HS2-DEMO: complete the later review bundle',
                committed_at: '2026-09-02T10:00:00Z',
              },
              {
                sha: 'ccc3333',
                short_sha: 'ccc3333',
                subject: 'HS2-DEMO: begin the later review bundle',
                committed_at: '2026-09-02T09:00:00Z',
              },
              {
                sha: 'bbb2222',
                short_sha: 'bbb2222',
                subject: 'HS2-DEMO: complete the initial review bundle',
                committed_at: '2026-09-02T08:00:00Z',
              },
              {
                sha: 'aaa1111',
                short_sha: 'aaa1111',
                subject: 'HS2-DEMO: begin the initial review bundle',
                committed_at: '2026-09-02T07:00:00Z',
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample
        label="Remote Device"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview
          hostActionsAvailable={false}
          review={{
            difftool: 'Meld',
            truncated: false,
            ranges: [],
            commits: [
              {
                sha: 'bbb',
                short_sha: 'bbbbbbb',
                subject: 'HS2-DEMO: diff tool opens only on the host',
                committed_at: '2026-09-02T07:00:00Z',
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample
        label="Not Configured"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview
          review={{
            truncated: false,
            ranges: [],
            commits: [
              {
                sha: 'aaa',
                short_sha: 'aaaaaaa',
                subject: 'HS2-DEMO: readable without a tool',
                committed_at: '2026-09-02T07:00:00Z',
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample
        label="Empty"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview review={{ difftool: 'Meld', truncated: false, ranges: [], commits: [] }} />
      </CatalogExample>
      <CatalogExample
        label="Follow-Ups — Link Existing Ticket"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        {/* The Inspector's Follow-Ups header action opens the link dialog (HS2-MCGCPQ). */}
        <TicketCodeReview
          followUpLink={{ enabled: true }}
          review={{
            difftool: 'Meld',
            truncated: false,
            ranges: [],
            commits: [],
            follow_ups: [
              {
                target: { project_id: 'hotsheet2', connection_id: 'hs2-git', native_id: 'follow-up' },
                state: 'resolved',
                slug: 'HS2-8WG3W9',
                title: 'Measure render cost after the stability fix',
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample
        label="Follow-Ups — Unsupported Provider"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview
          followUpLink={{
            enabled: false,
            disabledReason: 'GitHub Issues tickets cannot record follow-up links. Only Hot Sheet Git tickets can.',
          }}
          review={{ difftool: 'Meld', truncated: false, ranges: [], commits: [] }}
        />
      </CatalogExample>
      <CatalogExample
        label="Loading / Error"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview loading message="The repository is temporarily unavailable." />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from ticket-metadata-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-code-review': { catalogExamples: true, Demo: TicketCodeReviewDemo },
  },
};
