import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import componentCatalogExtension from '../../ai/component-catalog-extension.json';
import { createDevApp } from '../dev-server';
import { defined } from '../test-defined';
import {
  aiConversationChatHeight,
  AIConversationDemo,
  aiConversationDemoOpen,
  aiConversationPresentation,
  aiConversationScenario,
  AIConversationSettings,
  resetAIConversationDemo,
} from './ai-conversation-demo';
import { AppShellDemo, AppShellSettings, appShellSettings, resetAppShellDemo } from './app-shell-demo';
import { demoCatalog, demoKind, demosUsing, findDemo, flattenCatalog, kerfCatalogSections } from './catalog';
import {
  connectionDetailsAssessment,
  ConnectionDetailsDialogSettings,
  connectionDetailsScenario,
  resetConnectionDetailsDemo,
} from './connection-details-demo';
import {
  READER_TITLE_INITIAL,
  readerFieldConflict,
  readerFieldConflictFromSearch,
  readerTitle,
  readerTitleDraft,
  readerTitleEditing,
  TicketReaderDemo,
} from './content-components-demo';
import {
  ContentTransitionSettings,
  resetContentTransitionDemo,
  transitionDirection,
  transitionSide,
  transitionStyle,
} from './content-transition-demo';
import { DriveControlDemo } from './drive-control-demo';
import { haltedSessionDemoKind, HaltedSessionPopupDemo } from './halted-session-demo';
import { QuickTicketComposerSettings } from './quick-ticket-composer-demo';
import {
  remoteFreshnessForDemo,
  repositoryDemoRemote,
  repositoryDemoScenario,
  repositoryStatusForScenario,
  RepositoryStatusPopoverDemo,
  RepositoryStatusPopoverSettings,
  resetRepositoryStatusDemo,
} from './repository-status-demo';
import { resetStatusBadgeDemo, statusBadgeSettings } from './status-badge-demo';
import { resetTagChipDemo, tagChipSettings } from './tag-chip-demo';
import { resetTicketRowDemo, ticketRowSettings } from './ticket-row-demo';
import {
  composerMultipleSources,
  inspectorJobs,
  inspectorLiveClaim,
  resetQuickTicketComposerDemo,
  resetTicketInspectorDemo,
  TicketInspectorSettings,
} from './workspace-components-demo';

