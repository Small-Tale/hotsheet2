import { readdirSync, readFileSync } from 'node:fs';
import { extname, join, relative, resolve } from 'node:path';

import ts from 'typescript';
import { describe, expect, it } from 'vitest';

import { defined } from './test-defined';

/**
 * Hot-path collections render through a keyed Kerf `each()` (HS2-7PRNC5). Kerf rebuilds a mount's
 * whole template on every pass; a keyed `each()` memoizes each row, so an app pass that changes
 * nothing in a list skips its rows (kerfjs docs/4 §4.5, "What a re-render costs"; KF-46KCJQ).
 *
 * This test finds every JSX `.map()` collection in non-test `.tsx` source: a `.map()` whose callback
 * returns JSX. Every site is pinned per `file#function` with its exact count and the reason it stays
 * a `.map()`. A new, moved or removed site fails until its entry is updated, so each new collection
 * gets a deliberate `each()`-or-`.map()` decision. See docs/ui-design-philosophy.md, "Collections".
 *
 * Reasons:
 * - `bounded`: a small, bounded set (a few chips, gauges, tabs or rows).
 * - `static`: a constant structural array. Kerf says to map these, since `each()` would stop
 *   tracking the signals their rows read.
 * - `dialog`: rendered only while its dialog, popover, panel or viewer is open.
 * - `menu`: picker or menu options, rendered only while the picker is open.
 * - `settings`: a settings page list, rendered only on that settings page.
 * - `view`: a secondary view (stats, systems, orchestration, repository, terminal dashboard),
 *   rendered only while that view is shown.
 * - `frame`: the outer frame (segments or columns) around rows that already render through `each()`.
 * - `transcript`: the current exchange and its controls, or content inside one keyed transcript row
 *   (HS2-P5FKWX).
 * - `fallback`: the unkeyed path of a keyed list, used only where no list key is passed.
 * - `demo`: the `/ux-demo` route.
 * - `follow-up HS2-…`: an unbounded collection whose conversion that ticket owns.
 */
const REASONS = new Set([
  'bounded',
  'static',
  'dialog',
  'menu',
  'settings',
  'view',
  'frame',
  'transcript',
  'fallback',
  'demo',
]);
const FOLLOW_UP = /^follow-up (HS2-[0-9A-Z]{6})$/;

