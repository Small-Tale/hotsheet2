import { readFileSync } from 'node:fs';

import { describe, expect, it, vi } from 'vitest';

import {
  focusQuickTicketComposerTitle,
  QuickTicketComposer,
  quickTicketComposerClosing,
  quickTicketComposerPanel,
  showQuickTicketComposer,
  strandedNewTicketAttachments,
} from './quick-ticket-composer';
import { QuickTicketLauncher } from './quick-ticket-launcher';

const opened = vi.hoisted(() => [] as unknown[]);
vi.mock('@kerfjs/ui/surface-scaffold', async (original) => ({
  ...(await original<typeof import('@kerfjs/ui/surface-scaffold')>()),
  openDialog: (dialog: unknown) => {
    opened.push(dialog);
  },
}));

/** A stand-in for the composer's native dialog, with listeners the test can fire. */
function fakeComposerDialog(state: { open: boolean; modal?: boolean; controlled: 'true' | 'false' }) {
  const listeners = new Map<string, () => void>();
  const dialog = {
    get open() {
      return state.open;
    },
    isConnected: true,
    matches: (selector: string) => selector === ':modal' && state.modal === true,
    getAttribute: (name: string) => (name === 'data-controlled-open' ? state.controlled : null),
    addEventListener: vi.fn((type: string, listener: () => void) => listeners.set(type, listener)),
    removeEventListener: vi.fn((type: string) => listeners.delete(type)),
    fire: (type: string) => listeners.get(type)?.(),
  };
  return { dialog, root: { querySelector: () => dialog } as unknown as ParentNode };
}

