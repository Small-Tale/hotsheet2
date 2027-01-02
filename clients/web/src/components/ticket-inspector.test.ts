import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { allFeaturesOn, featureSettings, resetFeatureSettings } from '../feature-areas';
import { recordTicketTitleClip, toggleTicketTitleExpanded } from '../ticket-title-disclosure';
import { TicketAttachments } from './ticket-attachments';
import { TicketInspector, ticketInspectorPanel } from './ticket-inspector';

// These tests exercise the features themselves, so every feature area is on (HS2-3GJZGG).
beforeEach(() => {
  featureSettings.value = allFeaturesOn();
});
afterEach(() => {
  resetFeatureSettings();
});

const base = {
  slug: 'HS2-TEST',
  title: 'Inspect this ticket',
  status: 'started' as const,
  priority: 'high' as const,
  category: 'feature',
  tags: ['client'],
  details: 'Readable details.',
};

describe('TicketInspector', () => {
  it('names where the person’s last note went with a status banner (HS2-XG3RP6)', () => {
    expect(String(TicketInspector({ ...base }))).not.toContain('data-note-delivery');
    const html = String(
      TicketInspector({
        ...base,
        noteDelivery: { title: 'Sent to Claude 2', detail: 'It last worked on this ticket.' },
      }),
    );
    expect(html).toContain('data-note-delivery');
    expect(html).toContain('Sent to Claude 2');
    expect(html).toContain('It last worked on this ticket.');
    expect(html).toContain('data-lucide="message-square-share"');
    // The same notice in the reader presentation.
    expect(
      String(
        TicketInspector({ ...base, presentation: 'reader', noteDelivery: { title: 'Queued for Codex', detail: '' } }),
      ),
    ).toContain('Queued for Codex');
  });

  it('shows advisory conflicts and provisional work through the shipped inspector (HS2-2MZWZT)', () => {
    const status = {
      projection: {
        claims: [
          { worker: 'worker-one', operation_id: 'one', expires_unix_ms: 1 },
          { worker: 'worker-two', operation_id: 'two', expires_unix_ms: 1 },
        ],
        conflicted: true,
        invalid_markers: 0,
      },
      provisional: true,
      remote_verified: true,
      automatic_handoff_safe: false,
      pending_operation_ids: ['one'],
      pending_operations: [{ operation_id: 'one', state: 'needs_attention' as const }],
    };
    const conflict = String(
      TicketInspector({
        ...base,
        advisoryClaim: {
          status,
          loading: false,
          busy: false,
          worker: 'worker-one',
          operationId: 'one',
        },
      }),
    );
    expect(conflict).toContain('Overlapping advisory claims');
    expect(conflict).toContain('The local claim needs review');
    expect(conflict).toContain('Local intent is pending provider confirmation');
    expect(conflict).toContain('Automatic handoff is paused');
    expect(conflict).not.toContain('data-action="advisory-claim"');
    expect(conflict).toContain('data-action="advisory-refresh"');
    const unavailable = String(
      TicketInspector({
        ...base,
        advisoryClaim: {
          loading: false,
          busy: false,
          error: 'Provider unavailable',
          worker: 'worker-one',
        },
      }),
    );
    expect(unavailable).toContain('Advisory claim state unavailable');
    expect(unavailable).not.toContain('data-action="advisory-release"');
  });
  it('offers a provisional claim only when the provider is typed unreachable (HS2-315TEM)', () => {
    const notice = (unreachable: boolean, busy = false) =>
      String(
        TicketInspector({
          ...base,
          advisoryClaim: { loading: false, busy, error: 'Jira is unreachable', worker: 'worker-one', unreachable },
        }),
      );
    const offline = notice(true);
    expect(offline).toContain('Provider unreachable');
    expect(offline).toContain('Automatic handoff is paused');
    expect(offline).toContain('sent when the provider is reachable');
    expect(offline).toContain('Claim Provisionally');
    expect(offline).toContain('data-action="advisory-claim"');
    expect(notice(true, true)).not.toContain('data-action="advisory-claim"');
    const failClosed = notice(false);
    expect(failClosed).toContain('Advisory claim state unavailable');
    expect(failClosed).not.toContain('data-action="advisory-claim"');
  });
  it('renders the row-backed partial variant with placeholders for loaded-only content (HS2-15833W)', () => {
    const partial = { ...base, blockedReason: 'Waiting on review', contentLoading: true, details: '' };
    const info = String(TicketInspector({ ...partial, activeTab: 'info', notes: [] }));
    // The row summary renders as real values.
    expect(info).toContain('Inspect this ticket');
    expect(info).toContain('Waiting on review');
    expect(info).toContain('>client<');
    // Details and notes are placeholders, and the whole surface is inert while busy.
    expect(info).toContain('data-details-loading="true"');
    expect(info).not.toContain('Ticket details');
    expect(info).toContain('data-component="ticket-notes"');
    expect(info).toMatch(/data-component="ticket-inspector-header"[^>]*\binert\b/);
    expect(info).toMatch(/data-component="ticket-inspector-body"[^>]*aria-busy="true"/);
    expect(info).toMatch(/aria-label="Open Ticket Reader"[^>]*disabled/);
    for (const tab of ['timeline', 'code-review', 'attachments'] as const) {
      const markup = String(TicketInspector({ ...partial, activeTab: tab }));
      expect(markup).toContain(`data-component="ticket-inspector-section-loading" data-inspector-section="${tab}"`);
      expect(markup).not.toContain('data-component="ticket-attachments"');
      expect(markup).not.toContain('data-component="ticket-timeline"');
    }
    // Loaded: none of the partial markers remain.
    const loaded = String(TicketInspector({ ...base, activeTab: 'info' }));
    expect(loaded).not.toContain('data-content-loading');
    expect(loaded).not.toContain('data-details-loading');
    expect(loaded).not.toMatch(/data-component="ticket-inspector-body"[^>]*\binert\b/);
  });
  it('shows the source mark beside the ticket number in the shared inspector toolbar', () => {
    const markup = String(
      TicketInspector({
        ...base,
        source: { provider: 'gitlab', name: 'GitLab issues', color: '#ef4444' },
      }),
    );
    expect(markup).toContain('data-provider="gitlab"');
    expect(markup).toContain('style="color: #ef4444"');
    expect(markup.indexOf('data-provider="gitlab"')).toBeLessThan(markup.indexOf('Copy ticket number HS2-TEST'));
  });
  it('shortens a GitHub issue in the toolbar without changing its copy target', () => {
    const markup = String(
      TicketInspector({
        ...base,
        slug: 'Small-Tale/hotsheet2#5',
        source: { provider: 'github', name: 'GitHub Issues' },
      }),
    );
    expect(markup).toContain('class="kui-toolbar-text__text" data-toolbar-text-title>#5</span>');
    expect(markup).toContain('data-ticket-slug="Small-Tale/hotsheet2#5"');
    expect(markup).toContain('aria-label="Copy ticket number Small-Tale/hotsheet2#5"');
  });
  it('shows Jira operation states with controls only when retry or discard is safe', () => {
    const markup = String(
      TicketInspector({
        ...base,
        pendingOperations: [
          {
            operation_id: 'stuck',
            connection_id: 'jira-eng',
            native_id: 'ENG-9',
            state: 'needs_attention',
            attempts: 3,
            next_attempt_at: 0,
            last_error: 'Credential expired',
          },
          {
            operation_id: 'sending',
            connection_id: 'jira-eng',
            native_id: 'ENG-9',
            state: 'sending',
            attempts: 1,
            next_attempt_at: 0,
          },
          {
            operation_id: 'done',
            connection_id: 'jira-eng',
            native_id: 'ENG-9',
            state: 'confirmed',
            attempts: 1,
            next_attempt_at: 0,
          },
        ],
      }),
    );
    expect(markup).toContain('Jira sync');
    expect(markup).toContain('Credential expired');
    expect(markup).toMatch(
      /<button(?=[^>]*data-action="retry-provider-outbox")(?=[^>]*data-connection-id="jira-eng")(?=[^>]*data-operation-id="stuck")/,
    );
    expect(markup).toMatch(
      /<button(?=[^>]*data-action="discard-provider-outbox")(?=[^>]*data-connection-id="jira-eng")(?=[^>]*data-operation-id="stuck")/,
    );
    expect(markup).not.toContain('data-operation-id="sending"');
    expect(markup).toContain('Confirmed by Jira');
  });
  it('caps static titles at three lines only on narrow screens', () => {
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-inspector.css'), 'utf8');
    expect(css).not.toContain('--wa-space-');
    expect(css).toMatch(/\.ticket-inspector__header \{[^}]*padding: 0;/);
    expect(css).toMatch(
      /\.ticket-inspector__title \{[^}]*margin: var\(--kui-space-2xs\) var\(--kui-space-m\) var\(--kui-space-m\)/,
    );
    // Header notices share one slot margin; Kerf StateBanner owns their chrome (HS2-MMHS28).
    expect(css).toMatch(/\.ticket-inspector__notice \{[^}]*margin-bottom: var\(--kui-space-m\)/);
    expect(css).not.toMatch(/\.ticket-inspector__(feedback|close-outcome|confidence) \{/);
    const titleRule = css.match(/\.ticket-inspector__title \{([^}]*)\}/)?.[1] ?? '';
    expect(titleRule).toContain('overflow-wrap: anywhere');
    expect(titleRule).not.toContain('line-clamp');
    expect(css).toContain('@media (max-width: remify(640px))');
    expect(css).toMatch(/\[data-title-expanded='false'\] \.ticket-inspector__title \{[^}]*-webkit-line-clamp: 3/);
    expect(css).toMatch(/\.ticket-inspector__title-toggle \{[^}]*display: none/);
    const sidebar = String(TicketInspector({ ...base }));
    const reader = String(TicketInspector({ ...base, presentation: 'reader' }));
    expect(sidebar).toContain('data-presentation="sidebar" data-title-expanded="false"');
    expect(reader).toContain('data-presentation="reader" data-title-expanded="false"');
    expect(sidebar).toContain('data-action="toggle-ticket-title" aria-expanded="false">Show full title</button>');
  });

  it('keys the expanded title by ticket key, so two sources sharing a slug keep their own (HS2-XQH0MD)', () => {
    const slug = 'HS2-XQH0MD-SHARED';
    expect(toggleTicketTitleExpanded('beta:xqh0md', 'sidebar')).toBe(true);
    try {
      const alpha = String(TicketInspector({ ...base, slug, ticketKey: 'alpha:xqh0md' }));
      const beta = String(TicketInspector({ ...base, slug, ticketKey: 'beta:xqh0md' }));
      expect(alpha).toContain('data-ticket-key="alpha:xqh0md" data-presentation="sidebar" data-title-expanded="false"');
      expect(beta).toContain('data-ticket-key="beta:xqh0md" data-presentation="sidebar" data-title-expanded="true"');
      expect(beta).toContain('aria-expanded="true">Collapse title</button>');
      // Without a key the slug names the ticket, as before.
      expect(String(TicketInspector({ ...base, slug }))).toContain(`data-ticket-key="${slug}"`);
    } finally {
      toggleTicketTitleExpanded('beta:xqh0md', 'sidebar');
    }
  });

  it('re-emits the measured title clip so a render keeps the published flag (HS2-9NPDMF)', () => {
    const slug = 'HS2-9NPDMF-CLIP';
    // Unmeasured: no flag, so the title-clip wiring measures and publishes it.
    expect(String(TicketInspector({ ...base, slug, ticketKey: 'alpha:9npdmf' }))).not.toContain('data-title-clipped');
    recordTicketTitleClip('alpha:9npdmf', 'sidebar', true);
    recordTicketTitleClip('alpha:9npdmf', 'reader', false);
    const sidebar = String(TicketInspector({ ...base, slug, ticketKey: 'alpha:9npdmf' }));
    const reader = String(TicketInspector({ ...base, slug, ticketKey: 'alpha:9npdmf', presentation: 'reader' }));
    expect(sidebar).toContain('data-presentation="sidebar" data-title-expanded="false" data-title-clipped="true"');
    expect(reader).toContain('data-presentation="reader" data-title-expanded="false" data-title-clipped="false"');
    // Another source's ticket with the same slug keeps its own measurement.
    expect(String(TicketInspector({ ...base, slug, ticketKey: 'beta:9npdmf' }))).not.toContain('data-title-clipped');
    recordTicketTitleClip('alpha:9npdmf', 'sidebar', false);
    expect(String(TicketInspector({ ...base, slug, ticketKey: 'alpha:9npdmf' }))).toContain(
      'data-title-clipped="false"',
    );
  });

  it('styles only its own title and maps persisted editor heights onto child tokens (HS2-DYAR0S)', () => {
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-inspector.css'), 'utf8');
    // No descendant selector reaches a child's textarea or a bare h1.
    const selectors = css.replace(/\/\*[\s\S]*?\*\//g, '').match(/[^{}]+(?=\{)/g) ?? [];
    expect(selectors.filter((selector) => /\b(?:textarea|h1)\b/.test(selector))).toEqual([]);
    for (const presentation of ['sidebar', 'reader'] as const) {
      const rule =
        css.match(
          new RegExp(`\\.ticket-inspector__body\\[data-presentation='${presentation}'\\] \\{([^}]*)\\}`),
        )?.[1] ?? '';
      expect(rule).toContain(
        `--ticket-info-panel-blocked-reason-height: var(--hs-blocked-reason-${presentation}-height, auto);`,
      );
      expect(rule).toContain(`--note-card-editor-height: var(--hs-note-${presentation}-height, auto);`);
    }
    for (const [file, token] of [
      ['note-card.css', '--note-card-editor-height'],
      ['ticket-info-panel.css', '--ticket-info-panel-blocked-reason-height'],
    ] as const)
      expect(readFileSync(resolve(import.meta.dirname, file), 'utf8')).toContain(`height: var(${token}, auto);`);
    const sidebar = String(
      TicketInspector({
        ...base,
        canUpdate: true,
        detailsMode: 'write',
        detailsSourceSizing: { height: 132, finePointerResize: true },
      }),
    );
    expect(sidebar).toMatch(/<h1 class="ticket-inspector__title" data-action="edit-ticket-title" data-editable="true"/);
    expect(sidebar).toContain('data-source-autosize="false" data-source-resize="fine-pointer"');
    expect(sidebar).toContain('132px');
    const reader = String(TicketInspector({ ...base, presentation: 'reader' }));
    expect(reader).toContain('<h1 class="ticket-inspector__title ticket-inspector__title--reader"');
  });

  it('keeps the reader title typography while the title is being edited (HS2-R8M8HB)', () => {
    const editing = { ...base, canUpdate: true, titleEditing: true, titleDraft: 'Draft' };
    expect(String(TicketInspector(editing))).toContain(
      '<textarea class="ticket-inspector__title-input" name="ticket-title"',
    );
    expect(String(TicketInspector({ ...editing, presentation: 'reader' }))).toContain(
      '<textarea class="ticket-inspector__title-input ticket-inspector__title-input--reader" name="ticket-title"',
    );
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-inspector.css'), 'utf8');
    const rule = (selector: string) =>
      css.match(new RegExp(`\\n${selector.replace(/[.-]/g, '\\$&')} \\{([^}]*)\\}`))?.[1] ?? '';
    for (const declaration of ['max-width: remify(864px);', 'font-size: var(--wa-font-size-l);'])
      expect(rule('.ticket-inspector__title-input--reader')).toContain(declaration);
    expect(rule('.ticket-inspector__title--reader')).toContain('font-size: var(--wa-font-size-l);');
    expect(rule('.ticket-inspector__title-frame::after,\n.ticket-inspector__title-input')).toContain(
      'font-weight: var(--wa-font-weight-heading);',
    );
  });

  it('wraps and grows the title editor with its controlled draft instead of clipping one line (HS2-98ZVPE)', () => {
    const title = 'A long ticket title that wraps onto several lines in a narrow reader';
    for (const presentation of ['sidebar', 'reader'] as const) {
      const markup = String(
        TicketInspector({ ...base, canUpdate: true, titleEditing: true, titleDraft: title, presentation }),
      );
      const frame =
        presentation === 'reader'
          ? 'ticket-inspector__title-frame ticket-inspector__title-frame--reader'
          : 'ticket-inspector__title-frame';
      expect(markup).toContain(`<div class="${frame}" data-title-mirror="${title}">`);
      expect(markup).toMatch(
        new RegExp(`name="ticket-title" aria-label="Ticket Title" rows="1"[^>]*>${title}</textarea>`),
      );
      expect(markup).not.toContain('<input class="ticket-inspector__title-input"');
    }
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-inspector.css'), 'utf8');
    const rule = (selector: string) =>
      css.match(new RegExp(`\\n${selector.replace(/[.-]/g, '\\$&')} \\{([^}]*)\\}`))?.[1] ?? '';
    expect(rule('.ticket-inspector__title-frame')).toContain('display: grid;');
    expect(rule('.ticket-inspector__title-frame::after')).toContain("content: attr(data-title-mirror) ' ';");
    const shared = rule('.ticket-inspector__title-frame::after,\n.ticket-inspector__title-input');
    for (const declaration of ['grid-area: 1 / 1;', 'overflow-wrap: anywhere;', 'text-wrap-style: balance;'])
      expect(shared).toContain(declaration);
    const editorRule = css.match(/\n\.ticket-inspector__title-input \{([^}]*resize: none;[^}]*)\}/)?.[1] ?? '';
    for (const declaration of ['overflow: hidden;', 'height: 100%;']) expect(editorRule).toContain(declaration);
    // The focus ring marks keyboard focus only, so an unfocused editor never looks focused (HS2-2M5BBN).
    expect(editorRule).not.toContain('outline');
    expect(rule('.ticket-inspector__title-input:focus-visible')).toContain('outline: var(--wa-focus-ring);');
  });

  it('renders each public tab without changing ticket identity', () => {
    for (const tab of ['info', 'timeline', 'code-review', 'attachments'] as const) {
      const markup = String(TicketInspector({ ...base, activeTab: tab, collapseControl: true }));
      expect(markup).toContain('HS2-TEST');
      expect(markup).toContain('data-component="tab-bar"');
      expect(markup).toContain('data-tab-bar-id="ticket-inspector-sidebar-HS2-TEST"');
      expect(markup).toContain('data-tab-activation="automatic"');
      expect(markup).toContain('aria-label="Ticket Inspector Sections"');
      expect(markup).toMatch(
        new RegExp(
          `data-inspector-tab="${tab}"[^>]*data-component="tab-bar-item"[^>]*data-tab-id="${tab}"[^>]*data-selected="true"`,
        ),
      );
      // Icon-only tabs keep their name as the accessible name (Kerf beta.60 presentation).
      expect(markup).toMatch(
        new RegExp(
          `role="tab" aria-selected="true" aria-label="[^"]+"[^>]*data-action="set-inspector-tab" data-tab-id="${tab}" tabindex="0"`,
        ),
      );
      expect(markup).toContain('aria-label="Hide Ticket Inspector"');
      expect(markup).toContain('data-action="toggle-ticket-inspector"');
      expect(markup).toContain('data-lucide="panel-right-close"');
      expect(markup).toContain(
        'data-component="toolbar-text" data-size="small"><span class="kui-toolbar-text__text" data-toolbar-text-title>HS2-TEST',
      );
      expect(markup).toContain(
        'data-action="copy-ticket-slug" data-ticket-slug="HS2-TEST" aria-label="Copy ticket number HS2-TEST"',
      );
      expect(markup).toContain('data-appearance="borderless"');
      if (tab === 'info') {
        expect(markup.match(/class="kui-select__option"[^>]*data-value="feature"/g)).toHaveLength(1);
        expect(markup).toContain('data-component="ticket-notes"');
        expect(markup).toContain('data-component="markdown-preview"');
      }
      if (tab === 'code-review') expect(markup).toContain('data-lucide="message-square-code"');
    }
  });

  it('changes only the Code Review tab icon', () => {
    const markup = String(
      TicketInspector({
        ...base,
        activeTab: 'code-review',
        codeReview: {
          difftool: 'Glassbox',
          truncated: false,
          ranges: [],
          commits: [
            { sha: 'abcdef', short_sha: 'abcdef', subject: 'Review action', committed_at: '2026-09-02T08:00:00Z' },
          ],
        },
      }),
    );
    expect(markup).toContain('data-inspector-tab="code-review"');
    expect(markup).toContain('data-lucide="message-square-code"');
    expect(markup).toContain('ticket-code-review__graph');
    expect(markup).toContain('data-lucide="git-commit-horizontal"');
    expect(markup).toContain('data-lucide="external-link"');
  });

  it('HS2-2Z11A5 composes follow-up evidence in the live inspector tab', () => {
    const markup = String(
      TicketInspector({
        ...base,
        activeTab: 'code-review',
        codeReview: {
          truncated: false,
          ranges: [],
          commits: [],
          follow_ups: [
            {
              target: { project_id: 'project', connection_id: 'git', native_id: 'native' },
              state: 'resolved',
              slug: 'HS2-NEXT',
              title: 'Next work',
            },
          ],
        },
      }),
    );
    expect(markup).toContain('1 follow-up');
    expect(markup).toContain('data-target-id="@project/git:native"');
    expect(markup).toContain('Open follow-up HS2-NEXT: Next work');
  });

  it('places the ticket number in the leading toolbar slot for the sidebar and reader (HS2-9MCJ2B, HS2-FZ5HB2)', () => {
    const slugChild = 'class="ticket-inspector__slug"';
    const sidebar = String(TicketInspector({ ...base }));
    expect(sidebar).toContain(`kui-toolbar__leading" data-toolbar-zone="leading"><button type="button" ${slugChild}`);
    expect(sidebar).not.toContain(`kui-toolbar__center" data-toolbar-zone="center"><button type="button" ${slugChild}`);
    const reader = String(TicketInspector({ ...base, presentation: 'reader' }));
    expect(reader).toContain(`kui-toolbar__leading" data-toolbar-zone="leading"><button type="button" ${slugChild}`);
    expect(reader).not.toContain(`kui-toolbar__center" data-toolbar-zone="center"><button type="button" ${slugChild}`);
  });

  it('uses the same capability surface at reader scale with dialog close semantics', () => {
    const markup = String(
      TicketInspector({
        ...base,
        presentation: 'reader',
        notes: [{ id: 'one', kind: 'regular', author: 'Codex', time: 'Now', body: 'Done' }],
      }),
    );
    expect(markup).toContain('data-presentation="reader"');
    expect(markup).toContain('data-action="close-ticket-reader"');
    expect(markup).toContain('data-lucide="x"');
    expect(markup).toContain('data-lucide="a-large-small"');
    expect(markup).toContain('aria-label="Use large reader text size"');
    expect(markup).toMatch(
      /data-button-appearance="push"[^>]*data-single="true"[^>]*><button[^>]*data-action="toggle-reader-text-size"/,
    );
    const largeMarkup = String(TicketInspector({ ...base, presentation: 'reader', largeText: true }));
    expect(largeMarkup).toContain('aria-label="Use standard reader text size" aria-pressed="true"');
    expect(markup).toContain('data-component="note-card"');
    expect(markup).not.toContain('data-action="edit-ticket-reader"');
    expect(markup).toContain('data-action="edit-markdown"');
    expect(markup).toContain('data-edit-on-click="true"');
    expect(markup).not.toContain('data-action="edit-note"');
    expect(markup).toContain('data-tag-suggestions="ticket-tag-reader-hs2-test-suggestions"');
    expect(String(TicketInspector({ ...base }))).toContain(
      'data-tag-suggestions="ticket-tag-sidebar-hs2-test-suggestions"',
    );
    const editing = String(
      TicketInspector({
        ...base,
        presentation: 'reader',
        detailsMode: 'write',
        notes: [{ id: 'one', kind: 'regular', author: 'Codex', time: 'Now', body: 'Done' }],
      }),
    );
    expect(editing).toContain('name="markdown-source"');
    expect(editing).toContain('data-edit-on-click="true"');
  });

  it('names every non-duplicate close outcome in human language (HS2-N11T22)', () => {
    const outcome = (closeReason: 'not_planned' | 'obsolete' | 'works_as_designed') =>
      /data-close-reason="[^"]+"[\s\S]*?data-component="state-banner"[\s\S]*?>(Closed as [^<]+)</u.exec(
        String(TicketInspector({ ...base, closeReason })),
      )?.[1];
    expect(outcome('not_planned')).toBe('Closed as not planned');
    expect(outcome('obsolete')).toBe('Closed as obsolete');
    expect(outcome('works_as_designed')).toBe('Closed as works as designed');
  });

  it('shows the live claim and its ETA in the header only while a claim is live (HS2-QKNQXC)', () => {
    const idle = String(TicketInspector(base));
    expect(idle).not.toContain('data-component="live-claim-notice"');
    const working = String(
      TicketInspector({
        ...base,
        feedbackNeeded: true,
        liveClaim: {
          agentName: 'Codex',
          eta: { kind: 'estimate', percent: 50, label: '~10m left', title: 'Estimated to finish 10:00' },
        },
      }),
    );
    expect(working).toContain('Codex is working on this.');
    expect(working).toContain('data-component="state-banner"');
    expect(working).toContain('data-claim-eta="estimate"');
    // The live-work notice leads the header notices, above Needs review.
    expect(working.indexOf('data-component="live-claim-notice"')).toBeLessThan(
      working.indexOf('ticket-inspector__feedback'),
    );
    const reader = String(TicketInspector({ ...base, presentation: 'reader', liveClaim: { agentName: 'Codex' } }));
    expect(reader).toContain('data-component="live-claim-notice"');
  });

  it('keeps the Up Next star mounted but disabled with its provider reason (HS2-Y32T8A)', () => {
    const reason = 'Jira PROJ tickets do not support Up Next.',
      star = (props: Partial<Parameters<typeof TicketInspector>[0]>) =>
        /<button[^>]*data-action="toggle-inspector-up-next"[^>]*>/u.exec(
          String(TicketInspector({ ...base, upNextEligible: true, ...props })),
        )?.[0] ?? '';
    for (const presentation of ['sidebar', 'reader'] as const) {
      expect(star({ presentation, upNextDisabledReason: reason })).toContain(' disabled');
      expect(star({ presentation, upNextDisabledReason: reason })).toContain(`title="${reason}"`);
      expect(star({ presentation })).not.toContain(' disabled');
    }
  });

  it('fills the Up Next star through LucideIcon appearance only while active (HS2-ZFFCHW)', () => {
    const star = (upNext: boolean) =>
      /<svg[^>]*data-lucide="star"[^>]*>/u.exec(
        String(TicketInspector({ ...base, upNext, upNextEligible: true })),
      )?.[0];
    expect(star(true)).toContain('fill="currentColor"');
    expect(star(false)).toContain('fill="none"');
  });

  it('shows the derived completion confidence only on completed or verified tickets (HS2-DWTJ43)', () => {
    const row = (props: Partial<Parameters<typeof TicketInspector>[0]>) =>
      /<div class="ticket-inspector__notice ticket-inspector__confidence"[^>]*>[\s\S]*?Reported by the completing AI<\/span>/u.exec(
        String(TicketInspector({ ...base, ...props })),
      )?.[0];
    expect(row({ status: 'completed' })).toBeUndefined();
    for (const status of ['not_started', 'started', 'backlog', 'archive'] as const) {
      expect(row({ status, latestConfidence: 82 })).toBeUndefined();
    }
    for (const [status, value, band] of [
      ['completed', 82, 'assumed'],
      ['verified', 95, 'verified'],
      ['completed', 0, 'unverified'],
    ] as const) {
      const markup = row({ status, latestConfidence: value });
      expect(markup).toContain(`data-confidence="${value}"`);
      expect(markup).toContain(`aria-label="Confidence ${value} percent"`);
      expect(markup).toContain(`data-band="${band}"`);
      expect(markup).toContain(`Confidence ${value}%`);
      expect(markup).toContain('data-lucide="gauge"');
      expect(markup).toContain('Reported by the completing AI');
    }
  });

  it('shows a feedback-needed banner only when the ticket is waiting on the user', () => {
    expect(String(TicketInspector({ ...base }))).not.toContain('ticket-inspector__feedback');
    const waiting = String(TicketInspector({ ...base, feedbackNeeded: true }));
    expect(waiting).toContain('ticket-inspector__feedback');
    expect(waiting).toContain('data-needs-review="true"');
    expect(waiting).toContain('Needs Review');
    expect(waiting).toContain('circle-alert');
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-inspector.css'), 'utf8');
    // The reader no longer paints a purple needs-review side rail; the "Needs Review" pill is the only
    // feedback-needed indicator in the reader (HS2-N6WA7Y).
    expect(css).not.toMatch(/data-presentation="reader"\]\[data-needs-review="true"\]::before/);
  });

  it('renders the structured duplicate outcome and canonical ticket action', () => {
    const markup = String(
      TicketInspector({
        ...base,
        status: 'completed',
        closeReason: 'duplicate',
        duplicateTarget: { id: 'target-id', projectName: 'Hot Sheet 2', slug: 'HS2-TARGET', title: 'Canonical ticket' },
      }),
    );
    expect(markup).toContain('data-component="ticket-duplicate-target"');
    expect(markup).toContain('Duplicate Of');
    expect(markup).toContain('Hot Sheet 2 · HS2-TARGET');
    expect(markup).toContain('Canonical ticket');
    expect(markup).toContain('data-action="open-duplicate-target" data-item-id="target-id"');
    expect(markup).toContain('data-lucide="copy-x"');
  });

  it('resolves same-ticket and cross-ticket attachment references in details', () => {
    const markup = String(
      TicketInspector({
        ...base,
        details: 'Local `attachment:proof.png` and cross `attachment:[HS2-OTHER]report.pdf`.',
        attachments: [{ id: 'A1', name: 'proof.png' }],
        attachmentContext: {
          baseUrl: '/project-api/demo',
          checkout: 'checkout one',
          ticket: 'HS2-TEST',
          attachments: [{ id: 'A1', filename: 'proof.png' }],
        },
      }),
    );
    expect(markup).toContain('/project-api/demo/checkouts/checkout%20one/tickets/HS2-TEST/attachments/A1');
    expect(markup).toContain(
      '/project-api/demo/checkouts/checkout%20one/tickets/HS2-OTHER/attachments/by-name/report.pdf',
    );
    expect(markup).toContain('data-action="open-referenced-attachment"');
  });

  it('renders project-qualified reverse duplicate backlinks and partial lookup status', () => {
    const markup = String(
      TicketInspector({
        ...base,
        duplicateBacklinks: [
          {
            reference: '@other/git-other:source',
            project_id: 'other',
            project_name: 'Other project',
            connection_id: 'git-other',
            native_id: 'source',
            qualified_id: 'git-other:source',
            slug: 'HS2-SAME',
            title: 'Earlier report',
          },
        ],
        duplicateBacklinkInaccessibleProjects: ['Offline project'],
      }),
    );
    expect(markup).toContain('data-component="ticket-duplicate-backlinks"');
    expect(markup).toContain('Other project · HS2-SAME');
    expect(markup).toContain('data-item-id="@other/git-other:source"');
    expect(markup).toContain('Could not check Offline project for additional duplicates.');
  });

  it('renders marked description choices as the reader feedback surface', () => {
    const details = 'FEEDBACK NEEDED: Which direction?\n\nCHOICE:\n- Keep **A**\n- Use `B`';
    const sidebar = String(TicketInspector({ ...base, details, feedbackNeeded: true }));
    expect(sidebar).toContain('data-note-id="ticket-details"');
    expect(sidebar).toContain('data-feedback-needed="true"');
    expect(sidebar).toContain('Respond to Feedback');
    const reader = String(TicketInspector({ ...base, details, feedbackNeeded: true, presentation: 'reader' }));
    expect(reader).toContain('data-details-feedback="true"');
    expect(reader).toContain('data-details-feedback-header="true"');
    expect(reader).toContain('Feedback needed');
    expect(reader).toContain('data-lucide="circle-alert"');
    expect(reader.match(/data-action="toggle-feedback-choice"/g)).toHaveLength(2);
    expect(reader).toContain('aria-label="Feedback response"');
    expect(reader).not.toContain('CHOICE:');
    // HS2-3X404M: the panel composes NoteCard's exported editor and respond action rather than
    // writing NoteCard's private classes into its own source.
    expect(reader).toContain('placeholder="Additional response (optional)"');
    expect(reader).toContain('No Response Needed');
    const panelSource = readFileSync(resolve(import.meta.dirname, 'ticket-info-panel.tsx'), 'utf8');
    expect(panelSource).not.toContain('note-card__');
    expect(panelSource).toMatch(/<NoteEditor\b/);
    expect(panelSource).toMatch(/<RespondToFeedbackButton\b/);
    // Kerf owns the frame and its inset, including the feedback palette.
    expect(reader).toMatch(
      /<div(?=[^>]*data-feedback-needed="true")(?=[^>]*data-component="content-item")(?=[^>]*data-appearance="warning")[^>]*>/,
    );
  });

  it('offers the sidebar description CHOICE groups inside its click-to-edit surface (HS2-0MET3B)', () => {
    const details = 'FEEDBACK NEEDED: Which direction?\n\nCHOICE:\n- Keep **A**\n- Use `B`';
    const sidebar = String(
      TicketInspector({
        ...base,
        details,
        feedbackNeeded: true,
        feedbackChoiceSelections: { 'ticket-details': ['choice-2'] },
      }),
    );
    expect(sidebar.match(/data-action="toggle-feedback-choice"/g)).toHaveLength(2);
    expect(sidebar).not.toContain('CHOICE:');
    expect(sidebar).toContain('data-replyable="false"');
    expect(sidebar).toMatch(
      /<[^>]*aria-selected="true"[^>]*data-choice-id="choice-2"|<[^>]*data-choice-id="choice-2"[^>]*aria-selected="true"/,
    );
    expect(sidebar).toMatch(
      /<[^>]*aria-selected="false"[^>]*data-choice-id="choice-1"|<[^>]*data-choice-id="choice-1"[^>]*aria-selected="false"/,
    );
    // The prose stays a click-to-edit surface, labelled as a group because it holds the choice lists.
    expect(sidebar).toMatch(
      /<div class="markdown-editor__preview" role="group" tabindex="0" data-action="edit-markdown"/,
    );
    expect(sidebar).toContain('aria-label="Edit Ticket details"');
    expect(sidebar).not.toContain('aria-label="Feedback response"');
    expect(sidebar).toContain('Respond to Feedback');
    // Without CHOICE groups, or without permission to respond, the description stays a plain button preview.
    const plain = String(
      TicketInspector({ ...base, details: 'FEEDBACK NEEDED: Which direction?', feedbackNeeded: true }),
    );
    expect(plain).toContain('role="button" tabindex="0" data-action="edit-markdown"');
    expect(plain).not.toContain('toggle-feedback-choice');
    const readOnly = String(TicketInspector({ ...base, details, feedbackNeeded: true, canAddNotes: false }));
    expect(readOnly).not.toContain('toggle-feedback-choice');
    expect(readOnly).toContain('CHOICE:');
  });

  it('shows a visible and accessible derived attachment count on the attachments tab', () => {
    const markup = String(
      TicketInspector({
        ...base,
        attachments: [
          { id: 'one', name: 'one.png' },
          { id: 'two', name: 'two.md' },
        ],
      }),
    );
    expect(markup).toContain('ticket-inspector__tab-count');
    // A decorative compact Kerf Badge shows the count; a visually hidden label speaks it (HS2-MMHS28).
    expect(markup).toMatch(/ticket-inspector__tab-count"><span class="kui-badge"[^>]*aria-hidden="true">2</u);
    expect(markup).toContain('<span class="wa-visually-hidden">2 attachments</span>');
    expect(String(TicketInspector({ ...base, attachments: [] }))).not.toContain('ticket-inspector__tab-count');
  });

  it('keeps attachment names shrinkable while preserving the compact menu trigger', () => {
    // Kerf Text truncates the name inside a flexible Row; the menu is a Kerf icon-only Button (HS2-K9HSXZ).
    const markup = String(TicketAttachments({ attachments: [{ id: 'one', name: 'a-very-long-name.png' }] }));
    expect(markup).toMatch(
      /data-component="row"[^>]*data-flex[\s\S]*?data-wrap="truncate"[^>]*>a-very-long-name\.png/u,
    );
    expect(markup).toMatch(/data-component="button"[^>]*data-icon-only/u);
  });

  it('contains metadata and ticket content within narrow inspector bounds', () => {
    const inspectorCss = readFileSync(resolve(import.meta.dirname, 'ticket-inspector.css'), 'utf8');
    const panelCss = readFileSync(resolve(import.meta.dirname, 'ticket-inspector-panel.css'), 'utf8');
    const infoCss = readFileSync(resolve(import.meta.dirname, 'ticket-info-panel.css'), 'utf8');
    const noteCss = readFileSync(resolve(import.meta.dirname, 'note-card.css'), 'utf8');
    const markup = String(TicketInspector({ ...base }));
    expect(inspectorCss).toMatch(/\.ticket-inspector \{[^}]*min-width: 0;[^}]*max-width: 100%/);
    expect(markup).toMatch(/ticket-inspector__tabs[^>]*data-allocation="fill"[^>]*data-presentation="inspector"/);
    expect(panelCss).toMatch(/\.ticket-inspector-panel \{[^}]*min-width: 0;[^}]*overflow-x: hidden/);
    // Kerf Grid owns the two equal metadata columns (HS2-TG97NJ).
    expect(infoCss).not.toContain('grid-template-columns');
    expect(markup).toMatch(/data-component="grid"[^>]*data-columns="2"/u);
    // Category and Priority fill their grid cells through Kerf's trigger width prop (HS2-PKPGGZ).
    expect(infoCss).not.toContain('.kui-select');
    expect(markup).toContain('data-trigger-width="fill"');
    expect(noteCss).toMatch(/\.note-card__body \{[^}]*overflow-wrap: anywhere/);
    expect(markup).not.toMatch(/data-appearance="transparent"[^>]*>\s*<article[^>]*data-kind="regular"/);
    expect(noteCss).toMatchSource(
      /\.note-card\[data-kind="activity"\] \.note-card__body \{[^}]*font-size: calc\(var\(--hotsheet-reading-scale, 1\) \* var\(--wa-font-size-xs\)\)/,
    );
    // Kerf beta.62 switches the reader's segmented tabs to icon-only below 832px itself.
    expect(inspectorCss).not.toContain('@container');
    expect(String(TicketInspector({ ...base, presentation: 'reader' }))).toMatch(
      /ticket-inspector__tabs[^>]*data-icon-only-at="wide"/,
    );
    expect(markup).not.toContain('data-icon-only-at');
  });

  it('contains equal full-width tab targets inside one compact inspector gutter (HS2-WKGMN4)', () => {
    const inspectorCss = readFileSync(resolve(import.meta.dirname, 'ticket-inspector.css'), 'utf8');
    const panelCss = readFileSync(resolve(import.meta.dirname, 'ticket-inspector-panel.css'), 'utf8');
    const markup = String(TicketInspector({ ...base }));
    // The inset is frame padding: a margin on Kerf's full-width TabBar overflowed the inspector.
    expect(inspectorCss).toMatch(
      /\.ticket-inspector__tabs-frame \{[^}]*padding: 0 var\(--kui-space-xs\) var\(--kui-space-xs\)/,
    );
    expect(inspectorCss).not.toMatch(/\.ticket-inspector__tabs \{[^}]*margin/);
    expect(markup).toMatch(/class="ticket-inspector__tabs-frame"><nav class="kui-tab-bar ticket-inspector__tabs"/);
    expect(markup).toMatch(/ticket-inspector__tabs[^>]*data-allocation="fill"[^>]*data-presentation="inspector"/);
    expect(markup).toMatch(/data-inspector-tab="info"[^>]*data-presentation="icon-only"[^>]*data-size="compact"/);
    expect(String(TicketInspector({ ...base, presentation: 'reader' }))).toMatch(
      /data-inspector-tab="info"[^>]*data-presentation="segmented"[^>]*data-size="compact"/,
    );
    // The tabs are configured through TabBarItem props and the tab strip; no app class sits on the tab root.
    expect(markup).not.toContain('ticket-inspector__tab"');
    // Fill allocation centers each tab; the icon-to-name gap is the public layout token.
    expect(inspectorCss).toMatch(/\.ticket-inspector__tabs-frame \{[^}]*--kui-layout-item-gap: var\(--kui-space-2xs\)/);
    expect(inspectorCss).not.toMatch(/\.kui-tab-bar-item__select \{/);
    // Each direct child sits 8px from the edge through the column's own inline padding (HS2-KZ646H); headers
    // get a 1px transparent border + 8px padding (17px text) and bordered surfaces own their border+padding
    // at the 8px column — no negative margins and no child-margin rule (HS2-R64ETQ).
    expect(panelCss).toMatch(/\.ticket-inspector-panel \{[^}]*padding: 0 var\(--kui-space-xs\) var\(--kui-space-xs\)/);
    expect(markup).toMatch(/class="ticket-inspector-panel[^>]*>[\s\S]*?data-component="list"[^>]*data-gap="true"/);
    expect(panelCss).not.toContain('> *');
    // Each tab panel owns its own header inset (HS2-MGVE50); Kerf ListHeader owns the Timeline and
    // Attachments headers (HS2-52D1JZ, HS2-QK4HES).
    for (const file of ['ticket-code-review.css']) {
      const own = readFileSync(resolve(import.meta.dirname, file), 'utf8');
      expect(own).toMatch(
        /padding-inline: var\(--kui-space-xs\);\s*border-inline: 1px solid transparent;|padding: var\(--kui-space-2xs\) var\(--kui-space-xs\) 0;\s*border-inline: 1px solid transparent;/,
      );
      expect(own).not.toContain('margin-inline: calc((remify(8px) + 1px) * -1)');
    }
  });

  it('hides the Up Next action for ineligible lifecycle states', () => {
    expect(String(TicketInspector({ ...base }))).toContain('data-action="toggle-inspector-up-next"');
    expect(String(TicketInspector({ ...base, status: 'completed' }))).not.toContain(
      'data-action="toggle-inspector-up-next"',
    );
    expect(String(TicketInspector({ ...base, upNextEligible: false }))).not.toContain(
      'data-action="toggle-inspector-up-next"',
    );
  });

  it('exposes Workbench panel parts whose fixed header keeps the title and status notices (HS2-QQW6CT)', () => {
    const parts = ticketInspectorPanel({
      ...base,
      status: 'completed',
      latestConfidence: 82,
      feedbackNeeded: true,
      liveClaim: { agentName: 'Codex' },
    });
    expect(parts.toggle).toEqual({ action: 'toggle-ticket-inspector', name: 'Ticket Inspector' });
    expect(parts.label).toBe('HS2-TEST inspector');
    expect(String(parts.toolbar.leading)).toContain('data-action="copy-ticket-slug"');
    expect(String(parts.toolbar.trailing)).toContain('data-action="open-ticket-reader"');
    // The Workbench renders the toggle itself; the parts carry no hand-made hide control.
    expect(String(parts.toolbar.trailing)).not.toContain('toggle-ticket-inspector');
    const header = String(parts.header);
    expect(header).toContain('data-component="ticket-inspector-header"');
    expect(header).toContain('data-ticket-slug="HS2-TEST"');
    expect(header).toContain('data-needs-review="true"');
    expect(header).toContain('Inspect this ticket');
    expect(header).toContain('data-component="live-claim-notice"');
    expect(header).toContain('data-confidence="82"');
    expect(header).toContain('Needs Review');
    expect(header).toContain('data-component="tab-bar"');
    const content = String(parts.content);
    expect(content).toContain('data-component="ticket-inspector-body"');
    expect(content).toContain('data-attachment-drop-target="true"');
    expect(content).toContain('data-presentation="sidebar"');
    expect(content).not.toContain('data-component="tab-bar"');
    // The reader keeps its own close control and never the rail toggle.
    const reader = String(TicketInspector({ ...base, presentation: 'reader', collapseControl: true }));
    expect(reader).not.toContain('toggle-ticket-inspector');
    expect(reader).toContain('data-action="close-ticket-reader"');
  });

  it('shows a field conflict beneath its field in Info and in the header otherwise (HS2-3TSEAX)', () => {
    const conflict = (key: string, field = key) => ({
      key,
      field,
      label: field,
      base: 'Base',
      mine: 'Mine',
      theirs: 'Theirs',
    });
    const card = (html: string) => html.indexOf('data-component="ticket-field-conflict"');
    const tabs = (html: string) => html.indexOf('ticket-inspector__tabs-frame');
    const notes = [
      { id: 'one', kind: 'regular' as const, author: 'Codex', time: 'Now', body: 'First' },
      { id: 'two', kind: 'regular' as const, author: 'Codex', time: 'Now', body: 'Second' },
    ];

    const details = String(TicketInspector({ ...base, fieldConflict: conflict('details') }));
    expect(card(details)).toBeGreaterThan(details.indexOf('ticket-info-panel__details-section'));
    expect(card(details)).toBeLessThan(details.indexOf('data-component="ticket-tag-editor"'));
    expect(card(details)).toBeGreaterThan(tabs(details));

    const tags = String(TicketInspector({ ...base, fieldConflict: conflict('tags') }));
    expect(card(tags)).toBeGreaterThan(tags.indexOf('data-component="ticket-tag-editor"'));
    expect(card(tags)).toBeLessThan(tags.indexOf('data-component="ticket-notes"'));

    const status = String(TicketInspector({ ...base, fieldConflict: conflict('status') }));
    expect(card(status)).toBeGreaterThan(status.indexOf('data-status-line'));
    expect(card(status)).toBeLessThan(status.indexOf('ticket-info-panel__blocked-section'));

    const blocked = String(
      TicketInspector({ ...base, blockedReason: 'Waiting', fieldConflict: conflict('blocked_reason') }),
    );
    expect(card(blocked)).toBeGreaterThan(blocked.indexOf('ticket-info-panel__blocked-section'));
    expect(card(blocked)).toBeLessThan(blocked.indexOf('ticket-info-panel__details-section'));

    const note = String(TicketInspector({ ...base, notes, fieldConflict: conflict('note:one', 'note') }));
    expect(card(note)).toBeGreaterThan(note.indexOf('First'));
    expect(card(note)).toBeLessThan(note.indexOf('Second'));
    const unlisted = String(TicketInspector({ ...base, notes, fieldConflict: conflict('note:gone', 'note') }));
    expect(card(unlisted)).toBeGreaterThan(unlisted.indexOf('Second'));

    for (const html of [
      String(TicketInspector({ ...base, fieldConflict: conflict('title') })),
      String(TicketInspector({ ...base, fieldConflict: conflict('up_next') })),
      String(TicketInspector({ ...base, activeTab: 'timeline', fieldConflict: conflict('details') })),
      String(TicketInspector({ ...base, contentLoading: true, fieldConflict: conflict('details') })),
    ]) {
      expect(card(html)).toBeGreaterThan(-1);
      expect(card(html)).toBeLessThan(tabs(html));
    }
    for (const html of [details, tags, status, blocked, note, unlisted])
      expect(html.split('data-component="ticket-field-conflict"')).toHaveLength(2);
  });
});