const MAP_COLLECTIONS: Readonly<Record<string, readonly [number, string]>> = {
  'components/accounts-settings.tsx#AccountsSettings': [2, 'settings'],
  'components/ai-allowance-summary.tsx#AiAllowanceSummary': [2, 'bounded'],
  'components/ai-conversation.tsx#AIConversation': [3, 'transcript'],
  'components/ai-conversation.tsx#ConversationActivityGroup': [1, 'transcript'],
  'components/ai-conversation.tsx#ConversationMessageRow': [1, 'transcript'],
  'components/ai-tool-settings.tsx#AiToolSettings': [2, 'settings'],
  'components/attachment-gallery.tsx#AnnotationShape': [1, 'dialog'],
  'components/attachment-gallery.tsx#AttachmentGallery': [8, 'dialog'],
  'components/attachment-repair-dialog.tsx#AttachmentRepairDialog': [1, 'dialog'],
  'components/automation-settings.tsx#AutomationSettings': [2, 'settings'],
  'components/away-digest-dialog.tsx#AwayDigestDialog': [1, 'dialog'],
  'components/bulk-ticket-dialog.tsx#BulkTicketDialog': [1, 'dialog'],
  'components/change-evidence-dialog.tsx#ChangeEvidenceDialog': [1, 'dialog'],
  'components/claim-backend-dialog.tsx#ClaimBackendDialog': [1, 'dialog'],
  'components/claim-backend-settings.tsx#Bindings': [1, 'settings'],
  'components/claim-backend-settings.tsx#ClaimBackendSettings': [1, 'static'],
  'components/claim-backend-settings.tsx#Configurations': [1, 'settings'],
  'components/command-navigation.tsx#CommandNavigation': [2, 'static'],
  'components/command-run-dialog.tsx#CommandRunDialog': [1, 'dialog'],
  'components/command-settings-editor.tsx#CommandGroup': [1, 'settings'],
  'components/command-settings-editor.tsx#CommandSettingsEditor': [1, 'settings'],
  'components/confidence-calibration.tsx#ConfidenceCalibration': [2, 'view'],
  'components/phase-report.tsx#Body': [1, 'view'],
  'components/desktop-remote-dialog.tsx#DesktopRemoteDialog': [2, 'dialog'],
  'components/development-strategy-settings.tsx#DevelopmentStrategySettings': [1, 'settings'],
  'components/feature-settings.tsx#rows': [1, 'settings'],
  'components/feedback-prompt.tsx#FeedbackBlocks': [1, 'bounded'],
  'components/feedback-prompt.tsx#FeedbackPrompt': [2, 'bounded'],
  'components/glance-gauge.tsx#GlanceGauge': [1, 'bounded'],
  // HS2-2396Q3: one host section per server with an open tab, rendered only while Stats shows.
  'components/global-workspace-surface.tsx#GlobalWorkspaceSurface': [2, 'view'],
  'components/guidance-settings.tsx#GuidanceSettings': [17, 'settings'],
  'components/halted-session-popup.tsx#HaltedSessionPopup': [1, 'dialog'],
  'components/host-callouts.tsx#HostCallouts': [1, 'bounded'],
  'components/host-disk-settings.tsx#HostDiskSettings': [1, 'settings'],
  'components/host-stats-page.tsx#GpuDevices': [1, 'view'],
  'components/host-stats-page.tsx#storageCards': [2, 'view'],
  'components/hs1-job-details-dialog.tsx#Hs1JobDetailsDialog': [1, 'dialog'],
  'components/integration-policy-settings.tsx#IntegrationPolicySettings': [1, 'settings'],
  'components/job-details-body.tsx#JobDetailsBody': [3, 'dialog'],
  // HS2-SXAJFJ: at most 64 Jobs per checkout measured 3.2-3.6 ms per unrelated pass at 4x CPU.
  'components/jobs-list.tsx#JobsList': [2, 'bounded'],
  'components/keyboard-settings.tsx#KeyboardSettings': [2, 'settings'],
  'components/milestone-dialog.tsx#MilestoneDialog': [1, 'dialog'],
  'components/milestone-inspector.tsx#stats': [1, 'bounded'],
  'components/note-card.tsx#NoteCard': [1, 'bounded'],
  'components/note-delivery-popup.tsx#NoteDeliveryPopup': [1, 'dialog'],
  'components/note-repair-review.tsx#NoteRepairReview': [1, 'dialog'],
  // HS2-P4ZW5Q: one note's lines and changed spans, shown only while its repair question is open.
  'components/note-repair-review.tsx#NoteRepairVersion': [2, 'dialog'],
  'components/notification-center.tsx#NotificationCenter': [3, 'dialog'],
  'components/notification-navigation.tsx#notificationNavigationPanel': [1, 'static'],
  'components/notification-settings.tsx#NotificationSettings': [3, 'settings'],
  'components/orchestration-built-ahead-section.tsx#OrchestrationBuiltAheadSection': [1, 'view'],
  'components/orchestration-decisions-dialog.tsx#OrchestrationDecisionsDialog': [1, 'dialog'],
  'components/orchestration-home-outage.tsx#OrchestrationHomeOutage': [1, 'view'],
  'components/orchestration-inspector.tsx#Evidence': [2, 'view'],
  'components/orchestration-inspector.tsx#GateRelinks': [1, 'view'],
  'components/orchestration-inspector.tsx#IntegrationSection': [1, 'view'],
  'components/orchestration-inspector.tsx#RunSection': [1, 'view'],
  'components/orchestration-inspector.tsx#stateDetail': [2, 'view'],
  'components/orchestration-overview.tsx#OrchestrationOverview': [5, 'view'],
  'components/orchestration-pattern-field.tsx#OrchestrationPatternField': [1, 'settings'],
  'components/orchestration-policy-settings.tsx#OrchestrationPolicySettings': [2, 'settings'],
  'components/orchestration-project-detail.tsx#OrchestrationProjectDetail': [4, 'view'],
  'components/orchestration-project-detail.tsx#limitsSection': [1, 'view'],
  'components/orchestration-template-dialog.tsx#OrchestrationTemplateDialog': [1, 'dialog'],
  'components/orchestration-template-dialog.tsx#TemplateDetail': [4, 'dialog'],
  'components/orchestration-template-editor.tsx#OrchestrationTemplateEditor': [2, 'settings'],
  'components/orchestration-template-editor.tsx#StepPart': [2, 'settings'],
  'components/orchestration-template-settings.tsx#OrchestrationTemplateSettings': [1, 'settings'],
  'components/orchestration-trigger-dialog.tsx#OrchestrationTriggerDialog': [1, 'dialog'],
  'components/orchestration-trigger-dialog.tsx#Rows': [1, 'dialog'],
  'components/orchestration-trigger-dialog.tsx#TriggerDetail': [1, 'dialog'],
  'components/orchestration-trigger-dialog.tsx#WhatRuns': [1, 'dialog'],
  'components/orchestration-validation-section.tsx#OrchestrationValidationSection': [1, 'view'],
  'components/orchestration-why-not-running-section.tsx#OrchestrationWhyNotRunningSection': [1, 'view'],
  'components/pending-attachment-picker.tsx#PendingAttachmentPicker': [1, 'menu'],
  'components/permission-request-card.tsx#PermissionRequestCard': [1, 'bounded'],
  'components/permission-rules-settings.tsx#PermissionRulesSettings': [1, 'settings'],
  'components/permission-rules-settings.tsx#ruleRows': [1, 'settings'],
  'components/project-close-dialog.tsx#ProjectCloseDialog': [1, 'dialog'],
  'components/project-restore-error.tsx#ProjectRestoreError': [1, 'view'],
  'components/project-summary.tsx#ProjectSummary': [1, 'bounded'],
  'components/project-tab-bar.tsx#ProjectTabBar': [1, 'bounded'],
  'components/provider-queue-preview.tsx#ProviderQueuePreview': [1, 'settings'],
  'components/provider-setup-form.tsx#ProviderSetupForm': [4, 'settings'],
  'components/quick-ticket-composer.tsx#QuickTicketComposer': [1, 'bounded'],
  'components/registered-projects-settings.tsx#RegisteredProjectsSettings': [1, 'settings'],
  'components/remote-change-dialog.tsx#RemoteChangeDialog': [1, 'dialog'],
  'components/remote-change-settings.tsx#Bindings': [1, 'settings'],
  'components/remote-change-settings.tsx#Connections': [1, 'settings'],
  'components/remote-devices-settings.tsx#RemoteDevicesSettings': [2, 'settings'],
  'components/remote-project-dialog.tsx#RemoteProjectDialog': [1, 'dialog'],
  'components/repository-file-rows.tsx#RepositoryFileRows': [1, 'view'],
  'components/repository-size.tsx#CompactionPreview': [2, 'view'],
  'components/repository-size.tsx#RepositorySize': [1, 'view'],
  'components/repository-status-popover.tsx#milestoneCommitRows': [1, 'dialog'],
  'components/repository-status-popover.tsx#sidebar': [1, 'dialog'],
  'components/settings-navigation.tsx#renderGroup': [1, 'settings'],
  'components/standby-screen.tsx#StandbyScreen': [2, 'view'],
  'components/stats-dashboard.tsx#Bars': [1, 'view'],
  'components/stats-dashboard.tsx#StatsDashboard': [3, 'view'],
  'components/stats-overnight.tsx#StatsOvernight': [5, 'view'],
  'components/stats-projects-table.tsx#StatsProjectsTable': [2, 'view'],
  'components/stats-this-mac.tsx#StatsThisMac': [3, 'view'],
  'components/systems-inspector.tsx#SystemsInspector': [3, 'view'],
  'components/systems-sidebar.tsx#SystemsSidebar': [1, 'view'],
  'components/systems-sidebar.tsx#toolCapacitySection': [1, 'view'],
  'components/systems-view.tsx#SystemsView': [3, 'view'],
  'components/terminal-dashboard.tsx#Grid': [1, 'view'],
  'components/terminal-dashboard.tsx#TerminalDashboard': [1, 'view'],
  'components/terminal-drawer.tsx#TerminalDrawer': [2, 'bounded'],
  'components/terminal-key-bar.tsx#TerminalKeyBar': [3, 'static'],
  'components/terminal-visibility-dialog.tsx#TerminalVisibilityDialog': [2, 'dialog'],
  'components/terminal-visibility-dialog.tsx#projectSection': [1, 'dialog'],
  // HS2-TXYXYY: this tab adds about 6 ms of sampled work per equivalent flush at 40
  // attachments and 4x CPU. The profile found no repeatable typing delay to justify
  // changing active batch-label and filename editor identity.
  'components/ticket-attachments.tsx#TicketAttachments': [3, 'dialog'],
  'components/ticket-blockers.tsx#TicketBlockers': [1, 'bounded'],
  'components/ticket-board-column.tsx#TicketBoardColumn': [1, 'frame'],
  'components/ticket-board.tsx#TicketBoard': [1, 'frame'],
  'components/ticket-code-review.tsx#TicketCodeReview': [3, 'bounded'],
  'components/ticket-code-review.tsx#commitRefs': [1, 'bounded'],
  'components/ticket-duplicate-backlinks.tsx#TicketDuplicateBacklinks': [1, 'bounded'],
  'components/ticket-group-settings.tsx#TicketGroupSettings': [1, 'settings'],
  'components/ticket-guidance-settings.tsx#GuidanceRows': [1, 'settings'],
  'components/ticket-inspector-skeleton.tsx#ticketInspectorSkeletonPanel': [1, 'static'],
  'components/ticket-inspector.tsx#ticketInspectorPanel': [2, 'bounded'],
  'components/ticket-link-choice-dialog.tsx#TicketLinkChoiceDialog': [1, 'dialog'],
  'components/ticket-list.tsx#TicketList': [2, 'frame'],
  'components/ticket-reference-picker.tsx#TicketReferencePicker': [1, 'menu'],
  'components/ticket-row.tsx#ticketRows': [1, 'fallback'],
  'components/ticket-search-help.tsx#TicketSearchHelp': [2, 'static'],
  'components/ticket-source-color-picker.tsx#TicketSourceColorPicker': [1, 'static'],
  'components/ticket-sources-settings.tsx#TicketSourcesSettings': [1, 'settings'],
  'components/ticket-tag-editor.tsx#TicketTagEditor': [1, 'bounded'],
  // HS2-0BGD46: 40 entries measured about 0.4 ms per template pass in jsdom and render only on this tab.
  'components/ticket-timeline.tsx#TicketTimeline': [2, 'view'],
  'components/view-navigation.tsx#ViewNavigation': [1, 'static'],
  // HS2-SXAJFJ: one claim per worker plus at most 128 planned rows measured 12-14 ms per unrelated
  // pass at 4x CPU (3 ms unthrottled); tool steps no longer render the app (HS2-BWXC69).
  'components/worker-columns.tsx#WorkerCard': [1, 'bounded'],
  // HS2-F27PB6: one worker's changed files, capped at 500 by the server.
  'components/worker-git-status-dialog.tsx#WorkerGitStatusDialog': [1, 'dialog'],
  // HS2-15VJSS adds the Release Train blocks, one per linked Git source.
  // HS2-JXQJKR adds one starvation warning per linked source.
  // HS2-6HP49D adds one AI Work Focus status per linked source.
  'components/worker-columns.tsx#WorkerColumns': [10, 'bounded'],
  'components/worker-columns.tsx#WorkerCoverageSummary': [1, 'bounded'],
  // HS2-CATASJ: at most one MCP launch notice per installed AI tool.
  'features/hot-sheet-shell.tsx#HotSheetShell': [1, 'bounded'],
  'features/reader-layers-surface.tsx#readerLayersSurfaceProps': [1, 'bounded'],
  'theme-tile-art.tsx#mockup': [1, 'static'],
  'ux-demo/ai-conversation-demo.tsx#AIConversationDemo': [1, 'demo'],
  'ux-demo/components/action-log.tsx#ActionLog': [1, 'demo'],
  'ux-demo/choice-card-demo.tsx#ChoiceCardDemo': [1, 'demo'],
  'ux-demo/desktop-remote-dialog-demo.tsx#DesktopRemoteDialogDemo': [1, 'demo'],
  'ux-demo/device-enrollment-dialog-demo.tsx#DeviceEnrollmentDialogDemo': [1, 'demo'], // HS2-KQ8NEP
  'ux-demo/grid-sidebar-gauges-demo.tsx#GridSidebarGaugesDemo': [1, 'demo'],
  'ux-demo/guidance-settings-demo.tsx#GuidanceSettingsDemo': [1, 'demo'],
  'ux-demo/hs1-migration-banner-demo.tsx#Hs1MigrationBannerDemo': [1, 'demo'],
  'ux-demo/list-item-demo.tsx#ListItemDemo': [1, 'demo'],
  'ux-demo/markdown-preview-demo.tsx#MarkdownPreviewDemo': [1, 'demo'],
  'ux-demo/note-card-demo.tsx#NoteCardDemo': [2, 'demo'],
  'ux-demo/notification-card-demo.tsx#NotificationCardDemo': [1, 'demo'],
  'ux-demo/orchestration-settings-demo.tsx#TemplateEditorStates': [1, 'demo'],
  'ux-demo/orchestration-toolbar-demo.tsx#OrchestrationTemplateDialogDemo': [1, 'demo'],
  'ux-demo/orchestration-toolbar-demo.tsx#OrchestrationToolbarDemo': [1, 'demo'],
  'ux-demo/orchestration-toolbar-demo.tsx#OrchestrationTriggerDialogDemo': [1, 'demo'],
  'ux-demo/project-dialog-demo.tsx#ProjectDialogDemo': [1, 'demo'],
  'ux-demo/project-live-section-demo.tsx#ProjectLiveSectionDemo': [2, 'demo'],
  'ux-demo/provider-icon-demo.tsx#ProviderIconDemo': [2, 'demo'],
  'ux-demo/remote-auth-screen-demo.tsx#(module)': [1, 'demo'],
  'ux-demo/ticket-group-demo.tsx#TicketGroupDemo': [2, 'demo'],
};

