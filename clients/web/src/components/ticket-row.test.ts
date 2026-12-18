import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import {
  getPriorityPresentation,
  normalizeTicketRowProps,
  TicketRow,
  ticketRowConfidence,
  ticketRowIndicator,
  type TicketRowProps,
} from './ticket-row';
import type { TicketSourceIdentity } from './ticket-source-icon';

describe('TicketRow', () => {
  it('HS2-W5GA81 gives a narrow list row a third title line and leaves cards at the Kerf default', () => {
    const ticket: TicketRowProps = {
      slug: 'API-16',
      title: 'A long title',
      status: 'not_started',
      priority: 'default',
      category: 'task',
      tags: [],
    };
    const list = String(TicketRow({ ...ticket, presentation: 'list' }));
    expect(list).toContain('data-title-lines="responsive"');
    const card = String(TicketRow({ ...ticket, presentation: 'column' }));
    expect(card).not.toContain('data-title-lines');
  });
  it('HS2-J89JC7 carries the orchestration line in list rows and column cards, each part only when known', () => {
    const ticket: TicketRowProps = {
      slug: 'API-15',
      title: 'Move API to the new toolchain',
      status: 'not_started',
      priority: 'default',
      category: 'task',
      tags: ['toolchain'],
      contextLine: {
        state: 'Waits for permission',
        stateTone: 'warning',
        placement: 'Build host · Codex',
        goal: 'LCH-3',
        goalTitle: 'Upgrade the build toolchain',
      },
    };
    for (const presentation of ['list', 'column'] as const) {
      const markup = String(TicketRow({ ...ticket, presentation }));
      expect(markup).toContain('data-row-context-line="true"');
      expect(markup).toMatch(/data-context-line-part="state"[^>]*>|data-tone="warning"/);
      expect(markup).toContain('Waits for permission');
      expect(markup).toContain('Build host · Codex');
      expect(markup).toContain('title="Goal LCH-3: Upgrade the build toolchain"');
      expect(markup).toContain('data-lucide="goal"');
      // The line follows the row's other metadata and sits before its tags.
      expect(markup.indexOf('data-row-context-line')).toBeLessThan(markup.indexOf('data-row-tags'));
    }
    const partial = String(TicketRow({ ...ticket, contextLine: { placement: 'This machine' } }));
    expect(partial).toContain('data-context-line-part="placement"');
    expect(partial).not.toContain('data-context-line-part="state"');
    expect(partial).not.toContain('data-context-line-part="goal"');
    expect(String(TicketRow({ ...ticket, contextLine: undefined }))).not.toContain('data-row-context-line');
  });
  it('HS2-J89JC7 gives the orchestration line its own full-width line that wraps at narrow card widths', () => {
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    const rule = /\.ticket-list-row__context-line \{([^}]*)\}/.exec(css)?.[1] ?? '';
    expect(rule).toContain('flex: 1 0 100%');
    expect(rule).toContain('min-width: 0');
    const markup = String(
      TicketRow({
        slug: 'WEB-30',
        title: 'Add the single sign-on login page',
        status: 'not_started',
        priority: 'high',
        category: 'feature',
        tags: [],
        presentation: 'column',
        contextLine: { state: 'Waits for your decision on LCH-1', placement: 'This machine · Claude', goal: 'LCH-1' },
      }),
    );
    // Long parts truncate inside their badges rather than widening a narrow card.
    expect(markup).toContain('data-wrap="true"');
    expect(markup.match(/data-truncate/g)?.length).toBeGreaterThanOrEqual(2);
  });
  it('shows the testing-phase estimate beside the phase chip in list rows and column cards (HS2-YDGM04)', () => {
    const ticket: TicketRowProps = {
      slug: 'HS2-PHASE',
      title: 'Phase estimate',
      status: 'started',
      startedPhase: 'final_testing',
      priority: 'default',
      category: 'task',
      tags: [],
      phaseEstimate: { kind: 'estimate', label: '~6m left', title: 'This phase typically takes about 12m' },
    };
    for (const presentation of ['list', 'column'] as const) {
      const markup = String(TicketRow({ ...ticket, presentation }));
      expect(markup).toContain('data-phase-estimate="estimate"');
      expect(markup).toContain('~6m left');
      expect(markup).toContain('data-lucide="timer"');
      expect(markup.indexOf('data-component="status-badge"')).toBeLessThan(markup.indexOf('data-phase-estimate'));
      const overrun = String(
        TicketRow({ ...ticket, presentation, phaseEstimate: { kind: 'overrun', label: 'Soon', title: '' } }),
      );
      expect(overrun).toContain('data-phase-estimate="overrun"');
      expect(overrun).toContain('>Soon<');
      // A stale estimate never renders once the ticket leaves Started or loses its phase.
      expect(String(TicketRow({ ...ticket, presentation, status: 'completed' }))).not.toContain('data-phase-estimate');
      expect(String(TicketRow({ ...ticket, presentation, startedPhase: undefined }))).not.toContain(
        'data-phase-estimate',
      );
    }
  });
  it('places the project source mark after the category in list and column cards', () => {
    const ticket: TicketRowProps = {
      slug: 'HS2-SOURCE',
      title: 'Source identity',
      status: 'started',
      priority: 'default',
      category: 'task',
      tags: [],
      source: { provider: 'github', name: 'Issues', color: '#3b82f6' },
    };
    for (const presentation of ['list', 'column'] as const) {
      const markup = String(TicketRow({ ...ticket, presentation }));
      expect(markup).toContain('data-provider="github"');
      expect(markup).toContain('style="color: #3b82f6"');
      expect(markup).toContain('fill="currentColor"');
      expect(markup.indexOf('task category')).toBeLessThan(markup.indexOf('data-provider="github"'));
      const singleSource = String(TicketRow({ ...ticket, presentation, showSourceIcon: false }));
      expect(singleSource).not.toContain('data-component="ticket-source-icon"');
      expect(singleSource).not.toContain('data-provider="github"');
    }
  });
  it('HS2-0SB96H keys the row by its qualified id beside the shared slug', () => {
    const ticket: TicketRowProps = {
      slug: 'HS2-SAME',
      title: 'Shared slug',
      status: 'not_started',
      priority: 'default',
      category: 'issue',
      tags: [],
    };
    const keyed = String(TicketRow({ ...ticket, qualifiedId: 'github:42' }));
    expect(keyed).toContain('data-ticket-key="github:42"');
    expect(keyed).toContain('data-ticket-slug="HS2-SAME"');
    expect(keyed).toContain('data-key="ticket:github:42"');
    // A row drawn without a qualified id keys by its slug.
    expect(String(TicketRow(ticket))).toContain('data-ticket-key="HS2-SAME"');
  });
  it('shows a compact GitHub issue number while retaining its canonical row identity', () => {
    const ticket: TicketRowProps = {
      slug: 'Small-Tale/hotsheet2#5',
      title: 'Ticket number',
      status: 'not_started',
      priority: 'default',
      category: 'issue',
      tags: [],
      source: { provider: 'github', name: 'GitHub Issues' },
    };
    for (const presentation of ['list', 'column'] as const) {
      const markup = String(TicketRow({ ...ticket, presentation, showSourceIcon: false }));
      expect(markup).toContain('class="ticket-list-row__slug">#5</span>');
      expect(markup).toContain('data-ticket-slug="Small-Tale/hotsheet2#5"');
      expect(markup).toContain('aria-label="Small-Tale/hotsheet2#5: Ticket number"');
    }
    expect(String(TicketRow({ ...ticket, source: { provider: 'gitlab', name: 'GitLab Issues' } }))).toContain(
      'class="ticket-list-row__slug">Small-Tale/hotsheet2#5</span>',
    );
  });
  it('distinguishes provisional Jira edits that need attention from queued edits', () => {
    const ticket: TicketRowProps = {
      slug: 'ENG-9',
      title: 'Local title',
      status: 'not_started',
      priority: 'default',
      category: 'task',
      tags: [],
      pendingOperationCount: 2,
      pendingSyncState: 'needs_attention',
    };
    const markup = String(TicketRow(ticket));
    expect(markup).toContain('data-state="needs_attention"');
    expect(markup).toContain('Sync needs attention (2)');
    expect(String(TicketRow({ ...ticket, pendingSyncState: 'queued' }))).toContain('Pending sync (2)');
  });
  it('normalizes fallbacks, tags, and boolean Defaults', () => {
    expect(
      normalizeTicketRowProps({
        slug: ' ',
        title: ' ',
        status: 'not_started',
        priority: 'default',
        category: ' ',
        tags: [' client ', '', ' ux '],
      }),
    ).toEqual({
      slug: 'HS2-UNKNOWN',
      title: 'Untitled ticket',
      status: 'not_started',
      priority: 'default',
      category: 'issue',
      categoryIcon: 'circle-alert',
      categoryColor: '#6b7280',
      tags: ['client', 'ux'],
      upNext: false,
      upNextEligible: true,
      selected: false,
      busy: false,
      blocked: false,
      needsReview: false,
      feedbackNeeded: false,
      agentName: 'AI',
      updatedLabel: 'Recently',
      presentation: 'list',
    });
  });

  it('renders feedback-needed and explicit review signals as the same needs-review state', () => {
    const base = {
      slug: 'HS2-FB',
      title: 'Needs a decision',
      status: 'started' as const,
      priority: 'default' as const,
      category: 'task',
      tags: [],
    };
    const without = String(TicketRow({ ...base }));
    expect(without).not.toContain('ticket-list-row__feedback');
    expect(without).not.toContain('Feedback needed');

    const withFlag = String(TicketRow({ ...base, feedbackNeeded: true }));
    expect(withFlag).toContain('ticket-list-row__feedback');
    expect(withFlag).toContain('circle-alert');
    expect(withFlag).toContain('Needs review');
    expect(withFlag).toContain('data-rail="pop"');
    expect(String(TicketRow({ ...base, needsReview: true }))).toContain('>Needs review<');
  });

  it('uses the picker defaults for API rows while preserving explicit no-icon categories', () => {
    const feature = String(
      TicketRow({
        slug: 'HS2-FEA',
        title: 'Feature row',
        status: 'started',
        priority: 'default',
        category: 'feature',
        tags: [],
      }),
    );
    expect(feature).toContain('data-lucide="sparkles"');
    expect(feature).not.toContain('>FEA<');
    const textOnly = String(
      TicketRow({
        slug: 'HS2-TEXT',
        title: 'Text row',
        status: 'started',
        priority: 'default',
        category: 'feature',
        categoryIcon: '',
        tags: [],
      }),
    );
    expect(textOnly).toContain('>FEA<');
  });

  it('reserves the indicator rail for special states in HS1 precedence order', () => {
    expect(ticketRowIndicator({})).toBeUndefined();
    expect(ticketRowIndicator({ upNext: true })).toBe('up-next');
    expect(ticketRowIndicator({ upNext: true, blocked: true })).toBe('blocked');
    expect(ticketRowIndicator({ upNext: true, blocked: true, needsReview: true })).toBe('needs-review');
    expect(ticketRowIndicator({ upNext: true, blocked: true, needsReview: true, feedbackNeeded: true })).toBe(
      'needs-review',
    );
  });

  it('uses one semantic color token for every Up Next presentation', () => {
    const tokenCss = readFileSync(resolve(import.meta.dirname, '../hot-sheet-tokens.css'), 'utf8');
    const rowCss = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    const inspectorCss = readFileSync(resolve(import.meta.dirname, 'ticket-inspector.css'), 'utf8');
    expect(tokenCss).toContain('--hs-ticket-state-up-next: var(--wa-color-warning-fill-loud)');
    expect(tokenCss).toContain('--hs-ticket-state-needs-review: #cb30e0');
    expect(rowCss).toContain('var(--hs-ticket-state-up-next)');
    // The inspector star takes the token through LucideIcon's color prop, not CSS (HS2-GQ57YW).
    expect(inspectorCss).not.toContain('--hs-ticket-state-up-next');
    expect(readFileSync(resolve(import.meta.dirname, 'ticket-inspector.tsx'), 'utf8')).toContain(
      "color={upNext ? foregroundColorVar('--hs-ticket-state-up-next') : undefined}",
    );
  });

  it('renders a live claim ETA as a progress ring with time left, or as Soon once overrun (HS2-XQMDQB)', () => {
    const base: TicketRowProps = {
      slug: 'HS2-ETA001',
      title: 'Estimated work',
      status: 'started',
      priority: 'default',
      category: 'task',
      tags: [],
      busy: true,
    };
    const estimate = String(
      TicketRow({
        ...base,
        claimEta: { kind: 'estimate', percent: 25, label: '~45m left', title: 'Estimated to finish 11:00' },
      }),
    );
    expect(estimate).toContain('data-claim-eta="estimate"');
    expect(estimate).toMatch(/data-component="progress-ring"[^>]*aria-valuenow="25"/);
    expect(estimate).not.toContain('data-component="loading-spinner"');
    expect(estimate.indexOf('ticket-list-row__claim')).toBeLessThan(estimate.indexOf('ticket-list-row__owner'));
    expect(estimate.indexOf('ticket-list-row__owner')).toBeLessThan(estimate.indexOf('data-claim-eta'));
    expect(estimate).toContain('~45m left');
    expect(estimate).toContain('title="Estimated to finish 11:00"');
    const overrun = String(
      TicketRow({ ...base, claimEta: { kind: 'overrun', label: 'Soon', title: 'Past its estimate' } }),
    );
    expect(overrun).toContain('data-claim-eta="overrun"');
    expect(overrun).not.toContain('data-component="progress-ring"');
    expect(overrun).toContain('data-component="loading-spinner"');
    expect(overrun).toContain('>Soon<');
    // No ETA without live work, even if a stale presentation is passed.
    expect(
      String(TicketRow({ ...base, busy: false, claimEta: { kind: 'overrun', label: 'Soon', title: '' } })),
    ).not.toContain('data-claim-eta');
  });

  it('marks a claim from another Hot Sheet server as remote in list rows and column cards (HS2-DQJPW0)', () => {
    const ticket: TicketRowProps = {
      slug: 'HS2-REMOTE',
      title: 'Remote work',
      status: 'started',
      priority: 'default',
      category: 'task',
      tags: [],
      busy: true,
      agentName: 'Remote server',
    };
    for (const presentation of ['list', 'column'] as const) {
      const remote = String(TicketRow({ ...ticket, presentation, remoteClaim: true }));
      expect(remote).toContain('data-claim-origin="remote"');
      expect(remote).toContain('data-lucide="cloud"');
      expect(remote).toContain('aria-label="Remote claim"');
      expect(remote).toContain('Remote server is actively working on this ticket');
      expect(remote).not.toContain('codex-');
      // A local claim keeps its worker name, and an idle ticket shows no owner at all.
      const local = String(TicketRow({ ...ticket, presentation, agentName: 'Worktree 2' }));
      expect(local).not.toContain('data-claim-origin');
      expect(local).toContain('title="Worktree 2"');
      const idle = String(TicketRow({ ...ticket, presentation, busy: false, remoteClaim: true }));
      expect(idle).not.toContain('data-claim-origin');
    }
  });

  it('marks a provisional claim and a lost claim distinctly from an exclusive one (HS2-ZR8B4N)', () => {
    const ticket: TicketRowProps = {
      slug: 'HS2-CLAIMS',
      title: 'Claimed work',
      status: 'started',
      priority: 'default',
      category: 'task',
      tags: [],
      busy: true,
      agentName: 'Worktree 2',
    };
    for (const presentation of ['list', 'column'] as const) {
      const exclusive = String(TicketRow({ ...ticket, presentation }));
      expect(exclusive).not.toContain('data-claim-standing');
      expect(exclusive).toContain('Worktree 2 is actively working on this ticket');
      const provisional = String(TicketRow({ ...ticket, presentation, claimStanding: 'provisional' }));
      expect(provisional).toContain('data-claim-standing="provisional"');
      expect(provisional).toContain('Provisional');
      expect(provisional).toContain('Worktree 2 is working on this ticket under a provisional claim');
      expect(provisional).not.toContain('is actively working');
      // A lost claim shows even when the new holder's claim is not active here.
      const lost = String(TicketRow({ ...ticket, presentation, busy: false, claimStanding: 'lost' }));
      expect(lost).toContain('data-claim-standing="lost"');
      expect(lost).toContain('Claim lost');
      // Without a live claim a provisional record shows nothing.
      expect(String(TicketRow({ ...ticket, presentation, busy: false, claimStanding: 'provisional' }))).not.toContain(
        'data-claim-standing',
      );
    }
  });

  it('keeps the full worker identity available when its visible row label is clipped (HS2-3H4Y31)', () => {
    const worker = 'codex-01M44ZE2BPEZKWTW49DCTATTPW';
    const row = String(
      TicketRow({
        slug: 'HS2-LONGID',
        title: 'Long worker identity',
        status: 'started',
        priority: 'default',
        category: 'task',
        tags: [],
        busy: true,
        agentName: worker,
      }),
    );
    expect(row).toContain(`class="ticket-list-row__owner" aria-label="${worker}" title="${worker}">${worker}</span>`);
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    expect(css).toContain('max-width: min(24ch, calc(100cqw - remify(30px)))');
    expect(css).toContain('text-overflow: ellipsis');
  });

  it('maps HS2 priorities onto the HS1 icon and color semantics', () => {
    expect(
      Object.fromEntries(
        (['urgent', 'high', 'default', 'low'] as const).map((priority) => {
          const presentation = getPriorityPresentation(priority);
          return [priority, [presentation.name, presentation.color]];
        }),
      ),
    ).toEqual({
      urgent: ['chevrons-up', 'var(--hs-priority-urgent)'],
      high: ['chevron-up', 'var(--hs-priority-high)'],
      default: ['minus', 'var(--hs-priority-default)'],
      low: ['chevron-down', 'var(--hs-priority-low)'],
    });
  });

  it('establishes an outer width container so its descendant can enter narrow presentation', () => {
    const markup = String(
      TicketRow({
        slug: 'HS2-WIDTH',
        title: 'Responsive row',
        status: 'started',
        priority: 'default',
        category: 'task',
        tags: [],
      }),
    );
    expect(markup).toContain('data-component="ticket-list-row-container"');
    expect(markup.indexOf('ticket-list-row-container')).toBeLessThan(markup.indexOf('data-component="summary-row"'));
  });

  it('HS2-J5ZESX renders the same internal identity layout in list rows and column cards', () => {
    const ticket = {
        slug: 'HS2-SAME',
        title: 'Shared layout',
        status: 'not_started' as const,
        priority: 'default' as const,
        category: 'bug',
        tags: ['client'],
        source: { provider: 'github', name: 'Issues', color: '#3b82f6' } satisfies TicketSourceIdentity,
      },
      identity = (markup: string) =>
        markup.slice(markup.indexOf('<span class="ticket-list-row__identity">'), markup.indexOf('</strong>'));
    const list = String(TicketRow({ ...ticket, presentation: 'list' })),
      column = String(TicketRow({ ...ticket, presentation: 'column' }));
    expect(identity(list)).toBe(identity(column));
    expect(identity(list)).toContain('ticket-list-row__identifier');
    for (const markup of [list, column]) {
      expect(markup).not.toContain('kui-summary-row__leading');
    }
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    expect(css).not.toContain('ticket-list-row__leading');
    expect(css).not.toMatch(/data-row-presentation='column'\] \.ticket-list-row__category/);
  });

  it('uses an explicit presentation variant for the title line limit', () => {
    const list = String(
      TicketRow({
        slug: 'HS2-LIST',
        title: 'List row',
        status: 'started',
        priority: 'default',
        category: 'task',
        tags: [],
      }),
    );
    const column = String(
      TicketRow({
        slug: 'HS2-COLUMN',
        title: 'Column row',
        status: 'started',
        priority: 'default',
        category: 'task',
        tags: [],
        presentation: 'column',
      }),
    );
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    expect(list).toContain('data-presentation="row"');
    expect(column).toContain('data-presentation="card"');
    // The board/column view groups cards by status, so the per-card status badge is redundant there and
    // is shown only in list presentation (HS2-RESZJP).
    expect(list).toContain('data-component="status-badge"');
    expect(column).not.toContain('data-component="status-badge"');
    expect(column.match(/ticket-list-row__category/g)).toHaveLength(2);
    expect(column.indexOf('ticket-list-row__identifier')).toBeGreaterThan(column.indexOf('ticket-list-row__identity'));
    expect(column.indexOf('ticket-list-row__category')).toBeGreaterThan(column.indexOf('ticket-list-row__identifier'));
    expect(column.indexOf('ticket-list-row__category')).toBeLessThan(column.indexOf('ticket-list-row__slug'));
    expect(list).toContain('data-component="summary-row"');
    expect(column).toContain('data-component="summary-row"');
    expect(list).toContain('draggable="true"');
    expect(column).toContain('draggable="true"');
    expect(css).not.toContain('.ticket-list-row:hover');
    expect(css).not.toContain('.ticket-list-row:focus-visible');
  });

  it('floats the updated time first in the identity flow so long titles can wrap beneath it', () => {
    const markup = String(
      TicketRow({
        slug: 'HS2-FLOW',
        title: 'A long title that flows beneath its timestamp',
        updatedLabel: 'Now',
        status: 'started',
        priority: 'default',
        category: 'task',
        tags: [],
      }),
    );
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    const titleStart = markup.indexOf('class="kui-summary-row__title"');
    const updated = markup.indexOf('class="kui-summary-row__trailing"');
    const identityStart = markup.indexOf('class="ticket-list-row__identity"');
    const slug = markup.indexOf('class="ticket-list-row__slug"');
    expect(identityStart).toBeGreaterThanOrEqual(0);
    expect(titleStart).toBeLessThan(updated);
    expect(updated).toBeLessThan(identityStart);
    expect(updated).toBeLessThan(slug);
    expect(css).not.toContain('ticket-list-row__updated');
  });

  it('shows a blocked pill immediately after status metadata', () => {
    const markup = String(
      TicketRow({
        slug: 'HS2-BLOCK',
        title: 'Blocked row',
        status: 'started',
        priority: 'high',
        category: 'bug',
        tags: [],
        blocked: true,
      }),
    );
    expect(markup).toContain('data-blocked-badge=');
    expect(markup.indexOf('data-component="status-badge"')).toBeLessThan(markup.indexOf('data-blocked-badge='));
  });

  it('shows an animated yellow activity indicator only for a live claim lease', () => {
    const inactive = String(
      TicketRow({
        slug: 'HS2-STARTED',
        title: 'Started but idle',
        status: 'started',
        startedPhase: 'final_testing',
        priority: 'default',
        category: 'task',
        tags: [],
        busy: false,
        agentName: 'Codex',
      }),
    );
    expect(inactive).not.toContain('ticket-list-row__claim');
    expect(inactive).not.toContain('ticket-list-row__owner');
    expect(inactive).toContain('Final testing');
    const column = String(
      TicketRow({
        slug: 'HS2-PHASE',
        title: 'Remote verification',
        status: 'started',
        startedPhase: 'final_testing',
        priority: 'default',
        category: 'task',
        tags: [],
        presentation: 'column',
      }),
    );
    expect(column).toContain('Final testing');
    expect(column).toContain('data-component="status-badge"');
    const unphasedColumn = String(
      TicketRow({
        slug: 'HS2-NOPHASE',
        title: 'Ordinary work',
        status: 'started',
        priority: 'default',
        category: 'task',
        tags: [],
        presentation: 'column',
      }),
    );
    expect(unphasedColumn).not.toContain('data-component="status-badge"');
    const active = String(
      TicketRow({
        slug: 'HS2-ACTIVE',
        title: 'Being edited',
        status: 'not_started',
        priority: 'default',
        category: 'task',
        tags: [],
        busy: true,
        agentName: 'Codex',
      }),
    );
    expect(active).toContain('aria-label="Codex is actively working on this ticket"');
    expect(active.indexOf('data-component="status-badge"')).toBeLessThan(active.indexOf('ticket-list-row__claim'));
    expect(active.indexOf('ticket-list-row__claim')).toBeLessThan(active.indexOf('ticket-list-row__owner'));
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    expect(active).toContain('data-component="loading-spinner"');
    expect(active).not.toContain('data-lucide="lock-keyhole"');
    expect(css).toContain('color: var(--hs-ticket-state-up-next)');
    expect(css).toContain('.ticket-list-row__claim');
    expect(css).not.toContain('ticket-active-work');
  });

  it('marks completed and verified rows for readable title-only completion styling', () => {
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    for (const status of ['completed', 'verified'] as const)
      expect(
        String(
          TicketRow({
            slug: 'HS2-DONE',
            title: 'Finished row',
            status,
            priority: 'default',
            category: 'task',
            tags: [],
          }),
        ),
      ).toContain(`data-status="${status}"`);
    expect(css).toContain("[data-status='completed']");
    expect(css).toContain("[data-status='verified']");
    expect(css).toContain('text-decoration: line-through');
  });

  it('quiets an AI-created summary with a regular-weight title and a bot glyph before its tags (HS2-9FPHWY)', () => {
    const ticket: TicketRowProps = {
      slug: 'HS2-AI',
      title: 'Agent filed',
      status: 'not_started',
      priority: 'default',
      category: 'task',
      tags: ['client'],
    };
    for (const presentation of ['list', 'column'] as const) {
      const human = String(TicketRow({ ...ticket, presentation }));
      expect(human).toContain('<strong class="ticket-list-row__title" title="Agent filed">Agent filed</strong>');
      expect(human).not.toContain('ticket-list-row__ai-creator');
      expect(human).not.toContain('data-lucide="bot"');

      const ai = String(TicketRow({ ...ticket, presentation, aiCreatorLabel: 'Created by AI (Claude)' }));
      expect(ai).toContain('<span class="ticket-list-row__title" title="Agent filed">Agent filed</span>');
      expect(ai).not.toContain('<strong');
      expect(ai).toContain(
        'class="ticket-list-row__ai-creator" role="img" aria-label="Created by AI (Claude)" title="Created by AI (Claude)"',
      );
      expect(ai).toContain('data-lucide="bot"');
      // The glyph leads the tags list inside it, so it wraps with the tags at narrow widths.
      expect(ai.indexOf('data-row-tags')).toBeLessThan(ai.indexOf('ticket-list-row__ai-creator'));
      expect(ai.indexOf('ticket-list-row__ai-creator')).toBeLessThan(ai.indexOf('>client<'));
      // A ticket without tags still shows the glyph on its metadata line.
      expect(String(TicketRow({ ...ticket, presentation, tags: [], aiCreatorLabel: 'Created by AI' }))).toContain(
        'aria-label="Created by AI"',
      );
    }
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    // The quiet glyph uses an existing gray token; the weight comes only from the title element.
    expect(css).toMatch(/\.ticket-list-row__ai-creator \{[^}]*color: var\(--wa-color-neutral-border-loud\);/u);
    expect(css).not.toMatch(/font-weight:\s*(?:normal|400|300)/u);
  });

  it('makes only an ordinary unselected AI row surface translucent (HS2-1NBJZH)', () => {
    const ticket: TicketRowProps = {
      slug: 'HS2-AI',
      title: 'Agent filed',
      status: 'not_started',
      priority: 'default',
      category: 'task',
      tags: [],
      aiCreatorLabel: 'Created by AI',
    };
    for (const presentation of ['list', 'column'] as const) {
      expect(String(TicketRow({ ...ticket, presentation }))).toContain('data-row-quiet-ai-surface="true"');
      for (const change of [
        { aiCreatorLabel: undefined },
        { selected: true },
        { upNext: true },
        { blocked: true },
        { needsReview: true },
        { feedbackNeeded: true },
        { cutPending: true },
      ]) {
        expect(String(TicketRow({ ...ticket, presentation, ...change }))).toContain(
          'data-row-quiet-ai-surface="false"',
        );
      }
    }
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    expect(css).toMatch(
      /\[data-row-quiet-ai-surface='true'\] \{[^}]*--kui-color-surface: color-mix\(in srgb, var\(--wa-color-surface-default\) 50%, transparent\);/u,
    );
    expect(css).not.toMatch(/\.ticket-row\[data-row-quiet-ai-surface='true'\] \{[^}]*opacity:/u);
  });

  it('keeps a selected cut row visibly pending while Kerf shows its selection', () => {
    const markup = String(
      TicketRow({
        slug: 'HS2-CUT',
        title: 'Pending move',
        status: 'started',
        priority: 'default',
        category: 'task',
        tags: [],
        selected: true,
        cutPending: true,
      }),
    );
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    expect(markup).toContain('data-row-cut-pending="true"');
    expect(markup).toContain('data-selected="true"');
    expect(markup).not.toContain('data-dimmed="true"');
    expect(css).toContain(".ticket-row[data-row-cut-pending='true']");
    expect(css).toContain('opacity: 0.5');
  });

  it('fills the Up Next star through LucideIcon appearance only while active (HS2-ZFFCHW)', () => {
    const star = (upNext: boolean) =>
      /<svg[^>]*data-lucide="star"[^>]*>/u.exec(
        String(
          TicketRow({
            slug: 'HS2-STAR',
            title: 'Star',
            status: 'started',
            priority: 'default',
            category: 'task',
            tags: [],
            upNext,
          }),
        ),
      )?.[0];
    expect(star(true)).toContain('fill="currentColor"');
    expect(star(false)).toContain('fill="none"');
  });

  it('keeps the Up Next star mounted but disabled with its provider reason (HS2-Y32T8A)', () => {
    const reason = 'GitLab issues tickets do not support Up Next.',
      star = (upNextDisabledReason?: string, presentation: 'list' | 'column' = 'list') =>
        /<button[^>]*data-action="toggle-row-up-next"[^>]*>/u.exec(
          String(
            TicketRow({
              slug: 'HS2-GL',
              title: 'GitLab issue',
              status: 'not_started',
              priority: 'default',
              category: 'task',
              tags: [],
              presentation,
              upNextDisabledReason,
            }),
          ),
        )?.[0] ?? '';
    for (const presentation of ['list', 'column'] as const) {
      expect(star(reason, presentation)).toContain(' disabled');
      expect(star(reason, presentation)).toContain(`title="${reason}"`);
      expect(star(reason, presentation)).toContain('aria-label="Add to Up Next"');
    }
    expect(star()).not.toContain(' disabled');
    expect(star()).toContain('title="Add to Up Next"');
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8');
    expect(css).toMatch(/\.ticket-list-row__up-next:disabled \{[^}]*cursor: not-allowed;/u);
    expect(css).toContain('.ticket-list-row__up-next:not(:disabled):hover');
  });

  it('offers Up Next only for not-started and started lifecycle states', () => {
    for (const status of ['not_started', 'started'] as const)
      expect(
        String(
          TicketRow({ slug: 'HS2-ACTIVE', title: 'Active', status, priority: 'default', category: 'task', tags: [] }),
        ),
      ).toContain('data-action="toggle-row-up-next"');
    for (const status of ['completed', 'verified', 'backlog'] as const)
      expect(
        String(
          TicketRow({
            slug: 'HS2-INACTIVE',
            title: 'Inactive',
            status,
            priority: 'default',
            category: 'task',
            tags: [],
          }),
        ),
      ).not.toContain('data-action="toggle-row-up-next"');
    expect(
      String(
        TicketRow({
          slug: 'HS2-ARCHIVE',
          title: 'Archive projection',
          status: 'not_started',
          upNextEligible: false,
          priority: 'default',
          category: 'task',
          tags: [],
        }),
      ),
    ).not.toContain('data-action="toggle-row-up-next"');
  });

  it('shows the compact confidence pill only on completed and verified summaries (HS2-A0Q6G6)', () => {
    const base: TicketRowProps = {
      slug: 'HS2-SCORE',
      title: 'Scored work',
      status: 'completed',
      priority: 'default',
      category: 'task',
      tags: ['client'],
      latestConfidence: 82,
    };
    for (const status of ['completed', 'verified'] as const) {
      for (const presentation of ['list', 'column'] as const) {
        const markup = String(TicketRow({ ...base, status, presentation }));
        expect(markup).toContain('data-confidence-badge="compact"');
        expect(markup).toContain('data-band="assumed"');
        expect(markup).toContain('aria-label="Confidence 82 percent"');
        expect(markup).toContain('data-lucide="gauge"');
        expect(markup).toContain('>82%<');
        // The labeled form stays in the inspector/reader header.
        expect(markup).not.toContain('Confidence 82%');
        // The pill sits with the other metadata pills, before the tags.
        expect(markup).toMatch(/kui-summary-row__metadata[\s\S]*confidence-badge[\s\S]*data-row-tags/u);
      }
    }
    for (const status of ['not_started', 'started', 'backlog'] as const) {
      expect(String(TicketRow({ ...base, status }))).not.toContain('confidence-badge');
    }
    expect(String(TicketRow({ ...base, latestConfidence: undefined }))).not.toContain('confidence-badge');
    expect(String(TicketRow({ ...base, latestConfidence: 0 }))).toContain('data-band="unverified"');
    expect(ticketRowConfidence({ status: 'verified', latestConfidence: 95 })).toBe(95);
    expect(ticketRowConfidence({ status: 'started', latestConfidence: 95 })).toBeUndefined();
  });
});

describe('ticket row layout cost (HS2-85Y420)', () => {
  it('keeps the ticket row from being a size container', () => {
    // A container per row restyled every row on each list width change in WebKit, making rail drags
    // choppy; Kerf's own per-row SummaryRow container is KF-5GWRVH.
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-row.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
    // A `container`/`container-type` declaration, not a selector such as `.ticket-list-row-container:has(`.
    expect(css).not.toMatch(/(?<![\w-])container(?:-type)?\s*:/);
  });
});
