import { Bug, ListChecks, Plus, Sparkles } from 'lucide';
import { describe, expect, it } from 'vitest';

import { defined } from '../test-defined';
import { AppShell } from './app-shell';
import { MinimizedTicketsControl, type MinimizedTicketSummary } from './minimized-tickets-control';

const reader = (
  id: string,
  slug: string,
  title: string,
  icon: MinimizedTicketSummary['icon'],
  draft?: string,
): MinimizedTicketSummary => ({
  id,
  kind: 'ticket-reader',
  label: slug,
  description: title,
  shortLabel: slug,
  icon,
  draft,
});

const tickets: MinimizedTicketSummary[] = [
  reader('frame-1', 'HS2-DEMO01', 'Keep reader drafts', { icon: Sparkles, name: 'sparkles' }, 'Unsent note'),
  reader('frame-2', 'HS2-START02', 'Retry a failed upload', { icon: Bug, name: 'bug' }, 'Reply in progress'),
  reader('frame-3', 'HS2-NEXT01', 'Show CI run duration', { icon: ListChecks, name: 'list-checks' }),
];
const composer: MinimizedTicketSummary = {
  id: 'new-ticket:project-a',
  kind: 'new-ticket',
  label: 'New ticket: Draft a release note',
  shortLabel: 'new ticket',
  icon: { icon: Plus, name: 'plus' },
  draft: 'Unsaved ticket',
};

describe('MinimizedTicketsControl (HS2-Q8WF64)', () => {
  it('renders nothing while no ticket is minimized', () => {
    expect(MinimizedTicketsControl({ tickets: [] })).toBeNull();
  });

  it('restores a single minimized ticket with one layers-2 button that names it and its draft', () => {
    const markup = String(MinimizedTicketsControl({ tickets: [defined(tickets[0])] }));
    expect(markup).toContain('data-component="toolbar-control-group"');
    expect(markup).toContain('data-action="restore-minimized-ticket"');
    expect(markup).toContain('data-minimized-item-id="frame-1"');
    expect(markup).toContain('data-minimized-tickets-control="single"');
    expect(markup).toContain('aria-label="Restore HS2-DEMO01 Keep reader drafts (Unsent note)"');
    expect(markup).toContain('data-lucide="layers-2"');
    expect(markup).not.toContain('square-stack');
    expect(markup).not.toContain('data-placement="corner"');
    expect(markup).not.toContain('role="menu"');
  });

  it('lists several minimized tickets in a menu with a corner count, draft badges, Restore All, and Close All…', () => {
    const markup = String(MinimizedTicketsControl({ tickets }));
    expect(markup).toContain('data-minimized-tickets-control="menu"');
    expect(markup).toContain('3 Minimized');
    expect(markup).toContain('data-placement="corner" aria-hidden="true">3</span>');
    expect(markup).toContain('Minimized');
    for (const ticket of tickets) {
      expect(markup).toContain(`data-minimized-item-id="${ticket.id}"`);
      expect(markup).toContain(ticket.label);
      expect(markup).toContain(ticket.description);
    }
    expect(markup.match(/data-action="restore-minimized-ticket"/g)).toHaveLength(3);
    expect(markup).toContain('>Unsent note</span>');
    expect(markup).toContain('>Reply in progress</span>');
    expect(markup).toContain('data-action="restore-all-minimized-tickets"');
    expect(markup).toContain('data-action="close-all-minimized-tickets"');
    expect(markup).toContain('Close All…');
    // Category icons lead each ticket row.
    expect(markup).toContain('data-lucide="sparkles"');
    expect(markup).toContain('data-lucide="bug"');
    expect(markup).toContain('data-lucide="list-checks"');
  });

  it('restores a lone minimized composer by its own name (HS2-3JR0ZH)', () => {
    const markup = String(MinimizedTicketsControl({ tickets: [composer] }));
    expect(markup).toContain('data-minimized-item-id="new-ticket:project-a"');
    expect(markup).toContain('data-minimized-kind="new-ticket"');
    expect(markup).toContain('aria-label="Restore New ticket: Draft a release note (Unsaved ticket)"');
    expect(markup).toContain('title="Restore new ticket"');
  });

  it('lists a minimized composer beside minimized readers with its plus icon and draft (HS2-3JR0ZH)', () => {
    const markup = String(MinimizedTicketsControl({ tickets: [defined(tickets[0]), composer] }));
    expect(markup).toContain('2 Minimized');
    expect(markup).toContain('New ticket: Draft a release note');
    expect(markup).toContain('data-minimized-kind="new-ticket"');
    expect(markup).toContain('data-minimized-kind="ticket-reader"');
    expect(markup).toContain('data-lucide="plus"');
    expect(markup).toContain('>Unsaved ticket</span>');
  });

  it("shows a reader's title as the row's second line and announces it with the draft (HS2-E7AR4S)", () => {
    const markup = String(MinimizedTicketsControl({ tickets }));
    const row = (id: string) => {
      const start = markup.lastIndexOf('<button', markup.indexOf(`data-minimized-item-id="${id}"`));
      return markup.slice(start, markup.indexOf('</button>', start));
    };
    // The slug stays the accessible name; the title and draft badge stay separate on screen.
    expect(row('frame-1')).toContain('aria-label="HS2-DEMO01"');
    expect(row('frame-1')).toContain('aria-description="Keep reader drafts, Unsent note"');
    expect(row('frame-1')).toContain('>Unsent note</span>');
    expect(row('frame-2')).toContain('aria-description="Retry a failed upload, Reply in progress"');
    // Without a draft the title alone is the description.
    expect(row('frame-3')).toContain('aria-label="HS2-NEXT01"');
    expect(row('frame-3')).toContain('aria-description="Show CI run duration"');
  });

  it('keeps composer and AI prompt rows on one line with their badges in the name (HS2-E7AR4S)', () => {
    const prompt: MinimizedTicketSummary = {
      id: 'question:k',
      kind: 'ai-prompt',
      label: 'Question · Claude',
      shortLabel: 'question from Claude',
      icon: { icon: Plus, name: 'plus' },
      draft: 'Needs answer',
      keepOnCloseAll: true,
    };
    const markup = String(MinimizedTicketsControl({ tickets: [composer, prompt] }));
    expect(markup).not.toContain('aria-description');
    expect(markup).toContain('New ticket: Draft a release note');
    expect(markup).toContain('>Needs answer</span>');
  });

  it('drops the ellipsis from Close All when no draft would be lost', () => {
    const markup = String(
      MinimizedTicketsControl({ tickets: tickets.map((ticket) => ({ ...ticket, draft: undefined })) }),
    );
    expect(markup).toContain('>Close All<');
    expect(markup).not.toContain('Close All…');
  });
});