const SOURCE_ROOT = resolve(import.meta.dirname);

function sourceFiles(root: string): string[] {
  return readdirSync(root, { withFileTypes: true }).flatMap((entry) => {
    const path = join(root, entry.name);
    if (entry.isDirectory()) return sourceFiles(path);
    if (extname(path) !== '.tsx') return [];
    return /\.(?:test|spec)\.tsx$/.test(path) ? [] : [path];
  });
}

function isJsx(expression: ts.Expression | undefined): boolean {
  if (!expression) return false;
  let node = expression;
  while (ts.isParenthesizedExpression(node)) node = node.expression;
  if (ts.isJsxElement(node) || ts.isJsxSelfClosingElement(node) || ts.isJsxFragment(node)) return true;
  if (ts.isConditionalExpression(node)) return isJsx(node.whenTrue) || isJsx(node.whenFalse);
  if (ts.isBinaryExpression(node)) return isJsx(node.right);
  return false;
}

function returnsJsx(callback: ts.ArrowFunction | ts.FunctionExpression): boolean {
  if (ts.isArrowFunction(callback) && !ts.isBlock(callback.body)) return isJsx(callback.body);
  let found = false;
  const visit = (node: ts.Node): void => {
    if (node !== callback.body && ts.isFunctionLike(node)) return;
    if (ts.isReturnStatement(node) && isJsx(node.expression)) found = true;
    ts.forEachChild(node, visit);
  };
  visit(callback.body);
  return found;
}