describe('QuickTicketComposer', () => {
  it('HS2-Y32T8A disables the Up Next star, unpressed, for a source without Up Next', () => {
    const reason = 'Jira PROJ tickets do not support Up Next.',
      render = (props: Partial<Parameters<typeof QuickTicketComposer>[0]>) =>
        String(QuickTicketComposer({ expanded: true, ...props })),
      star = (props: Partial<Parameters<typeof QuickTicketComposer>[0]>) =>
        /<button[^>]*data-action="toggle-new-ticket-destination"[^>]*>/u.exec(render(props))?.[0] ?? '';
    const options = /<button[^>]*data-action="toggle-new-ticket-destination-options"[^>]*>/u.exec(
      render({ upNextDisabledReason: reason }),
    )?.[0];
    expect(options).toBeDefined();
    expect(options).not.toContain(' disabled');
    const disabled = star({ upNext: true, upNextDisabledReason: reason });
    expect(disabled).toContain(' disabled');
    expect(disabled).toContain('aria-pressed="false"');
    expect(disabled).toContain(`title="${reason}"`);
    // HS2-SMH0K5: the menu's Up Next choice is disabled with the same reason; Backlog stays available.
    const menuItem = (value: string) =>
      new RegExp(`<button[^>]*value="${value}"[^>]*>`, 'u').exec(render({ upNextDisabledReason: reason }))?.[0] ?? '';
    expect(menuItem('up-next')).toMatch(/aria-disabled="true"|\sdisabled/u);
    expect(menuItem('backlog')).not.toMatch(/aria-disabled="true"|\sdisabled/u);
    const enabled = star({ upNext: true });
    expect(enabled).not.toContain(' disabled');
    expect(enabled).toContain('aria-pressed="true"');
  });

  it('HS2-SMH0K5 replaces Add to Backlog with one Up Next or Backlog destination control', () => {
    const render = (props: Partial<Parameters<typeof QuickTicketComposer>[0]>) =>
        String(QuickTicketComposer({ expanded: true, ...props })),
      toggle = (markup: string) =>
        /<button[^>]*data-action="toggle-new-ticket-destination"[^>]*>[\s\S]*?<\/button>/u.exec(markup)?.[0] ?? '',
      checked = (markup: string, value: string) =>
        /aria-checked="(true|false)"/u.exec(
          new RegExp(`<button[^>]*value="${value}"[^>]*>`, 'u').exec(markup)?.[0] ?? '',
        )?.[1];
    const none = render({});
    expect(none).not.toContain('new-ticket-backlog');
    expect(none).not.toContain('Add to Backlog</');
    expect(toggle(none)).toContain('aria-pressed="false"');
    expect(toggle(none)).toContain('aria-label="Add new ticket to Up Next"');
    expect(toggle(none)).toContain('data-lucide="star"');
    expect(none).toContain('Choose Destination');
    // HS2-9A4ABT: the visible control is one Kerf split with a named icon toggle, outlined like the
    // category select beside it (HS2-BYSAKP).
    expect(none).toMatch(/data-component="split-button"[^>]*data-emphasis="secondary"[^>]*data-icon-only\b/u);
    expect(checked(none, 'up-next')).toBe('true');
    expect(checked(none, 'backlog')).toBe('false');

    const backlog = render({ backlog: true });
    expect(toggle(backlog)).toContain('aria-pressed="true"');
    expect(toggle(backlog)).toContain('aria-label="Remove new ticket from Backlog"');
    expect(toggle(backlog)).toContain('data-lucide="clock-3"');
    expect(checked(backlog, 'backlog')).toBe('true');
    expect(checked(backlog, 'up-next')).toBe('false');

    // Neither on: the toggle keeps showing the last chosen destination, unpressed.
    const lastBacklog = render({ lastDestination: 'backlog' });
    expect(toggle(lastBacklog)).toContain('aria-pressed="false"');
    expect(toggle(lastBacklog)).toContain('aria-label="Add new ticket to Backlog"');
    expect(toggle(lastBacklog)).toContain('data-lucide="clock-3"');

    // Creating locks the control with the rest of the form.
    expect(toggle(render({ submitting: true }))).toContain(' disabled');
    const options = (markup: string) =>
      /<button[^>]*data-action="toggle-new-ticket-destination-options"[^>]*>/u.exec(markup)?.[0] ?? '';
    expect(options(none)).toContain('aria-expanded="false"');
    expect(options(render({ destinationOptionsOpen: true }))).toContain('aria-expanded="true"');
    expect(options(render({ submitting: true }))).toContain(' disabled');
  });

  it('HS2-2Z11A5 identifies a follow-up source in the shared creation dialog', () => {
    const markup = String(QuickTicketComposer({ expanded: true, followUpSource: 'HS2-SOURCE' }));
    expect(markup).toContain('Create follow-up to HS2-SOURCE');
    expect(markup).toContain('data-action="create-ticket-form"');
  });
  it('HS2-QNKA3Z docks Cancel and Create ticket in the DialogSurface footer, bounded by the dynamic viewport', () => {
    const markup = String(
      QuickTicketComposer({
        expanded: true,
        sources: [
          { value: 'git-a', label: 'Synthetic git' },
          { value: 'github-b', label: 'Synthetic issues' },
        ],
      }),
    );
    const form = markup.slice(markup.indexOf('<form'), markup.indexOf('</form>'));
    const footer = markup.slice(markup.indexOf('kui-dialog-surface__footer'));
    // The actions and the source Select sit in the docked footer, never in the scrolling body form.
    expect(form).not.toMatch(/quick-ticket-composer__footer|type="submit"|new-ticket-source/);
    expect(footer).toContain('quick-ticket-composer__footer');
    expect(footer).toContain('name="new-ticket-source"');
    expect(footer).toMatch(/<button[^>]*data-dialog-close[^>]*>[\s\S]*?Cancel/);
    // The submit button joins the body form through its form attribute.
    expect(form).toContain('id="new-ticket-form"');
    expect(footer).toMatch(
      /<button[^>]*type="submit"[^>]*form="new-ticket-form"|<button[^>]*form="new-ticket-form"[^>]*type="submit"/,
    );
    const demo = String(QuickTicketComposer({ expanded: true, formId: 'demo-new-ticket-form' }));
    expect(demo).toContain('id="demo-new-ticket-form"');
    expect(demo).toContain('form="demo-new-ticket-form"');
    // The height cap is the dynamic viewport less both gutters, not the phone default's 80vh.
    expect(markup).toMatch(/<dialog[^>]*data-max-height/);
    // Closed, the dialog renders no footer either.
    expect(String(QuickTicketComposer({ expanded: false }))).not.toContain('quick-ticket-composer__footer');
  });
  it('HS2-3JR0ZH offers Minimize beside Close only while open, and not while creating', () => {
    const open = String(QuickTicketComposer({ expanded: true }));
    // HS2-CR912H: DialogSurface's header actions hold Minimize just before its own Close.
    expect(open).toMatch(
      /kui-dialog-surface__header-actions"><button[^>]*data-action="minimize-ticket-composer"[\s\S]*?<button[^>]*kui-dialog-surface__close/,
    );
    expect(open).toContain('aria-label="Minimize New Ticket"');
    expect(open).toContain('data-lucide="minus"');
    expect(String(QuickTicketComposer({ expanded: false }))).not.toContain('minimize-ticket-composer');
    const creating = String(QuickTicketComposer({ expanded: true, submitting: true }));
    expect(creating.slice(creating.indexOf('minimize-ticket-composer') - 300)).toMatch(/disabled/);
  });
  it('HS2-3JR0ZH finds the open composer panel and knows when it is closing', () => {
    // HS2-CR912H: the panel is the DialogSurface's own native dialog.
    const state = { open: true, controlled: 'false' as 'true' | 'false' },
      { dialog, root } = fakeComposerDialog(state);
    expect(quickTicketComposerPanel(root)).toBe(dialog);
    expect(quickTicketComposerPanel({ querySelector: () => null } as unknown as ParentNode)).toBeNull();
    // Still open while the app says closed: Kerf is running the exit motion.
    expect(quickTicketComposerClosing(root)).toBe(dialog);
    state.controlled = 'true';
    expect(quickTicketComposerClosing(root)).toBeNull();
    state.open = false;
    expect(quickTicketComposerPanel(root)).toBeNull();
    expect(quickTicketComposerClosing(root)).toBeNull();
  });
  it('HS2-Y4Y7V6 renders a follow-up with the standard new-ticket form and only a different title', () => {
    const form = (markup: string) =>
      markup.slice(markup.indexOf('<form'), markup.indexOf('</form>') + '</form>'.length);
    const standard = String(QuickTicketComposer({ expanded: true })),
      followUp = String(QuickTicketComposer({ expanded: true, followUpSource: 'HS2-SOURCE' }));
    // The title already names the source, so the body repeats nothing and the form layout is identical.
    expect(followUp).not.toContain('Follow-up to HS2-SOURCE');
    expect(form(followUp)).toBe(form(standard));
  });
  it('HS2-2QR67T preserves a newer composer focus intent and focuses each newly opened title', () => {
    const focused: string[] = [],
      details = {},
      category = {},
      launcher = {},
      document = { activeElement: launcher as object | null },
      composer = { contains: (element: object) => element === details || element === category },
      title = {
        ownerDocument: document,
        closest: () => composer,
        focus: (options: FocusOptions) => {
          expect(options).toEqual({ preventScroll: true });
          focused.push('title');
          document.activeElement = title;
        },
      },
      root = { querySelector: () => title } as unknown as ParentNode;
    expect(focusQuickTicketComposerTitle(root)).toBe(true);
    expect(document.activeElement).toBe(title);
    for (const control of [details, category]) {
      document.activeElement = control;
      expect(focusQuickTicketComposerTitle(root)).toBe(false);
      expect(document.activeElement).toBe(control);
    }
    // Closing/resetting returns focus to the launcher. A later opening can focus its title again.
    document.activeElement = launcher;
    expect(focusQuickTicketComposerTitle(root)).toBe(true);
    expect(focusQuickTicketComposerTitle(root)).toBe(true);
    document.activeElement = null;
    expect(focusQuickTicketComposerTitle(root)).toBe(true);
    expect(focused).toHaveLength(4);
    expect(focusQuickTicketComposerTitle({ querySelector: () => null } as unknown as ParentNode)).toBe(false);
  });

  it('gives the title the available width while keeping category compact', () => {
    const css = readFileSync(new URL('./quick-ticket-composer.css', import.meta.url), 'utf8');
    expect(css).not.toContain('--wa-space-');
    expect(css).toMatch(/\.quick-ticket-composer \{[^}]*padding: var\(--kui-space-m\)[^}]*gap: var\(--kui-space-m\)/);
    expect(css).toMatch(/__metadata \{[^}]*gap: var\(--kui-space-xs\)/);
    expect(css).toMatch(/__details \{[^}]*gap: var\(--kui-space-2xs\)/);
    expect(css).toMatch(
      /__attachment \{[^}]*padding: var\(--kui-space-2xs\) var\(--kui-space-xs\)[^}]*gap: var\(--kui-space-xs\)/,
    );
    // HS2-CR912H: DialogSurface owns the panel's width and viewport cap through public props.
    expect(css).not.toMatch(/quick-ticket-dialog|::part\(/);
    const shell = String(QuickTicketComposer({ expanded: true }));
    expect(shell).toContain('data-component="dialog-surface"');
    expect(shell).toMatch(/data-preferred-width=""[^>]*data-body-inset="none"[^>]*data-viewport-gutter=""/);
    expect(shell).toContain('data-body-inset="none"');
    expect(css).toContain('grid-template-columns: minmax(0, 1fr) minmax(remify(192px), remify(240px))');
    expect(css).toMatchSource(
      /@media \(max-width: remify\(608px\)\)[^{]*\{[^}]*\.quick-ticket-composer \{ grid-template-columns: 1fr/,
    );
    // HS2-Q7WJ6T: the form sits inside the dialog panel, so its base rule must not draw its own
    // border or box-shadow (that redundant brand-colored rounded border read as a stray outline
    // below the dialog title). The drag drop-target highlight keeps its own box-shadow ring.
    const baseRule = css.match(/\n\.quick-ticket-composer \{([^}]*)\}/)![1];
    expect(baseRule).not.toMatch(/(^|;|\s)border:/);
    expect(baseRule).not.toContain('box-shadow:');
    expect(css).toMatchSource(
      /\.quick-ticket-composer:is\(\[data-dragging="true"\], \[data-dragging-ticket="true"\]\) \{[^}]*box-shadow:/,
    );
  });
  it('has distinct collapsed, editable, and provider-disabled presentations', () => {
    const collapsed = String(QuickTicketLauncher());
    expect(collapsed).toContain('data-ticket-drop-action="duplicate"');
    expect(collapsed).toContain('data-action="expand-ticket-composer"');
    expect(collapsed).toContain('data-component="quick-ticket-composer-launcher"');
    expect(collapsed).toContain('data-new-ticket-drop-target="true"');
    expect(collapsed).toContain('New ticket…');
    expect(String(QuickTicketLauncher({ label: 'Ticket…' }))).toContain('Ticket…');
    expect(String(QuickTicketLauncher({ label: 'Ticket…' }))).not.toContain('New ticket…');
    // Size is a launcher prop a narrow heading picks, never a consumer override (HS2-8FS5BJ).
    expect(collapsed).toContain('class="quick-ticket-composer__launcher" data-size="default"');
    expect(String(QuickTicketLauncher({ size: 'compact' }))).toContain(
      'class="quick-ticket-composer__launcher" data-size="compact"',
    );
    // Kerf Button owns size and chrome; the shell owns the drop-state marker and ring.
    expect(collapsed).toMatch(/^<span class="quick-ticket-composer__launcher"/);
    expect(collapsed).toMatch(/<button[^>]*data-component="button"[^>]*data-tone="brand"/);
    expect(String(QuickTicketLauncher({ size: 'compact' }))).toContain('data-size="compact"');
    expect(collapsed).toContain('data-lucide="plus"');
    const launcherCss = readFileSync(new URL('./quick-ticket-composer.css', import.meta.url), 'utf8');
    expect(launcherCss).toMatch(/\.quick-ticket-composer__launcher:is\([^)]*data-dragging/);
    expect(launcherCss).not.toMatch(/\.kui-button|quick-ticket-composer__launcher[^\n]*button/);
    // HS2-CR912H: a closed native DialogSurface is already hidden and inert; it renders no form.
    const collapsedComposer = String(QuickTicketComposer({ expanded: false }));
    expect(collapsedComposer).toMatch(/^<dialog data-dialog-component="quick-ticket-composer"/);
    expect(collapsedComposer).toContain('data-controlled-open="false"');
    expect(collapsedComposer).not.toMatch(/<dialog[^>]* open[ >=]/);
    expect(collapsedComposer).not.toContain('data-action="create-ticket-form"');
    expect(collapsedComposer).not.toContain('minimize-ticket-composer');
    // Closing after a close request keeps the draft on screen through the exit motion, still closed.
    const closing = String(QuickTicketComposer({ expanded: false, closing: true, title: 'Kept draft' }));
    expect(closing).toContain('data-controlled-open="false"');
    expect(closing).toContain('data-action="create-ticket-form"');
    expect(closing).toContain('value="Kept draft"');
    expect(closing).toContain('data-action="minimize-ticket-composer"');
    const expanded = String(
      QuickTicketComposer({
        expanded: true,
        title: 'New work',
        details: 'Why this matters',
        category: 'bug',
        upNext: true,
        attachments: [{ id: 'proof', name: 'proof.png' }],
      }),
    );
    expect(expanded).toContain('data-ticket-drop-action="duplicate"');
    // HS2-CR912H: a native modal DialogSurface named by its title; the controlled-open pass opens it.
    expect(expanded).toMatch(/^<dialog data-dialog-component="quick-ticket-composer" data-key="quick-ticket-composer"/);
    expect(expanded).toContain('data-controlled-open="true"');
    expect(expanded).toContain('aria-label="Create ticket"');
    expect(expanded).toContain('<h2 class="kui-dialog-surface__title">Create ticket</h2>');
    expect(expanded).not.toMatch(/<dialog[^>]* open[ >=]/);
    expect(expanded).not.toContain('data-light-dismiss');
    expect(expanded).toContain('data-action="create-ticket-form"');
    expect(expanded).toContain('value="New work"');
    expect(expanded).toContain('data-lucide="bug"');
    expect(expanded).toContain('name="new-ticket-details" rows="1" data-morph-skip>Why this matters</textarea>');
    expect(expanded).toContain('data-action="toggle-new-ticket-destination"');
    expect(expanded).toContain('aria-pressed="true"');
    expect(expanded).toMatch(/data-lucide="star"[^>]*fill="currentColor"/);
    expect(String(QuickTicketComposer({ expanded: true, upNext: false }))).toMatch(
      /data-lucide="star"[^>]*fill="none"/,
    );
    expect(expanded).toContain('Browse attachments for new ticket');
    expect(expanded).toContain('Drop attachment files anywhere in this area or browse');
    expect(expanded).toContain('data-pending-attachment-id="proof"');
    expect(expanded).toMatch(
      /data-component="button"[^>]*data-icon-only=""[^>]*data-action="remove-new-ticket-attachment"/u,
    );
    expect(expanded).toContain('aria-label="Remove proof.png"');
    expect(expanded).toContain('data-component="file-picker-trigger"');
    // The attachment rows remove with a trash icon; the only X is DialogSurface's own Close.
    expect(expanded.match(/data-lucide="x"/g)).toHaveLength(1);
    expect(expanded).toMatch(/kui-dialog-surface__close[^>]*>\s*<svg data-lucide="x"/);
    expect(expanded).toContain('data-dialog-close=""');
    const disabled = String(
      QuickTicketComposer({
        expanded: true,
        canCreate: false,
        attachmentsEnabled: false,
        providerName: 'Read-only Jira',
      }),
    );
    expect(disabled).toContain('does not support creating tickets');
    expect(disabled).toContain('does not support attachments');
    expect(disabled).not.toContain('name="new-ticket-attachments"');
    expect(disabled).toContain('disabled');
  });

  it('HS2-CR912H opens the wanted-open DialogSurface modally once, so the browser remembers its trigger', () => {
    opened.length = 0;
    const state = { open: false, modal: false, controlled: 'false' as 'true' | 'false' },
      { dialog, root } = fakeComposerDialog(state);
    // Not wanted open yet (the render has not landed): leave it to the controlled-open pass.
    expect(showQuickTicketComposer(root)).toBe(false);
    state.controlled = 'true';
    expect(showQuickTicketComposer(root)).toBe(true);
    expect(opened).toEqual([dialog]);
    state.open = true;
    state.modal = true;
    expect(showQuickTicketComposer(root)).toBe(false);
    // Open without modality (a DOM move): openDialog restores the top layer.
    state.modal = false;
    expect(showQuickTicketComposer(root)).toBe(true);
    expect(opened).toEqual([dialog, dialog]);
    expect(showQuickTicketComposer({ querySelector: () => null } as unknown as ParentNode)).toBe(false);
    // Cancel asks Kerf to close through the shared close attribute.
    expect(String(QuickTicketComposer({ expanded: true }))).toMatch(
      /<button data-dialog-close=""[^>]*data-action="cancel-ticket-composer"/,
    );
  });

  it('keeps one-line details vertically resizable (auto-growing on touch) and places Up Next after category', () => {
    const css = readFileSync(new URL('./quick-ticket-composer.css', import.meta.url), 'utf8'),
      markup = String(QuickTicketComposer({ expanded: true }));
    expect(markup).toMatch(/new-ticket-category[\s\S]*toggle-new-ticket-destination[\s\S]*new-ticket-details/);
    expect(markup).toMatch(/name="new-ticket-details"[^>]*data-morph-skip/);
    expect(css).toMatch(
      /__details textarea \{[^}]*min-height: var\(--hs-new-ticket-details-sidebar-height, remify\(40px\)\);[^}]*resize: var\(--hotsheet-textarea-resize, vertical\)/,
    );
  });

  it('shows creation progress and attachment errors accessibly', () => {
    const markup = String(
      QuickTicketComposer({
        expanded: true,
        submitting: true,
        attachmentMessage: 'proof.png could not be read',
        attachmentError: true,
      }),
    );
    expect(markup).toContain('data-submitting="true"');
    expect(markup).toContain('Creating…');
    expect(markup).toContain('role="alert"');
    expect(markup).toContain('proof.png could not be read');
  });

  it('offers a ticket source Select only when several sources can create tickets (HS2-NZMJBJ)', () => {
    const single = String(
      QuickTicketComposer({
        expanded: true,
        providerName: 'HS2 git tickets',
        sources: [{ value: 'git-a', label: 'HS2 git tickets' }],
        source: 'git-a',
      }),
    );
    expect(single).toMatch(/data-component="text"[^>]*>Creating in HS2 git tickets<\/span>/u);
    expect(single).not.toContain('name="new-ticket-source"');
    const multiple = String(
      QuickTicketComposer({
        expanded: true,
        providerName: 'GitHub issues',
        sources: [
          { value: 'git-a', label: 'HS2 git tickets' },
          { value: 'github-b', label: 'GitHub issues' },
        ],
        source: 'github-b',
      }),
    );
    expect(multiple).toMatch(
      /class="kui-row quick-ticket-composer__source"[\s\S]*Creating in[\s\S]*name="new-ticket-source"/,
    );
    expect(multiple).toContain('aria-label="Ticket Source"');
    expect(multiple).toMatch(/<kui-select[^>]*name="new-ticket-source"[^>]*value="github-b"/);
    expect(multiple).toContain('HS2 git tickets');
    expect(multiple).not.toContain('>Creating in GitHub issues</span>');
    const submitting = String(
      QuickTicketComposer({
        expanded: true,
        submitting: true,
        sources: [
          { value: 'git-a', label: 'HS2 git tickets' },
          { value: 'github-b', label: 'GitHub issues' },
        ],
      }),
    );
    expect(submitting).toMatch(/<kui-select[^>]*name="new-ticket-source"[^>]*value="git-a"/);
    expect(submitting).toMatch(/<kui-select[^>]*name="new-ticket-source"[^>]*disabled/);
  });

  it('makes only a non-default destination prominent and names both sources (HS2-FXN0EZ)', () => {
    const sources = [
      { value: 'git-a', label: 'HS2 git tickets' },
      { value: 'github-b', label: 'GitHub issues' },
    ];
    const render = (source: string, providerName: string, sourceIsDefault: boolean) =>
      String(
        QuickTicketComposer({
          expanded: true,
          sources,
          source,
          providerName,
          defaultSourceName: 'HS2 git tickets',
          sourceIsDefault,
        }),
      );
    const defaultMarkup = render('git-a', 'HS2 git tickets', true);
    expect(defaultMarkup).not.toContain('quick-ticket-composer__source-warning');
    const alternate = render('github-b', 'GitHub issues', false);
    expect(alternate).toContain('class="quick-ticket-composer__source-warning"');
    expect(alternate).toMatch(/data-component="state-banner"[^>]*role="status"/);
    expect(alternate).toContain('Creating in GitHub issues');
    expect(alternate).toContain('This is not the default ticket source (HS2 git tickets).');
    expect(alternate).toContain('data-lucide="triangle-alert"');
    expect(alternate.indexOf('quick-ticket-composer__source-warning')).toBeLessThan(
      alternate.indexOf('name="new-ticket-title"'),
    );
    expect(render('git-a', 'HS2 git tickets', true)).not.toContain('quick-ticket-composer__source-warning');
  });

  it('blocks creation while attachment screening is still busy', () => {
    const markup = String(QuickTicketComposer({ expanded: true, busy: true }));
    expect(markup).toContain('Create ticket');
    expect(markup).not.toContain('Creating…');
    expect(markup.match(/disabled/g)).toHaveLength(1);
  });
  it('keeps staged files but blocks Create across an attachment-less source switch and back (HS2-8HHHK3)', () => {
    expect(strandedNewTicketAttachments(0, true)).toBe(false);
    expect(strandedNewTicketAttachments(2, true)).toBe(false);
    expect(strandedNewTicketAttachments(0, false)).toBe(false);
    expect(strandedNewTicketAttachments(1, false)).toBe(true);
    const sources = [
        { value: 'git-a', label: 'HS2 git tickets' },
        { value: 'github-b', label: 'GitHub issues' },
      ],
      attachments = [
        { id: 'proof', name: 'proof.png' },
        { id: 'trace', name: 'trace.log' },
      ],
      render = (source: string, providerName: string, attachmentsEnabled: boolean, staged = attachments) =>
        String(
          QuickTicketComposer({
            expanded: true,
            title: 'Routed work',
            sources,
            source,
            providerName,
            attachments: staged,
            attachmentsEnabled,
          }),
        ),
      createDisabled = (markup: string) => /<button(?=[^>]*type="submit")(?=[^>]*disabled)/.test(markup);
    // Source A takes attachments: files are staged, the drop zone shows, and Create is enabled.
    const sourceA = render('git-a', 'HS2 git tickets', true);
    expect(sourceA).toContain('data-pending-attachment-id="proof"');
    expect(sourceA).toContain('data-pending-attachment-id="trace"');
    expect(sourceA).toContain('Drop attachment files anywhere in this area or browse');
    expect(sourceA).not.toContain('data-action="clear-new-ticket-attachments"');
    expect(sourceA).not.toContain('data-new-ticket-attachments-stranded');
    expect(createDisabled(sourceA)).toBe(false);
    // Source B cannot: the files stay listed, Create is blocked with an explanation, Remove all appears.
    const sourceB = render('github-b', 'GitHub issues', false);
    expect(sourceB).toContain('data-pending-attachment-id="proof"');
    expect(sourceB).toContain('data-pending-attachment-id="trace"');
    expect(sourceB).not.toContain('name="new-ticket-attachments"');
    expect(sourceB).toMatch(
      /data-new-ticket-attachments-stranded="true"[^>]*>GitHub issues does not support attachments\. Remove the 2 staged files or choose a source that supports attachments to create this ticket\./,
    );
    expect(sourceB).not.toContain('This ticket provider does not support attachments.');
    expect(sourceB).toMatch(
      /<button(?=[^>]*data-action="clear-new-ticket-attachments")(?=[^>]*data-tone="danger")[^>]*>[\s\S]*data-lucide="trash-2"[\s\S]*Remove All<\/span><\/button>/,
    );
    expect(createDisabled(sourceB)).toBe(true);
    expect(render('github-b', 'GitHub issues', false, attachments.slice(0, 1))).toContain('Remove the staged file or');
    // Back to source A: the same files are ready to create again and every B-only presentation is gone.
    const backToA = render('git-a', 'HS2 git tickets', true);
    expect(backToA).toBe(sourceA);
    // Removing the files on source B unblocks Create there and returns to the plain notice.
    const cleared = render('github-b', 'GitHub issues', false, []);
    expect(cleared).toContain('This ticket provider does not support attachments.');
    expect(cleared).not.toContain('data-action="clear-new-ticket-attachments"');
    expect(cleared).not.toContain('data-new-ticket-attachments-stranded');
    expect(createDisabled(cleared)).toBe(false);
    // While a create is in flight the Remove all control is disabled with the rest of the form.
    expect(
      String(QuickTicketComposer({ expanded: true, attachments, attachmentsEnabled: false, submitting: true })),
    ).toMatch(/data-action="clear-new-ticket-attachments"[^>]*disabled/);
  });
});