describe('MinimizedTicketsControl across projects (HS2-G5AD9Z)', () => {
  const alpha = { label: 'Alpha', tickets: [defined(tickets[0]), composer] },
    beta = { label: 'Beta', tickets: [defined(tickets[2])] };

  it('renders nothing while no project has a minimized item', () => {
    expect(MinimizedTicketsControl({ groups: [] })).toBeNull();
    expect(MinimizedTicketsControl({ groups: [{ label: 'Alpha', tickets: [] }] })).toBeNull();
  });

  it("restores a single item with the same button, naming the item's project", () => {
    const markup = String(MinimizedTicketsControl({ groups: [{ label: 'Beta', tickets: [defined(tickets[0])] }] }));
    expect(markup).toContain('data-minimized-tickets-control="single"');
    expect(markup).toContain('data-action="restore-minimized-ticket"');
    expect(markup).toContain('aria-label="Restore HS2-DEMO01 Keep reader drafts in Beta (Unsent note)"');
    expect(markup).toContain('title="Restore HS2-DEMO01 in Beta"');
  });

  it('lists every project under its own heading, counting all items, without Restore All or Close All', () => {
    const markup = String(MinimizedTicketsControl({ groups: [alpha, beta] }));
    expect(markup).toContain('data-minimized-tickets-control="menu"');
    expect(markup).toContain('3 Minimized');
    expect(markup).toContain('data-placement="corner" aria-hidden="true">3</span>');
    const at = (text: string) => markup.indexOf(text);
    // Each heading precedes its own rows: Alpha's two, then Beta's one.
    expect(at('>Alpha<')).toBeGreaterThan(-1);
    expect(at('>Alpha<')).toBeLessThan(at('data-minimized-item-id="frame-1"'));
    expect(at('data-minimized-item-id="new-ticket:project-a"')).toBeLessThan(at('>Beta<'));
    expect(at('>Beta<')).toBeLessThan(at('data-minimized-item-id="frame-3"'));
    expect(markup.match(/data-action="restore-minimized-ticket"/g)).toHaveLength(3);
    expect(markup).toContain('>Unsent note</span>');
    expect(markup).not.toContain('restore-all-minimized-tickets');
    expect(markup).not.toContain('close-all-minimized-tickets');
  });
});