function owner(node: ts.Node): string {
  for (let parent = node.parent as ts.Node | undefined; parent !== undefined; parent = parent.parent) {
    if ((ts.isFunctionDeclaration(parent) || ts.isMethodDeclaration(parent)) && parent.name)
      return parent.name.getText();
    if ((ts.isArrowFunction(parent) || ts.isFunctionExpression(parent)) && ts.isVariableDeclaration(parent.parent))
      return parent.parent.name.getText();
  }
  return '(module)';
}

/** Counts JSX `.map()` collection sites per enclosing function name in one source file. */
function mapCollectionSites(fileName: string, text: string): Record<string, number> {
  // HS2-DENQWX: a matching property identifier spells map literally or uses a Unicode escape.
  if (!text.includes('map') && !text.includes('\\u')) return {};
  const source = ts.createSourceFile(fileName, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const sites: Record<string, number> = {};
  const visit = (node: ts.Node): void => {
    if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)) {
      const callback = node.arguments.at(0);
      if (
        node.expression.name.text === 'map' &&
        callback !== undefined &&
        (ts.isArrowFunction(callback) || ts.isFunctionExpression(callback)) &&
        returnsJsx(callback)
      ) {
        const name = owner(node);
        sites[name] = (sites[name] ?? 0) + 1;
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return sites;
}

describe('JSX .map() collection policy (HS2-7PRNC5)', () => {
  it('counts only .map() callbacks that return JSX, per enclosing function', () => {
    const sample = [
      'function List({ items }) {',
      '  const ids = items.map((item) => item.id);',
      '  const labels = items.map((item) => { if (!item) return null; return <span>{item.name}</span>; });',
      '  return <ul>{items.map((item) => (item.ok ? <li>{item.name}</li> : <Empty />))}</ul>;',
      '}',
      'const Grid = () => <div>{rows.map(function (row) { return <><b /></>; })}{each(rows, (row) => <i />)}</div>;',
      'const plain = rows.map((row) => row.cells.map((cell) => <td>{cell}</td>).length);',
    ].join('\n');
    expect(mapCollectionSites('sample.tsx', sample)).toEqual({ List: 2, Grid: 1, '(module)': 1 });
  });

  it('keeps escaped and separated property identifiers in the JSX collection inventory (HS2-DENQWX)', () => {
    const escaped = String.raw`function Escaped(rows) {
      return <>{rows.\u006dap((row) => <i />)}{rows.m\u{61}p((row) => <b />)}</>;
    }`;
    expect(mapCollectionSites('escaped.tsx', escaped)).toEqual({ Escaped: 2 });

    const separated = `function Separated(rows) {
      // rows.map((row) => <i />)
      rows['map']((row) => <i />);
      rows . /* property trivia */ map ((row) => row.id);
      return rows . /* property trivia */ map /* call trivia */ ((row) => <li>{row}</li>);
    }`;
    expect(mapCollectionSites('separated.tsx', separated)).toEqual({ Separated: 1 });
  });

  it('pins every JSX .map() collection with its count and reason', () => {
    const found: Record<string, readonly [number, string]> = {};
    for (const path of sourceFiles(SOURCE_ROOT)) {
      const file = relative(SOURCE_ROOT, path).split('\\').join('/');
      for (const [name, count] of Object.entries(mapCollectionSites(path, readFileSync(path, 'utf8')))) {
        const key = `${file}#${name}`;
        const reason = Object.hasOwn(MAP_COLLECTIONS, key)
          ? defined(MAP_COLLECTIONS[key])[1]
          : 'unlisted: use each() or add a reason';
        found[key] = [count, reason];
      }
    }
    expect(found).toEqual(MAP_COLLECTIONS);
  });

  it('gives each entry a known reason, and marks follow-up sites with their slug', () => {
    for (const [key, [, reason]] of Object.entries(MAP_COLLECTIONS)) {
      const slug = FOLLOW_UP.exec(reason)?.[1];
      expect(REASONS.has(reason) || slug !== undefined, `${key}: ${reason}`).toBe(true);
      const file = key.slice(0, key.indexOf('#'));
      if (slug !== undefined) expect(readFileSync(join(SOURCE_ROOT, file), 'utf8'), key).toContain(slug);
    }
  });
});