describe('UX demo catalog', () => {
  it('has unique routes and the implemented component set', () => {
    const entries = flattenCatalog(demoCatalog);
    expect(new Set(entries.map((entry) => entry.id)).size).toBe(entries.length);
    expect(entries.map((entry) => entry.id)).toEqual([
      'app-shell',
      'app-loading-indicator',
      'remote-auth-screen',
      'boot-failure-screen',
      'announcer-overlay',
      'project-sidebar',
      'project-summary',
      'host-resource-summary',
      'host-resource-dial',
      'stable-value',
      'host-stats-page',
      'ai-allowance-summary',
      'host-callouts',
      'project-live-section',
      'repository-summary',
      'repository-status-popover',
      'change-evidence-dialog',
      'view-navigation',
      'command-navigation',
      'command-settings-editor',
      'command-schedule-dialog',
      'drive-control',
      'drive-options-menu',
      'workspace-header',
      'search-scope-toolbar',
      'minimized-tickets-control',
      'project-tab',
      'project-tabs',
      'resizable-region',
      'connection-state-banner',
      'connection-details-dialog',
      'settings-navigation',
      'notification-navigation',
      'quick-ticket-composer',
      'ticket-list',
      'jobs-list',
      'job-summary',
      'job-inspector',
      'ticket-job-indicator',
      'ticket-group',
      'ticket-page-more',
      'ticket-row',
      'ticket-board',
      'ticket-board-column',
      'milestone-focus-strip',
      'worker-columns',
      'provider-queue-preview',
      'orchestration-timeline-view',
      'orchestration-toolbar',
      'orchestration-inspector',
      'ticket-inspector',
      'ticket-inspector-skeleton',
      'advisory-claim-notice',
      'corrupt-ticket-inspector',
      'ticket-info-panel',
      'ticket-timeline',
      'ticket-code-review',
      'ticket-blockers',
      'ticket-attachments',
      'ticket-category-select',
      'ticket-priority-select',
      'ticket-status-menu',
      'status-badge',
      'confidence-badge',
      'confidence-calibration',
      'phase-report',
      'stats-dashboard',
      'stats-right-now',
      'stats-projects-table',
      'stats-this-mac',
      'systems-view',
      'systems-sidebar',
      'systems-inspector',
      'stats-overnight',
      'glance-gauge',
      'glance-sparkline',
      'cpu-core-meter',
      'grid-sidebar-gauges',
      'standby-screen',
      'away-digest-dialog',
      'repository-size',
      'tag-chip',
      'choice-card',
      'ticket-reader',
      'ticket-reader-loading',
      'markdown-editor',
      'markdown-preview',
      'attachment-gallery',
      'ticket-close-dialog',
      'ticket-follow-up-link-dialog',
      'ticket-blocker-dialog',
      'ticket-reference-picker',
      'not-working-dialog',
      'bulk-ticket-dialog',
      'milestone-card',
      'milestone-inspector',
      'milestone-dialog',
      'ticket-group-dialog',
      'ticket-group-merge-dialog',
      'automation-rule-dialog',
      'claim-backend-dialog',
      'remote-change-dialog',
      'ticket-guidance-dialog',
      'saved-view-dialog',
      'ticket-link-choice-dialog',
      'project-dialog',
      'project-source-choice-dialog',
      'desktop-remote-dialog',
      'project-close-dialog',
      'conversation-export-dialog',
      'command-run-dialog',
      'confirmation-dialog',
      'note-composer',
      'note-card',
      'note-repair-review',
      'note-repair-problem-dialog',
      'note-metadata-dialog',
      'ai-conversation',
      'ai-content-label',
      'ai-feedback-dialog',
      'ai-tool-settings',
      'guidance-settings',
      'manual-model-dialog',
      'ai-launch-dialog',
      'command-group-dialog',
      'attachment-filename-editor',
      'notification-card',
      'halted-session-popup',
      'note-delivery-popup',
      'permission-request',
      'notification-center',
      'terminal-drawer',
      'terminal-dashboard',
      'terminal-operations-sidebar',
      'terminal-ticket-rail',
      'fixed-aspect-terminal-card',
      'terminal-key-bar',
      'terminal-focus-search',
      'terminal-visibility-dialog',
      'terminal-copy-dialog',
      'terminal-bulk-input-dialog',
      'terminal-paste-dialog',
      'terminal-edit-menu',
      'terminal-rename-dialog',
      'app-empty-state',
      'remote-project-placeholder',
      'app-error',
      'content-transition',
      'tab-bar-item',
      'select',
      'toolbar',
      'floating-toolbar',
      'list',
      'list-item',
      'list-header',
      'toolbar-control-group',
      'toolbar-text',
      'ticket-search-field',
      'value-table',
      'pending-attachment-picker',
      'hs1-migration-dialog',
      'hs1-migration-banner',
      'codex-hooks-notice-banner',
      'codex-instruction-budget-banner',
      'mcp-launch-notice-banner',
      'shell-banner',
      'project-setup-warning-banner',
      'remote-approval-reminder-banner',
      'device-certificate-banner',
      'remote-reconnecting-banner',
      'server-build-notice-banner',
      'source-stale-notice-banner',
      'client-update-notice-banner',
      'repository-size-banner',
      'ticket-store-sync-banner',
      'attachment-repair-dialog',
      'group-registry-sync-banner',
      'ticket-group-operation-banner',
      'notifications-paused-banner',
      'provider-icon',
      'ticket-source-setup-dialog',
      'provider-setup-form',
      'ticket-sources-settings',
      'ticket-group-settings',
      'automation-settings',
      'claim-backend-settings',
      'remote-change-settings',
      'ticket-guidance-settings',
      'milestone-settings',
      'accounts-settings',
      'settings-workspace',
      'development-strategy-settings',
      'integration-policy-settings',
      'keyboard-settings',
      'trash-settings',
      'terminal-memory-settings',
      'standby-settings',
      'host-disk-settings',
      'feature-settings',
      'add-host-disk-dialog',
      'theme-picker',
      'notification-settings',
      'notification-channel-dialog',
      'notification-rule-dialog',
      'remote-devices-settings',
      'device-enrollment-dialog',
      'certificate-package-dialog',
      'device-certificate-dialog',
      'project-general-settings',
      'project-time-zone-setting',
      'setting-scope-control',
      'orchestration-settings',
      'orchestration-policy-settings',
      'orchestration-project-detail',
      'orchestration-pattern-field',
      'orchestration-limits-help',
      'registered-projects-settings',
      'permission-rules-settings',
    ]);
    expect(findDemo('tag-chip')?.name).toBe('TagChip');
    expect(findDemo('list-item')).toMatchObject({ name: 'ListItem' });
    expect(findDemo('list-header')).toMatchObject({ name: 'ListHeader' });
    expect(findDemo('menu-item')).toBeUndefined();
    expect(findDemo('menu-header')).toBeUndefined();
    expect(findDemo('ticket-row')?.uses).toEqual(['status-badge', 'confidence-badge', 'tag-chip', 'loading-spinner']);
    expect(demosUsing('tag-chip').map((entry) => entry.id)).toEqual(['ticket-row', 'ticket-info-panel']);
    expect(demosUsing('ticket-row').map((entry) => entry.id)).toEqual([
      'ticket-list',
      'ticket-group',
      'ticket-board-column',
      'worker-columns',
    ]);
    expect(findDemo('ticket-board')?.uses).toEqual(['ticket-board-column', 'milestone-focus-strip']);
    expect(findDemo('milestone-focus-strip')?.uses).toEqual(['choice-chips', 'row']);
    expect(findDemo('workspace-header')?.uses).toEqual([
      'toolbar-text',
      'toolbar-control-group',
      'ticket-search-field',
      'ticket-list',
      'ticket-board',
      'notification-center',
    ]);
    expect(demosUsing('toolbar-control-group').map((entry) => entry.id)).toEqual([
      'app-shell',
      'workspace-header',
      'search-scope-toolbar',
      'minimized-tickets-control',
      'job-inspector',
      'ticket-inspector',
      'milestone-inspector',
      'terminal-dashboard',
      'terminal-key-bar',
      'terminal-focus-search',
      'toolbar',
      'floating-toolbar',
      'ticket-search-field',
    ]);
    expect(demosUsing('floating-toolbar').map((entry) => entry.id)).toEqual([
      'app-shell',
      'search-scope-toolbar',
      'minimized-tickets-control',
      'terminal-dashboard',
    ]);
    expect(findDemo('project-tabs')?.uses).toEqual(['project-tab', 'select']);
    expect(findDemo('project-tab')?.uses).toEqual(['tab-bar-item']);
    expect(findDemo('terminal-drawer')?.uses).toEqual([
      'tab-bar-item',
      'list-item',
      'list-header',
      'ai-conversation',
      'terminal-key-bar',
    ]);
    expect(demosUsing('terminal-key-bar').map((entry) => entry.id)).toEqual([
      'terminal-drawer',
      'fixed-aspect-terminal-card',
    ]);
    expect(findDemo('terminal-dashboard')?.uses).toEqual([
      'fixed-aspect-terminal-card',
      'floating-toolbar',
      'toolbar-control-group',
      'list-item',
      'list',
      'text',
      'row',
    ]);
    expect(findDemo('terminal-visibility-dialog')?.uses).toEqual(['list-item']);
    expect(demosUsing('fixed-aspect-terminal-card').map((entry) => entry.id)).toEqual(['terminal-dashboard']);
    expect(demosUsing('project-tab').map((entry) => entry.id)).toEqual(['project-tabs']);
    expect(findDemo('ticket-inspector')?.uses).toEqual([
      'toolbar',
      'toolbar-text',
      'toolbar-control-group',
      'tab-bar-item',
      'ticket-info-panel',
      'ticket-timeline',
      'ticket-code-review',
      'ticket-attachments',
      'advisory-claim-notice',
      'note-card',
      'note-composer',
      'loading-spinner',
    ]);
    expect(findDemo('ticket-info-panel')?.uses).toContain('list-header');
    expect(findDemo('ticket-reader')?.uses).toEqual(['ticket-inspector']);
    expect(findDemo('repository-status-popover')?.uses).toEqual([
      'toolbar',
      'value-table',
      'list-item',
      'list-header',
      'ticket-code-review',
    ]);
    expect(findDemo('change-evidence-dialog')?.uses).toEqual(['toolbar', 'list-item', 'list-header']);
    expect(findDemo('connection-details-dialog')?.uses).toEqual(['toolbar', 'value-table']);
    expect(demosUsing('note-card').map((entry) => entry.id)).toEqual(['ticket-inspector', 'ticket-info-panel']);
    expect(
      entries
        .flatMap((entry) => entry.uses ?? [])
        .filter(
          (id) =>
            !findDemo(id) &&
            ![
              'badge',
              'button',
              'checkbox',
              'chip',
              'choice-chips',
              'column-track',
              'content-item',
              'gauge',
              'list',
              'list-action-row',
              'loading-spinner',
              'paged-view',
              'popup-menu',
              'progress-bar',
              'progress-ring',
              'row',
              'state-banner',
              'summary-row',
              'surface-scaffold',
              'text',
              'text-field',
            ].includes(id),
        ),
    ).toEqual([]);
  });

  it('maps nested categories and relationship metadata into the flat kerf catalog contract', () => {
    const sections = kerfCatalogSections(demoCatalog),
      ticketList = sections.find((section) => section.category === 'Ticket workspace · List'),
      ticketRow = ticketList?.entries.find((entry) => entry.id === 'ticket-row');
    expect(ticketList?.entries.map((entry) => entry.id)).toEqual([
      'quick-ticket-composer',
      'ticket-list',
      'jobs-list',
      'job-summary',
      'job-inspector',
      'ticket-job-indicator',
      'ticket-group',
      'ticket-page-more',
      'ticket-row',
    ]);
    // Only compositions carry a tag, like Kerf UI's catalog (HS2-AEHES7).
    expect(ticketRow?.tags).toEqual([]);
    expect(ticketList?.entries.find((entry) => entry.id === 'ticket-list')?.tags).toEqual(['Composition']);
    expect(ticketRow?.related?.filter((entry) => entry.group === 'Uses').map((entry) => entry.id)).toEqual([
      'status-badge',
      'confidence-badge',
      'tag-chip',
    ]);
    expect(ticketRow?.related?.filter((entry) => entry.group === 'Used by').map((entry) => entry.id)).toEqual([
      'ticket-list',
      'ticket-group',
      'ticket-board-column',
      'worker-columns',
    ]);
    expect(
      sections
        .find((section) => section.category === 'Ticket inspector · Notes and activity')
        ?.entries.map((entry) => entry.id),
    ).toContain('note-card');
    // Unbuilt placeholder entries are not cataloged (HS2-EGHCRQ).
    expect(sections.flatMap((section) => section.entries).every((entry) => !entry.tags?.includes('Planned'))).toBe(
      true,
    );
  });

  it('publishes every implemented app-owned catalog surface with the Kerf consumer metadata contract', () => {
    const extension = JSON.parse(
        readFileSync(new URL('../../ai/component-catalog-extension.json', import.meta.url), 'utf8'),
      ) as {
        schemaVersion: number;
        package: string;
        entries: Array<{
          id: string;
          name: string;
          kind: string;
          purpose: string;
          useWhen: string[];
          avoidWhen: string[];
          publicClasses: string[];
          publicTokens: string[];
          geometry: { margin: string; border: string; padding: string; notes?: string[] };
          documentation: string;
        }>;
      },
      schema = JSON.parse(
        readFileSync(
          new URL('../../node_modules/@kerfjs/ui/ai/component-catalog-extension.schema.json', import.meta.url),
          'utf8',
        ),
      ) as { $defs: { geometryOwner: { enum: string[] } } };
    expect(extension.schemaVersion).toBe(1);
    expect(extension.package).toBe('hotsheet-web');
    expect(extension.entries.length).toBeGreaterThan(60);
    expect(new Set(extension.entries.map((entry) => entry.id)).size).toBe(extension.entries.length);
    const owners = new Set(schema.$defs.geometryOwner.enum),
      implemented = new Map(flattenCatalog().map((entry) => [entry.id, entry]));
    // kerf-component-catalog (KF-K1SY5X) also publishes the composition-only toolbar wrappers, which have
    // no catalog demo of their own (HS2-HMVBZW).
    const wrappers = new Set(
      (
        JSON.parse(readFileSync(new URL('../../ai/component-composition.generated.json', import.meta.url), 'utf8')) as {
          entries: { id: string }[];
        }
      ).entries.map((entry) => entry.id),
    );
    for (const entry of extension.entries) {
      if (!implemented.has(entry.id)) {
        expect(wrappers.has(entry.id), entry.id).toBe(true);
        continue;
      }
      expect(implemented.get(entry.id)?.name).toBe(entry.name);
      expect(entry.purpose).toBe(implemented.get(entry.id)?.description);
      expect(entry.useWhen.length).toBeGreaterThan(0);
      expect(entry.avoidWhen.length).toBeGreaterThan(0);
      expect(Array.isArray(entry.publicClasses)).toBe(true);
      expect(Array.isArray(entry.publicTokens)).toBe(true);
      expect(entry.documentation).toBe('../../docs/ux-components.md');
      for (const owner of [entry.geometry.margin, entry.geometry.border, entry.geometry.padding])
        expect(owners.has(owner)).toBe(true);
      if (Object.values(entry.geometry).includes('conditional'))
        expect(entry.geometry.notes?.length).toBeGreaterThan(0);
      expect(demoKind(entry.id)).toBe(entry.kind);
    }
    expect(demoKind('app-shell')).toBe('composition');
    expect(demoKind('tag-chip')).toBe('component');
    expect(demoKind('toolbar')).toBe('component');
  });

  // Every production component module must be represented in the UX-demo catalog (by matching
  // catalog id or exported component name) or be explicitly exempt with a reason. This guards the
  // "all app-level components are always included" invariant (HS2-3GE5ZA): a newly added component
  // fails this test until it is either given a catalog entry or classified as a non-catalog helper.
  it('accounts for every production component in the catalog or a documented exemption', () => {
    // Helpers, sub-components, context menus, transient banners, and states rendered only within a
    // demoed parent are not standalone catalog surfaces. Keep each reason accurate.
    const EXEMPT: Record<string, string> = {
      'settings-item-list':
        'White framed list with separators that frames the cataloged TicketGroupSettings rows (HS2-MM4VN2, demoed in every list state).',
      'ai-backup-providers-menu':
        'Selection menu of the cataloged AiToolSettings Backup AI Providers (HS2-ZXPBRX), demoed by right-clicking its Ordered Backups rows.',
      'automation-settings-menu':
        'Selection menu of the cataloged AutomationSettings (HS2-549969), demoed by right-clicking the rows of its Several Rules state.',
      'command-settings-menu':
        'Selection menu of the cataloged CommandSettingsEditor (HS2-8VAEM7), demoed by right-clicking its Interactive rows.',
      'notification-settings-menu':
        'Selection menu of the cataloged NotificationSettings (HS2-Q10YY2), demoed by right-clicking its Interactive rows.',
      'remote-devices-settings-menu':
        'Selection menu of the cataloged RemoteDevicesSettings (HS2-6348BN), demoed by right-clicking its Interactive rows.',
      'registered-projects-settings-menu':
        'Selection menu of the cataloged RegisteredProjectsSettings (HS2-622N6C), demoed by right-clicking its Interactive rows.',
      'orchestration-template-settings-menu':
        'Selection menu of the cataloged OrchestrationSettings Templates (HS2-0HST1D), demoed by right-clicking its Interactive template rows.',
      'permission-rules-menu':
        'Selection menu of the cataloged PermissionRulesSettings (HS2-KEMJYW), demoed by right-clicking the rows of its Command Titles example.',
      'ticket-sources-settings-menu':
        'Selection menu of the cataloged TicketSourcesSettings (HS2-PWVG2Q), demoed by right-clicking its Connected Sources rows.',
      'ticket-group-settings-menu':
        'Selection menu of the cataloged TicketGroupSettings (HS2-CK4088, HS2-4RBNTY), demoed by right-clicking its One Selected and Several Selected states.',
      'job-details-body':
        'Job details (steps, fields, Output) rendered within the cataloged Job Inspector and a ticket linked Job row (HS2-XNTFMT).',
      'prompt-minimize-button':
        'Minimize control in the header of the cataloged HaltedSessionPopup and PermissionRequest popups (HS2-Y1MACR).',
      'active-claim':
        'Live-claim spinner, ETA, and header notice rendered within TicketRow and TicketInspector (both demo every claim state).',
      'phase-estimate':
        'Testing-phase time-left label rendered within TicketRow (demoes its estimate and overrun states) and the inspector status line.',
      'ticket-reader-view':
        'Pushed phone ticket reader view (HS2-AZTESX), demoed through the cataloged AppShell Phone navigation stack setting.',
      'main-shell': 'Typed application configuration boundary around the cataloged AppShell.',
      'orchestration-inspector-section':
        'Titled section shell of the cataloged OrchestrationInspector, rendered by every one of its sections (demoed).',
      'orchestration-built-ahead-section':
        'Built Ahead section of the cataloged OrchestrationInspector, rendered for a card with work built ahead (HS2-0D60T8, demoed).',
      'orchestration-why-not-running-section':
        'Why It Is Not Running section of the cataloged OrchestrationInspector, for a ready card (HS2-77SRHC, demoed).',
      'orchestration-overview':
        'Overview the cataloged OrchestrationInspector shows with no card selected (HS2-2XJSJK, demoed as Nothing Selected).',
      'orchestration-decisions-dialog':
        'Show All Decisions… dialog opened from the cataloged OrchestrationInspector overview (HS2-77SRHC, demoed in place).',
      'orchestration-template-dialog':
        'Use Template… dialog opened from the cataloged OrchestrationToolbar (HS2-A4RVYA, demoed in place in every state).',
      'orchestration-template-settings':
        'Templates section of the cataloged OrchestrationSettings (HS2-1XCW6N, demoed there: rows, empty, loading, unreadable, retiring).',
      'orchestration-template-editor':
        'Template editor dialog opened from the Templates section of the cataloged OrchestrationSettings (HS2-1XCW6N, demoed in place in every state).',
      'orchestration-template-button':
        'Use Template… button rendered within the cataloged OrchestrationToolbar and OrchestrationTimelineView (HS2-A4RVYA, demoed).',
      'worker-git-status-dialog':
        'Git Status dialog opened from a worker card location in the cataloged WorkerColumns (HS2-F27PB6, demoed in place for each location state).',
      'orchestration-trigger-dialog':
        'Triggers… dialog opened from the cataloged OrchestrationToolbar (HS2-KXKA7X, demoed in place in every state).',
      'schedule-recurrence-fields':
        'Recurrence fields rendered within the cataloged CommandScheduleDialog and the Triggers… setup (HS2-SEEMXR, demoed in both).',
      'template-input-field':
        'Typed template input rendered within Use Template… and the Triggers… setup, both opened from the cataloged OrchestrationToolbar (HS2-40GPZK, demoed in both).',
      'orchestration-trigger-button':
        'Triggers… button rendered within the cataloged OrchestrationToolbar (HS2-KXKA7X, demoed).',
      'orchestration-home-outage':
        'Home site unavailable banners of the cataloged OrchestrationTimelineView (HS2-EX594V, demoed as Home Site Unavailable).',
      'orchestration-plan-problem':
        'Plan conflict or damaged plan banner of the cataloged OrchestrationTimelineView (HS2-F1BKQ0, demoed as Plan Conflict).',
      'orchestration-validation-section':
        'Validation section of the cataloged OrchestrationInspector, rendered for a card with validation steps (HS2-9XJEZC, demoed).',
      'orchestration-plan-section':
        'Plan section of the cataloged OrchestrationInspector, rendered for every selected card (HS2-15G5T4, demoed).',
      'orchestration-project-actions':
        'Project and site action menu entries of the cataloged OrchestrationSettings Projects tree and its inspector detail (HS2-M1T6KN, demoed).',
      'sidebar-panel': 'Panel-parts contract and standalone Pane wrapper behind the cataloged sidebars and AppShell.',
      'notification-inspector': 'Empty notification-mode inspector chrome rendered within the cataloged AppShell.',
      'attachment-context-menu': 'Context menu rendered by the demoed attachment surfaces (inspector/gallery).',
      'corrupt-ticket-row': 'Parse-error row variant rendered within TicketList (demoed).',
      'flow-back-button': 'Shared back affordance rendered inside multi-step dialogs/flows.',
      'lucide-icon-picker': 'Icon-picker sub-control of CommandSettingsEditor (demoed).',
      'project-restore-error': 'Project-restore failure state rendered within AppShell (demoed).',
      'project-tab-context-menu': 'Context menu for ProjectTabBar (demoed via ProjectTabBar).',
      'live-ci-context-menu':
        'Clear CI Status context menu for ProjectLiveSection (HS2-7PSBHQ; demoed via ProjectLiveSection).',
      'provider-model-effort-menu':
        'Shared Provider/Model/Effort submenu composed into DriveOptionsMenu and AIConversation (demoed).',
      'repository-setup': 'Initialize/remote setup steps rendered within RepositoryStatusPopover (demoed).',
      'reader-overlay-surfaces':
        'Internal typed composition boundary for individually cataloged reader, dialog, menu, gallery, and transient surfaces.',
      'server-busy-bars': 'Small server-activity indicator composed into headers/banners.',
      'server-busy-message':
        'Loading-activity pill shown under the server-busy bars when its General setting is on (HS2-2G1Y8X).',
      'ticket-duplicate-backlinks': 'Duplicate-of backlink panel rendered within TicketInfoPanel (demoed).',
      'ticket-empty-state': 'Empty-collection state rendered within TicketList (demoed).',
      'ticket-field-conflict': 'Concurrent-edit conflict affordance rendered within the inspector editors (demoed).',
      'ticket-inspector-panel':
        'Scrolling content column composed by every inspector tab panel (TicketInfoPanel, TicketTimeline, TicketCodeReview, TicketAttachments, and the skeleton), each demoed in both presentations.',
      'ticket-inspector-placeholder': 'No-selection placeholder rendered within the AppShell inspector (demoed).',
      'ticket-inspector-surface':
        'State adapter composing the cataloged TicketInspector and its placeholder/corrupt variants.',
      'ticket-notes': 'Notes section composed into TicketInspector / TicketInfoPanel (demoed).',
      'ticket-row-context-menu': 'Context menu for TicketRow (demoed via TicketList/TicketBoard).',
      'ticket-group-context-menu': 'Group header menu for TicketGroup (demoed via TicketGroup).',
      'ticket-source-icon':
        'Source identity glyph composed into the cataloged TicketRow, TicketInspector, and TicketSourcesSettings demos.',
      'ticket-source-color-picker':
        'Project-local color grid rendered inside the cataloged TicketSourcesSettings and provider connection editor demos.',
      'ticket-tag-editor':
        'Tag-editing helpers composed into TicketInfoPanel (demoed); TagPicker is the standalone entry.',
      'grid-sidebar-group':
        'Shared project group (header, divider, page body) rendered on every page of the cataloged TerminalOperationsSidebar.',
      'grid-sidebar-triage-row':
        'Triage page body rendered within the cataloged TerminalOperationsSidebar (Page: Triage).',
      'workspace-composition-surfaces':
        'Internal typed composition boundary whose constituent production surfaces are cataloged individually.',
      'workspace-controls':
        'Toolbar zone content (identity, view-mode, sort, selection, search, overflow groups) of the cataloged WorkspaceHeader; declared in ai/component-composition.generated.json.',
      'project-strip-actions':
        'TabBar and Toolbar zone content (dashboard modes, Add project) of the cataloged ProjectTabBar; declared in ai/component-composition.generated.json.',
      // HS2-MYCPKZ: modules split out of multi-component files so each exports one component.
      'active-claim-indicator':
        'Live-claim symbol rendered within TicketRow and LiveClaimNotice (both demo every claim state).',
      'active-claim-spinner':
        'Indeterminate live-claim spinner composed by ActiveClaimIndicator (demoed via TicketRow).',
      'claim-eta': 'Live-claim ETA label rendered within TicketRow and LiveClaimNotice (demoed via TicketRow).',
      'add-project-action':
        'Add project TabBar action of the cataloged ProjectTabBar; declared in ai/component-composition.generated.json.',
      'empty-trash-action':
        'Empty Trash Toolbar zone action of the cataloged WorkspaceHeader; declared in ai/component-composition.generated.json.',
      'ticket-view-action':
        'Ticket view Toolbar zone action of the cataloged WorkspaceHeader and TerminalTicketRail; declared in ai/component-composition.generated.json.',
      'workspace-identity':
        'Identity Toolbar zone content of the cataloged WorkspaceHeader; declared in ai/component-composition.generated.json.',
      'quick-ticket-launcher':
        'Launcher of the cataloged QuickTicketComposer placed in the WorkspaceHeader toolbar; declared in ai/component-composition.generated.json.',
      'ai-content-feedback': 'Feedback control beside the cataloged AIContentLabel within AIConversation (demoed).',
      'ai-conversation-toolbar':
        'Host-toolbar part of the cataloged AIConversation, published through its catalog entry (demoed).',
      'app-message-state': 'Application message state rendered within the cataloged AppShell (demoed in App Chrome).',
      'project-opening-state': 'Project-opening state rendered within the cataloged AppShell (demoed in App Chrome).',
      'project-restore-state': 'Project-restore state rendered within the cataloged AppShell (demoed in App Chrome).',
      'app-tab-context-menu': 'Context menu for the app tabs of ProjectTabBar, opened through AppTabMenuSurface.',
      'blocked-badge': 'Blocked badge rendered within TicketRow and TicketInfoPanel beside the cataloged StatusBadge.',
      'diff-tool-missing-notice':
        'Missing diff tool notice rendered within the cataloged TicketCodeReview and ChangeEvidenceDialog.',
      'disabled-badge':
        'Disabled badge rendered within the cataloged TicketSourcesSettings and AccountsSettings demos.',
      'settings-detail':
        'Quiet detail text rendered within the cataloged TicketSourcesSettings and AccountsSettings demos.',
      'duplicate-ticket-item':
        'Duplicate ticket row rendered within TicketDuplicateBacklinks and TicketDuplicateTarget.',
      'ticket-duplicate-target': 'Duplicate-of target panel rendered within TicketInfoPanel (demoed).',
      'feedback-prompt': 'Feedback prompt rendered within the notes of TicketInfoPanel (demoed).',
      'note-editor': 'Note editor rendered within the notes of TicketInfoPanel (demoed).',
      'respond-to-feedback-button': 'Respond to feedback action rendered within the notes of TicketInfoPanel (demoed).',
      'gallery-volume-panel': 'Video volume panel of the cataloged AttachmentGallery (demoed).',
      'hs1-cleanup-banner':
        'Hot Sheet 1 cleanup banner rendered within AppShell (demoed with the HS1 migration banner).',
      'hs1-job-details-dialog': 'Job details dialog opened from Hs1JobBanner (demoed with the HS1 migration banner).',
      'hs1-registration-repair-banner':
        'Hot Sheet 1 registration repair banner rendered within AppShell (demoed with the HS1 migration banner).',
      'hs1-source-path': 'Detected source path value rendered within the cataloged Hs1MigrationDialog (demoed).',
      'panel-collapse-control': 'Collapse control rendered by the standalone TerminalTicketRail panel surface.',
      'permission-request-popup': 'Popup wrapper around the cataloged PermissionRequestCard (demoed).',
      'provider-setup-back-button':
        'Back control rendered within the cataloged ProviderSetupForm flow of TicketSourceSetupDialog.',
      'remote-project-dialog': 'Remote variant of the cataloged ProjectDialog (demoed in the project dialog demo).',
      'repository-file-context-menu':
        'File context menu rendered within the cataloged RepositoryStatusPopover and ChangeEvidenceDialog.',
      'repository-file-rows':
        'Changed-file rows rendered within the cataloged RepositoryStatusPopover and ChangeEvidenceDialog.',
      'saved-view-context-menu': 'Saved-view context menu opened from the cataloged ViewNavigation.',
      'saved-view-delete-dialog':
        'Delete confirmation opened for a saved view from the cataloged SavedViewDialog flow.',
      'terminal-card':
        'Terminal tile card rendered within the cataloged TerminalDashboard and FixedAspectTerminalCard.',
      'terminal-tile-state':
        'Busy, idle, or exited state label rendered within TerminalCard and the workspace grid chat card.',
      'terminal-dashboard-controls':
        'Workspace grid toolbar controls rendered beside the cataloged TerminalDashboard in AppShell.',
      'terminal-visibility-controls': 'Terminal visibility toggles rendered within TerminalDashboardControls.',
      'terminal-preview': 'Framed scaled terminal preview composed into the project close dialog.',
      'terminal-session': "The terminal drawer's dedicated keep-alive terminal, rendered within TerminalDrawer.",
      'ticket-search-date-helper': 'Date helper of the cataloged TicketSearchField (demoed).',
      'ticket-search-form-field':
        'Form-field variant of the cataloged TicketSearchField used by SavedViewDialog (demoed).',
      'ticket-search-help': 'Syntax help of the cataloged TicketSearchField (demoed).',
      'ticket-search-surface-state':
        'Live state region shared by the cataloged TicketSearchField and its form-field variant.',
      'ticket-tag-popover-content': 'Tag popover content of TicketTagEditor within TicketInfoPanel (demoed).',
      'ai-conversation-surface': 'Internal typed composition boundary around the cataloged AIConversation.',
      'app-tab-menu-surface': 'Internal typed composition boundary around AppTabContextMenu.',
      'attachment-context-menu-surface': 'Internal typed composition boundary around AttachmentContextMenu.',
      'change-evidence-surface': 'Internal typed composition boundary around the cataloged ChangeEvidenceDialog.',
      'command-dialog-surface': 'Internal typed composition boundary around the cataloged CommandRunDialog.',
      'compatibility-banner-surface': 'Internal typed composition boundary around the cataloged ConnectionStateBanner.',
      'connection-details-surface': 'Internal typed composition boundary around the cataloged ConnectionDetailsDialog.',
      'gallery-surface': 'Internal typed composition boundary around the cataloged AttachmentGallery.',
      'not-working-surface': 'Internal typed composition boundary around the cataloged NotWorkingDialog.',
      'permission-popup-surface': 'Internal typed composition boundary around PermissionRequestPopup.',
      'reader-layer-surface': 'Internal typed composition boundary around the cataloged TicketReader and its dialogs.',
      'repository-status-surface': 'Internal typed composition boundary around the cataloged RepositoryStatusPopover.',
      'ticket-context-menu-surface':
        'Internal typed composition boundary around the ticket row and group context menus.',
      'global-workspace-surface':
        'Internal typed composition boundary whose constituent production surfaces are cataloged individually.',
      'project-terminal-drawer-surface': 'Internal typed composition boundary around the cataloged TerminalDrawer.',
      'sidebar-surface': 'Internal typed composition boundary whose constituent sidebars are cataloged individually.',
      'unavailable-terminal-drawer':
        'Unavailable-project terminal drawer placeholder rendered within the cataloged AppShell.',
      // HS2-FY0D9M: the last parts split out of the cataloged dialogs' modules.
      'hs1-job-banner':
        'Background import/backup job banner demoed in every job state beside the cataloged HS1 migration dialog and banner.',
      'terminal-visibility-name-dialog':
        'Add/rename group prompt opened from the cataloged TerminalVisibilityDialog (demoed in its demo).',
    };
    const componentsDir = fileURLToPath(new URL('../components', import.meta.url));
    const files = readdirSync(componentsDir).filter((name) => name.endsWith('.tsx') && !name.endsWith('.test.tsx'));
    const catalogIds = new Set(flattenCatalog().map((entry) => entry.id));
    const catalogNames = new Set(flattenCatalog().map((entry) => entry.name));
    const unaccounted: string[] = [];
    for (const file of files) {
      const base = file.slice(0, -'.tsx'.length);
      if (catalogIds.has(base)) continue;
      const source = readFileSync(`${componentsDir}/${file}`, 'utf8');
      const exports = [...source.matchAll(/export (?:function|const) ([A-Z]\w*)/g)].map((match) => match[1]);
      if (exports.some((name) => catalogNames.has(defined(name)))) continue;
      if (!EXEMPT[base]) unaccounted.push(base);
    }
    expect(unaccounted, 'components neither cataloged nor exempt (add a ux-demo entry or an exemption reason)').toEqual(
      [],
    );
    // No stale exemptions: every exempt module still exists and is genuinely not otherwise cataloged.
    for (const base of Object.keys(EXEMPT)) {
      expect(files, `exempt component ${base} no longer exists`).toContain(`${base}.tsx`);
      expect(catalogIds.has(base), `exempt component ${base} is now cataloged by id — remove the exemption`).toBe(
        false,
      );
    }
  });

  it('declares the rendering source module on every selection catalog entry (HS2-R9GQJE)', () => {
    // Kerf's doctor judges an app component's CSS and markup ownership only through its `source`.
    const root = fileURLToPath(new URL('../../', import.meta.url));
    for (const entry of componentCatalogExtension.entries as Array<{ id: string; source?: string }>) {
      expect(entry.source, entry.id).toMatch(/^src\/components\/[a-z0-9-]+\.tsx$/);
      expect(existsSync(join(root, entry.source!)), `${entry.id} source ${entry.source}`).toBe(true);
    }
  });

  // App-only wrappers and zone content declared in the composition extension but absent from the demo catalog.
  const COMPOSITION_ONLY_MODULES = new Set(['workspace-controls', 'project-strip-actions', 'main-shell']);

  it('keeps the app composition catalog aligned with the catalog extension, sources, and Kerf roots (HS2-N5G6JS)', () => {
    const root = fileURLToPath(new URL('../../', import.meta.url));
    const composition = JSON.parse(readFileSync(`${root}ai/component-composition.generated.json`, 'utf8')) as {
      package: string;
      compatibility: { componentCatalog: string; identity: string };
      entries: Array<{
        key: string;
        package: string;
        id: string;
        name: string;
        source: string;
        styleSources?: string[];
        rendersAs?: string[];
        parents: { mode: string; entries: string[] };
        zones: Array<{ id: string; jsx?: { prop: string }; accepts: string[] }>;
        boundaries: { rootClass: string | null; publicClasses: string[]; placeableClasses?: string[] };
      }>;
    };
    const kerf = JSON.parse(readFileSync(`${root}node_modules/@kerfjs/ui/ai/component-composition.json`, 'utf8')) as {
      entries: Array<{ key: string }>;
    };
    const kerfKeys = new Set(kerf.entries.map((entry) => entry.key));
    const profile = JSON.parse(readFileSync(`${root}.kerf-ui-profile.json`, 'utf8')) as {
      catalogs?: Array<{ package: string; selection?: { path: string }; composition: { path: string } }>;
    };
    const doctor = JSON.parse(readFileSync(`${root}.kerf-ui-doctor.json`, 'utf8')) as {
      ownership?: string;
      ownershipContext?: string;
    };
    expect(doctor.ownership).toBe('component');
    // A sibling component's, or another package's, class as selector context or inside :has() fails
    // the doctor too (HS2-1GWX47, HS2-R9GQJE).
    expect(doctor.ownershipContext).toBe('any-package');
    expect(composition.package).toBe('hotsheet-web');
    expect(composition.compatibility).toEqual({
      componentCatalog: './component-catalog-extension.json',
      identity: 'package:id',
    });
    expect(profile.catalogs).toEqual([
      {
        package: 'hotsheet-web',
        selection: { path: 'ai/component-catalog-extension.json', schemaVersion: 1 },
        composition: { path: 'ai/component-composition.generated.json', schemaVersion: 1 },
      },
    ]);
    const extensionIds = new Map(
      (
        componentCatalogExtension as { entries: Array<{ id: string; name: string; publicClasses: string[] }> }
      ).entries.map((entry) => [entry.id, entry]),
    );
    // The doctor reads the catalog generated from kerf.components.json (HS2-BHQWK6), which also lists every
    // cataloged component; the composition-only wrappers are among its entries.
    expect(composition.entries.map((entry) => entry.id)).toEqual(
      expect.arrayContaining([
        'main-shell',
        'terminal-ticket-rail',
        'add-project-action',
        'empty-trash-action',
        'project-dashboard-modes',
        'quick-ticket-launcher',
        'ticket-search-field',
        'ticket-view-action',
        'workspace-controls',
        'workspace-identity',
      ]),
    );
    for (const [id, prop] of [
      ['main-shell', 'headerActions'],
      ['terminal-ticket-rail', 'controls'],
    ] as const) {
      const entry = composition.entries.find((candidate) => candidate.id === id);
      expect(entry?.zones).toEqual([expect.objectContaining({ id: prop, jsx: { prop }, accepts: ['KerfUiContent'] })]);
    }
    const workspaceControls = composition.entries.find((entry) => entry.id === 'workspace-controls');
    expect(workspaceControls?.rendersAs ?? []).toEqual([]);
    expect(workspaceControls?.parents).toEqual({ mode: 'any', entries: [] });
    for (const entry of composition.entries) {
      expect(entry.key).toBe(`hotsheet-web:${entry.id}`);
      expect(entry.package).toBe('hotsheet-web');
      // An entry is either a cataloged component of its own or a named export of a cataloged module.
      const cataloged = extensionIds.get(entry.id),
        moduleId = entry.source.replace(/^src\/components\//, '').replace(/\.tsx$/, '');
      if (cataloged) {
        expect(cataloged.name, entry.id).toBe(entry.name);
        expect(cataloged.publicClasses, entry.id).toEqual(entry.boundaries.publicClasses);
      } else
        expect(
          extensionIds.has(moduleId) || COMPOSITION_ONLY_MODULES.has(moduleId),
          `${entry.id} must come from a cataloged module`,
        ).toBe(true);
      expect(existsSync(`${root}${entry.source}`), entry.source).toBe(true);
      expect(readFileSync(`${root}${entry.source}`, 'utf8')).toContain(`export function ${entry.name}(`);
      // Kerf doctor component ownership (HS2-HGAH8E): an entry owns exactly the stylesheets its module imports.
      const sourceText = readFileSync(`${root}${entry.source}`, 'utf8'),
        sourceDirectory = entry.source.replace(/[^/]+$/, '');
      if (entry.styleSources)
        expect(entry.styleSources, entry.id).toEqual(
          [...sourceText.matchAll(/^import '\.\/([\w.-]+\.css)';$/gm)].map((match) => `${sourceDirectory}${match[1]}`),
        );
      for (const rootKey of entry.rendersAs ?? []) expect(kerfKeys.has(rootKey), rootKey).toBe(true);
      if (entry.boundaries.rootClass) expect(entry.boundaries.publicClasses).toContain(entry.boundaries.rootClass);
    }
  });

  it('records the planned ProjectSidebar composition', () => {
    expect(findDemo('project-sidebar')?.uses).toEqual([
      'button',
      'toolbar',
      'project-summary',
      'project-live-section',
      'repository-summary',
      'view-navigation',
      'command-navigation',
      'drive-control',
      'drive-options-menu',
      'list',
      'list-item',
      'list-header',
      'paged-view',
      'host-resource-summary',
      'host-stats-page',
      'host-callouts',
    ]);
    expect(demosUsing('drive-control').map((entry) => entry.id)).toEqual(['project-sidebar', 'ai-conversation']);
  });

  it('serves UX markup only when development is explicitly enabled', async () => {
    const dev = await createDevApp(true).request('/ux-demo');
    expect(dev.status).toBe(200);
    expect(await dev.text()).toContain('/src/ux-demo/main.tsx');
    expect((await createDevApp(false).request('/ux-demo')).status).toBe(404);
  });

  it('offers and resets the AppShell presentation and focus-ring settings (HS2-8ZJMCE)', () => {
    const form = String(AppShellSettings());
    expect(form).toContain('data-settings="app-shell"');
    expect(form).toContain('name="presentation"');
    expect(form).toContain('name="overlay-open"');
    expect(form).toContain('data-action="reset-settings"');
    appShellSettings.presentation.value = 'viewport';
    appShellSettings.overlayOpen.value = true;
    resetAppShellDemo();
    expect([appShellSettings.presentation.value, appShellSettings.overlayOpen.value]).toEqual(['framed', false]);
  });

  it('HS2-H0QGK7 stages the unavailable-project shell with empty regions and disabled controls', () => {
    expect(String(AppShellSettings())).toContain('name="project-unavailable"');
    appShellSettings.projectUnavailable.value = true;
    try {
      const html = String(AppShellDemo());
      for (const region of ['sidebar', 'inspector', 'drawer'])
        expect(html).toContain(`data-project-unavailable-region="${region}"`);
      // The main panel explains the cause plainly; the raw error stays behind Technical Details (HS2-ZKAVZZ).
      expect(html).toContain('Project Folder Not Found');
      expect(html).toContain('data-project-unavailable-cause="folder-missing"');
      expect(html).toContain('title="Unavailable because Hot Sheet 2 could not be opened"');
      expect(html).not.toContain('data-action="expand-ticket-composer"');
      expect(String(AppShellSettings())).toContain('name="unavailable-cause"');
      appShellSettings.unavailableCause.value = 'server-unreachable';
      expect(String(AppShellDemo())).toContain('data-project-unavailable-cause="server-unreachable"');
      appShellSettings.unavailableCause.value = 'unknown';
      expect(String(AppShellDemo())).toContain('The older server only supports schema 2.');
      // Technical Details opens in the EmptyState's start-aligned secondary region (HS2-1ZKMS9).
      expect(String(AppShellSettings())).toContain('name="unavailable-details-open"');
      expect(String(AppShellDemo())).not.toMatch(/<details[^>]*data-project-unavailable-details[^>]*\bopen\b/);
      appShellSettings.unavailableDetailsOpen.value = true;
      expect(String(AppShellDemo())).toMatch(/<details[^>]*data-project-unavailable-details[^>]*\bopen\b/);
    } finally {
      resetAppShellDemo();
    }
    expect(appShellSettings.projectUnavailable.value).toBe(false);
    expect(appShellSettings.unavailableCause.value).toBe('folder-missing');
    expect(appShellSettings.unavailableDetailsOpen.value).toBe(false);
  });

  it('projects the reader demo title-editing state into TicketReader (HS2-0VFPD5)', () => {
    expect(String(TicketReaderDemo())).not.toContain('ticket-inspector__title-input');
    readerTitleDraft.value = 'Draft reader title';
    readerTitleEditing.value = true;
    try {
      const editing = String(TicketReaderDemo());
      expect(editing).toContain('class="ticket-inspector__title-input ticket-inspector__title-input--reader"');
      expect(editing).toContain('data-title-mirror="Draft reader title"');
      expect(editing).toContain('>Draft reader title</textarea>');
    } finally {
      readerTitleEditing.value = false;
      readerTitleDraft.value = READER_TITLE_INITIAL;
      readerTitle.value = READER_TITLE_INITIAL;
    }
  });

  it('shows a linked reader overlap as the inspector conflict card beneath its field (HS2-JT2AFG)', () => {
    // The state opens from the demo link, since the modal reader covers the settings rail.
    expect(readerFieldConflictFromSearch('?component=ticket-reader&field-conflict=details')).toBe('details');
    expect(readerFieldConflictFromSearch('?component=ticket-reader&field-conflict=note')).toBe('note');
    expect(readerFieldConflictFromSearch('?component=ticket-reader&field-conflict=title')).toBe('none');
    expect(readerFieldConflictFromSearch('?component=ticket-reader')).toBe('none');
    expect(String(TicketReaderDemo())).not.toContain('data-component="ticket-field-conflict"');
    try {
      readerFieldConflict.value = 'details';
      const details = String(TicketReaderDemo());
      expect(details).toContain('data-conflict-field="details"');
      expect(details).toContain('Reader 2 of 2');
      expect(details).toContain('Use Theirs');
      expect(details).toContain('Apply Merged Value');
      // Beneath Details, never in the header above it (HS2-3TSEAX).
      expect(details.indexOf('data-action="edit-markdown"')).toBeGreaterThan(0);
      expect(details.indexOf('data-conflict-field="details"')).toBeGreaterThan(
        details.indexOf('data-action="edit-markdown"'),
      );
      readerFieldConflict.value = 'note';
      const note = String(TicketReaderDemo());
      expect(note).toContain('data-conflict-field="note:reader-note"');
      expect(note.indexOf('data-conflict-field="note:reader-note"')).toBeGreaterThan(
        note.indexOf('data-note-id="reader-note"'),
      );
    } finally {
      readerFieldConflict.value = 'none';
    }
  });

  it('renders the Drive button naming the backup while the default is at its limit (HS2-99S0ME)', () => {
    const demo = String(DriveControlDemo());
    expect(demo).toContain('Drive with Codex');
    expect(demo).toContain('Default at its limit');
    expect(demo).toContain('title="Drive with Claude Code. Codex is at its usage limit until 3:40 PM."');
  });

  it('renders the limit states of the chat banner and halt popup with Continue (HS2-NAR3Y0)', () => {
    aiConversationScenario.value = 'limited';
    const chat = String(AIConversationDemo());
    expect(chat).toContain('Conversation Unavailable');
    expect(chat).toContain('data-action="continue-conversation-elsewhere"');
    expect(chat).toContain('Continue with Claude');
    aiConversationScenario.value = 'failed';
    expect(String(AIConversationDemo())).not.toContain('continue-conversation-elsewhere');
    resetAIConversationDemo();
    haltedSessionDemoKind.value = 'limit';
    const halt = String(HaltedSessionPopupDemo());
    expect(halt).toContain('data-action="continue-halted-session"');
    expect(halt).toContain('Continue with Claude Code');
    haltedSessionDemoKind.value = 'terminal';
    expect(String(HaltedSessionPopupDemo())).not.toContain('continue-halted-session');
  });

  it('offers Reset in the inspector, conversation, composer, and transition settings (HS2-X1SM48)', () => {
    for (const form of [
      TicketInspectorSettings(),
      AIConversationSettings(),
      QuickTicketComposerSettings(),
      ContentTransitionSettings(),
    ])
      expect(String(form)).toContain('data-action="reset-settings"');
    inspectorLiveClaim.value = 'overrun';
    inspectorJobs.value = true;
    composerMultipleSources.value = false;
    aiConversationPresentation.value = 'embedded';
    aiConversationChatHeight.value = 'short';
    aiConversationScenario.value = 'failed';
    aiConversationDemoOpen.value = false;
    transitionStyle.value = 'crossfade';
    transitionSide.value = 'b';
    transitionDirection.value = 'backward';
    resetTicketInspectorDemo();
    resetQuickTicketComposerDemo();
    resetAIConversationDemo();
    resetContentTransitionDemo();
    expect({
      liveClaim: inspectorLiveClaim.value,
      jobs: inspectorJobs.value,
      multipleSources: composerMultipleSources.value,
      presentation: aiConversationPresentation.value,
      chatHeight: aiConversationChatHeight.value,
      scenario: aiConversationScenario.value,
      open: aiConversationDemoOpen.value,
      style: transitionStyle.value,
      side: transitionSide.value,
      direction: transitionDirection.value,
    }).toEqual({
      liveClaim: 'none',
      jobs: false,
      multipleSources: true,
      presentation: 'dialog',
      chatHeight: 'full',
      scenario: 'streaming',
      open: true,
      style: 'push',
      side: 'a',
      direction: 'forward',
    });
  });

  it('resets every canonical TagChip demo setting', () => {
    tagChipSettings.label.value = 'changed';
    tagChipSettings.variant.value = 'danger';
    tagChipSettings.appearance.value = 'accent';
    tagChipSettings.size.value = 'large';
    tagChipSettings.removable.value = false;
    tagChipSettings.pill.value = false;
    tagChipSettings.disabled.value = true;
    tagChipSettings.event.value = 'Changed';
    resetTagChipDemo();
    expect({
      label: tagChipSettings.label.value,
      variant: tagChipSettings.variant.value,
      appearance: tagChipSettings.appearance.value,
      size: tagChipSettings.size.value,
      removable: tagChipSettings.removable.value,
      pill: tagChipSettings.pill.value,
      disabled: tagChipSettings.disabled.value,
      event: tagChipSettings.event.value,
    }).toEqual({
      label: 'needs-design',
      variant: 'neutral',
      appearance: 'filled',
      size: 'small',
      removable: true,
      pill: false,
      disabled: false,
      event: 'No actions yet',
    });
  });

  it('resets every canonical StatusBadge demo setting', () => {
    statusBadgeSettings.status.value = 'verified';
    statusBadgeSettings.showIcon.value = false;
    statusBadgeSettings.appearance.value = 'plain';
    statusBadgeSettings.compact.value = true;
    resetStatusBadgeDemo();
    expect({
      status: statusBadgeSettings.status.value,
      showIcon: statusBadgeSettings.showIcon.value,
      appearance: statusBadgeSettings.appearance.value,
      compact: statusBadgeSettings.compact.value,
    }).toEqual({ status: 'started', showIcon: true, appearance: 'filled', compact: false });
  });

  it('offers and resets every repository-status headline scenario', () => {
    const settings = String(RepositoryStatusPopoverSettings());
    const demo = String(RepositoryStatusPopoverDemo());
    // Kerf's CatalogExample owns the specimen frame; the app keeps no demo stage CSS (HS2-WQ2T92).
    expect(demo).toContain('data-repository-status-demo');
    expect(demo).toContain('data-catalog-example');
    for (const scenario of ['clean', 'dirty', 'ahead', 'behind', 'diverged', 'conflicted', 'error'])
      expect(settings).toContain(`value="${scenario}"`);
    expect(
      (['clean', 'dirty', 'ahead', 'behind', 'diverged', 'conflicted'] as const).map((scenario) => [
        scenario,
        repositoryStatusForScenario(scenario),
      ]),
    ).toMatchObject([
      ['clean', { ahead: 0, behind: 0, conflicted: 0, clean: true }],
      ['dirty', { ahead: 0, behind: 0, conflicted: 0, clean: false }],
      ['ahead', { ahead: 2, behind: 0, conflicted: 0 }],
      ['behind', { ahead: 0, behind: 2, conflicted: 0 }],
      ['diverged', { ahead: 2, behind: 1, conflicted: 0 }],
      ['conflicted', { conflicted: 1 }],
    ]);
    expect(repositoryStatusForScenario('error')).toBeNull();
    repositoryDemoScenario.value = 'clean';
    repositoryDemoRemote.value = 'unknown';
    resetRepositoryStatusDemo();
    expect(repositoryDemoScenario.value).toBe('conflicted');
    expect(repositoryDemoRemote.value).toBe('changed');
  });

  it('offers every remote freshness state in the repository-status demo (HS2-QFCZFM)', () => {
    const settings = String(RepositoryStatusPopoverSettings());
    const states = {
      changed: 'changed',
      current: 'current',
      unknown: 'unknown',
      unchecked: 'unchecked',
      no_upstream: 'unavailable',
    } as const;
    for (const [remote, state] of Object.entries(states)) {
      expect(settings).toContain(`value="${remote}"`);
      expect(remoteFreshnessForDemo(remote as keyof typeof states).state).toBe(state);
      repositoryDemoRemote.value = remote as keyof typeof states;
      expect(String(RepositoryStatusPopoverDemo())).toContain(`data-remote-freshness="${state}"`);
    }
    resetRepositoryStatusDemo();
  });

  it('offers and resets every server compatibility detail state', () => {
    const settings = String(ConnectionDetailsDialogSettings()),
      scenarios = [
        'source-stale',
        'revision-mismatch',
        'server-too-old-safe',
        'server-too-old-manual',
        'client-too-old',
        'unknown',
      ] as const;
    for (const scenario of scenarios) expect(settings).toContain(`value="${scenario}"`);
    expect(scenarios.map((scenario) => connectionDetailsAssessment(scenario).kind)).toEqual([
      'compatible',
      'compatible',
      'server_too_old',
      'server_too_old',
      'client_too_old',
      'unknown',
    ]);
    connectionDetailsScenario.value = 'unknown';
    resetConnectionDetailsDemo();
    expect(connectionDetailsScenario.value).toBe('source-stale');
  });

  it('resets every canonical TicketRow demo setting', () => {
    ticketRowSettings.title.value = 'Changed';
    ticketRowSettings.status.value = 'verified';
    ticketRowSettings.priority.value = 'urgent';
    ticketRowSettings.category.value = 'bug';
    ticketRowSettings.tags.value = 'one';
    ticketRowSettings.upNext.value = false;
    ticketRowSettings.upNextUnsupported.value = true;
    ticketRowSettings.blocked.value = true;
    ticketRowSettings.needsReview.value = true;
    ticketRowSettings.selected.value = true;
    ticketRowSettings.busy.value = false;
    ticketRowSettings.categoryIcon.value = 'bug';
    ticketRowSettings.categoryColor.value = '#ef4444';
    ticketRowSettings.showSourceIcon.value = false;
    ticketRowSettings.agentName.value = 'Codex';
    ticketRowSettings.updatedLabel.value = 'Now';
    ticketRowSettings.event.value = 'Changed';
    resetTicketRowDemo();
    expect({
      title: ticketRowSettings.title.value,
      status: ticketRowSettings.status.value,
      priority: ticketRowSettings.priority.value,
      category: ticketRowSettings.category.value,
      tags: ticketRowSettings.tags.value,
      upNext: ticketRowSettings.upNext.value,
      upNextUnsupported: ticketRowSettings.upNextUnsupported.value,
      blocked: ticketRowSettings.blocked.value,
      needsReview: ticketRowSettings.needsReview.value,
      selected: ticketRowSettings.selected.value,
      busy: ticketRowSettings.busy.value,
      categoryIcon: ticketRowSettings.categoryIcon.value,
      categoryColor: ticketRowSettings.categoryColor.value,
      showSourceIcon: ticketRowSettings.showSourceIcon.value,
      agentName: ticketRowSettings.agentName.value,
      updatedLabel: ticketRowSettings.updatedLabel.value,
      event: ticketRowSettings.event.value,
    }).toEqual({
      title: 'Build the first client ticket list',
      status: 'started',
      priority: 'high',
      category: 'feature',
      tags: 'client, ux',
      upNext: true,
      upNextUnsupported: false,
      selected: false,
      blocked: false,
      needsReview: false,
      busy: true,
      categoryIcon: 'sparkles',
      categoryColor: '#3b82f6',
      showSourceIcon: true,
      event: 'No actions yet',
      agentName: 'Claude',
      updatedLabel: '1h ago',
    });
  });
});

describe('UX demo catalog metadata source (HS2-5CYRZB)', () => {
  it('takes every app-owned component name and description from the generated consumer catalog', () => {
    const records = new Map(componentCatalogExtension.entries.map((entry) => [entry.id, entry] as const));
    const recorded = flattenCatalog().filter((item) => records.has(item.id));
    expect(recorded.length).toBeGreaterThan(0);
    for (const item of recorded) {
      expect(item.name).toBe(records.get(item.id)?.name);
      expect(item.description).toBe(records.get(item.id)?.purpose);
    }
  });

  it('keeps catalog.ts free of duplicated purpose strings for recorded components', () => {
    const source = readFileSync(fileURLToPath(new URL('./catalog.ts', import.meta.url)), 'utf8');
    for (const entry of componentCatalogExtension.entries) expect(source).not.toContain(entry.purpose);
  });
});