describe('AppShell minimized tickets placement (HS2-Q8WF64)', () => {
  const control = MinimizedTicketsControl({ tickets: [defined(tickets[0])] }) ?? undefined;
  const shell = (props: Partial<Parameters<typeof AppShell>[0]>) =>
    String(
      AppShell({
        tabs: [],
        header: 'head' as never,
        workspace: 'work' as never,
        terminalDrawer: 'drawer' as never,
        minimizedTickets: control,
        ...props,
      }),
    );

  it('joins the terminal drawer restore corner, before the drawer button, while the drawer is collapsed', () => {
    const markup = shell({ terminalDrawerVisible: false });
    const corner = markup.indexOf('aria-label="Terminal Drawer Controls"');
    expect(corner).toBeGreaterThan(-1);
    expect(markup.indexOf('data-minimized-tickets-control')).toBeGreaterThan(corner);
    expect(markup.indexOf('data-minimized-tickets-control')).toBeLessThan(markup.indexOf('Show Terminal Drawer'));
    expect(markup).not.toContain('role="toolbar" aria-label="Minimized"');
  });

  it('floats alone at the work area corner while the drawer is open or absent, and hides while it animates', () => {
    for (const markup of [shell({ terminalDrawerVisible: true }), shell({ terminalDrawer: undefined })]) {
      expect(markup).toContain(
        'data-position="bottom-end" data-placement="floating" role="toolbar" aria-label="Minimized"',
      );
      expect(markup.match(/data-minimized-tickets-control/g)).toHaveLength(1);
      expect(markup.indexOf('data-minimized-tickets-control')).toBeLessThan(markup.indexOf('</main>'));
    }
    expect(shell({ terminalDrawerVisible: true, terminalDrawerTransitioning: true })).not.toContain(
      'data-minimized-tickets-control',
    );
  });

  it('lists AI prompts as needing an answer, outside Close All (HS2-Y1MACR)', () => {
    const prompt: MinimizedTicketSummary = {
      id: 'question:k',
      kind: 'ai-prompt',
      label: 'Question · Claude',
      shortLabel: 'question from Claude',
      icon: { icon: Plus, name: 'plus' },
      draft: 'Needs answer',
      keepOnCloseAll: true,
    };
    const mixed = String(MinimizedTicketsControl({ tickets: [defined(tickets[2]), prompt] }));
    expect(mixed).toContain('2 Minimized');
    expect(mixed).toContain('Needs answer');
    // The prompt's badge is not a draft: Close All asks nothing.
    expect(mixed).toContain('>Close All<');
    expect(mixed).not.toContain('Close All…');
    const prompts = String(MinimizedTicketsControl({ tickets: [prompt, { ...prompt, id: 'permission:p:1' }] }));
    expect(prompts).toContain('Restore All');
    expect(prompts).not.toContain('Close All');
    expect(String(MinimizedTicketsControl({ tickets: [prompt] }))).toContain(
      'aria-label="Restore Question · Claude (Needs answer)"',
    );
  });

  it('floats alone on a cross-project page, which has no terminal drawer (HS2-G5AD9Z)', () => {
    const grouped = MinimizedTicketsControl({ groups: [{ label: 'Alpha', tickets }] }) ?? undefined;
    for (const mode of ['terminals', 'stats', 'systems'] as const) {
      const markup = shell({ mode, terminalDrawer: undefined, minimizedTickets: grouped });
      expect(markup).toContain(
        'data-position="bottom-end" data-placement="floating" role="toolbar" aria-label="Minimized"',
      );
      expect(markup).not.toContain('Terminal Drawer Controls');
    }
  });

  it('adds nothing when no ticket is minimized', () => {
    const markup = String(
      AppShell({ tabs: [], header: 'head' as never, workspace: 'work' as never, terminalDrawerVisible: true }),
    );
    expect(markup).not.toContain('Minimized');
  });
});
