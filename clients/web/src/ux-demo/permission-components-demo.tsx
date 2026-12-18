import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Checkbox } from '@kerfjs/ui/checkbox';
import { Select } from '@kerfjs/ui/select';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import {
  changeRememberedPermissionPatternKind,
  insertRememberedPermissionPlaceholder,
  PermissionRequestCard,
  type PermissionRequestCardState,
  rememberedPermissionPreview,
  reviewedPermissionPattern,
  setRememberedPermissionPattern,
  setRememberedPermissionPreview,
  toggleRememberedPermissionSuggestion,
  updatePermissionCountdownText,
} from '../components/permission-request-card';
import { PermissionRequestPopup } from '../components/permission-request-popup';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import {
  automationDecides,
  formatPermissionCountdown,
  type PermissionDecision,
  type PermissionHistoryItem,
  type PermissionItem,
  type PermissionScope,
} from '../permission-notifications';
import { trackReactiveRead } from '../track-reactive-read';
import { DemoEvent } from './components/demo-event';
import { selectedId } from './components/demo-state';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { syncSettingsControls } from './settings-controls';

const pending: PermissionItem = {
  id: 42,
  project: 'checkout:hotsheet2',
  connection: 'claude-main',
  tool: 'Edit',
  action: `~/Documents/hotsheet2/clients/web/src/components/notification-center.tsx

Add a shared pending and history presentation for permission requests.`,
  always_allow_supported: true,
  key: 'hotsheet2:42',
  projectId: 'hotsheet2',
  projectName: 'Hot Sheet 2',
  projectRoot: '/work/hotsheet2',
  agent: 'Claude',
  role: 'main worker',
  receivedAt: Date.now() - 68_000,
  ignored: false,
};

const history: PermissionHistoryItem[] = [
  {
    ...pending,
    key: 'hotsheet2:41',
    id: 41,
    tool: 'Bash',
    action: 'npm run test:unit',
    decision: 'allow',
    scope: 'once',
    resolvedAt: Date.now() - 12 * 60_000,
  },
  {
    ...pending,
    key: 'glassbox:17',
    id: 17,
    projectId: 'glassbox',
    projectName: 'Glassbox',
    project: 'checkout:glassbox',
    projectRoot: '/work/glassbox',
    agent: 'Codex',
    tool: 'applyPatchApproval',
    action: 'Update the provider connection contract.',
    decision: 'external',
    resolvedAt: Date.now() - 31 * 60_000,
  },
];

export type PermissionDemoVariant = PermissionRequestCardState | 'allowed' | 'denied' | 'external';
export type PermissionDemoRequest =
  'command' | 'secret-command' | 'edit' | 'read' | 'tool-without-details' | 'setup-refresh';

/** Synthetic secrets the server would flag as possible secret spans (HS2-9TA5HH). */
const secretCommand = "curl -H 'Authorization: Bearer demo0token0001' https://api.example.test --token=demo0secret02";
const secretSpan = (secret: string, label: string) => {
  const start = secretCommand.indexOf(secret);
  return { start, end: start + secret.length, label, placeholder: 'token' as const };
};
const secretSuggestions = [
  secretSpan('demo0token0001', 'Bearer token'),
  secretSpan('demo0secret02', 'Secret assignment'),
];

export const permissionRequestSettings = {
  presentation: signal<'popup' | 'flow' | 'top-layer' | 'list'>('popup'),
  variant: signal<PermissionDemoVariant>('pending'),
  request: signal<PermissionDemoRequest>('edit'),
  automation: signal<'none' | 'allow' | 'deny'>('allow'),
  alwaysSupported: signal(true),
  explanation: signal(true),
};

/**
 * What the request's own actions did locally (HS2-RCVZZ9): the scope a decision answered with, a
 * popup closed by Ignore or Pause Notifications, the side effect reported under the example, and a
 * revision that re-renders the Always Allow / AI-session confirmation kept in the card's preview store.
 */
export const permissionRequestDemoState = {
  decidedScope: signal<PermissionScope | undefined>(undefined),
  hidden: signal<'ignored' | 'paused' | undefined>(undefined),
  event: signal(''),
  revision: signal(0),
};
let permissionDemoRemainingMs = 13_000;

export const permissionDemoCountdownRemainingMs = () => permissionDemoRemainingMs;

const isResolvedVariant = (variant: PermissionDemoVariant): variant is 'allowed' | 'denied' | 'external' =>
  variant === 'allowed' || variant === 'denied' || variant === 'external';

/** Advance the catalog's real countdown without coupling component rendering to a clock. */
export function advancePermissionRequestDemoCountdown(stepMs = 1_000): number {
  if (
    permissionRequestSettings.automation.value === 'none' ||
    isResolvedVariant(permissionRequestSettings.variant.value) ||
    permissionRequestDemoState.hidden.value !== undefined
  )
    return permissionDemoRemainingMs;
  permissionDemoRemainingMs =
    permissionDemoRemainingMs === 0 ? 13_000 : Math.max(0, permissionDemoRemainingMs - stepMs);
  return permissionDemoRemainingMs;
}

/** Start the demo-only clock. It updates locally and never performs network polling. */
export function startPermissionRequestDemoCountdown(root: ParentNode, isVisible: () => boolean): number {
  return window.setInterval(() => {
    if (!isVisible()) return;
    const remaining = advancePermissionRequestDemoCountdown();
    updatePermissionCountdownText(root, pending.key, formatPermissionCountdown(remaining));
  }, 1_000);
}

export function resetPermissionRequestDemoCountdown(): void {
  permissionDemoRemainingMs = 13_000;
}

export function stopPermissionRequestDemoAutomation(root?: ParentNode): void {
  resetPermissionRequestDemoCountdown();
  permissionRequestSettings.automation.value = 'none';
  if (root) syncSettingsControls(root, 'permission-request', { values: { automation: 'none' } });
}

function demoItem(): PermissionItem {
  const request = permissionRequestSettings.request.value;
  const operation = (() => {
    switch (request) {
      case 'command':
        return { tool: 'Bash', action: 'npm run test:unit\nnpm run lint' };
      case 'secret-command':
        return { tool: 'Bash', action: secretCommand, suggestions: secretSuggestions };
      case 'edit':
        return {
          tool: 'Edit',
          action:
            '~/Documents/hotsheet2/clients/web/src/components/notification-center.tsx\n\nAdd a shared pending and history presentation for permission requests.',
        };
      case 'read':
        return { tool: 'Read', action: '~/Documents/hotsheet2/CLAUDE.md' };
      case 'tool-without-details':
        return { tool: 'ToolSearch', action: '' };
      case 'setup-refresh':
        // HS2-K99RB5: Hot Sheet asks before the project-open refresh of generated AI tool files.
        return {
          tool: 'Hot Sheet',
          action: 'Update 3 generated AI tool files',
          connection: 'setup-refresh:hotsheet2',
          requester: 'setup_refresh' as const,
          setup_refresh: {
            checkout_id: 'hotsheet2',
            project_label: 'Hot Sheet 2',
            files: ['AGENTS.md', 'CLAUDE.md', '.claude/skills/hotsheet/SKILL.md'],
            fingerprint: 'demo',
          },
          agent: 'Hot Sheet',
          role: 'AI tool setup',
        };
      default:
        return request satisfies never;
    }
  })();
  return {
    ...pending,
    ...operation,
    always_allow_supported: request === 'setup-refresh' ? false : permissionRequestSettings.alwaysSupported.value,
  };
}

function demoHistory(item: PermissionItem, variant: 'allowed' | 'denied' | 'external'): PermissionHistoryItem {
  const decision = (() => {
    switch (variant) {
      case 'allowed':
        return 'allow';
      case 'denied':
        return 'deny';
      case 'external':
        return 'external';
      default:
        return variant satisfies never;
    }
  })();
  return {
    ...item,
    decision,
    scope:
      permissionRequestDemoState.decidedScope.value ??
      (variant === 'allowed' && item.always_allow_supported ? 'always' : 'once'),
    resolvedAt: Date.now() - 12 * 60_000,
  };
}

/** Forget every local action outcome; the request is pending and visible again. */
function clearPermissionRequestOutcome(): void {
  setRememberedPermissionPreview(pending.key);
  permissionRequestDemoState.decidedScope.value = undefined;
  permissionRequestDemoState.hidden.value = undefined;
  permissionRequestDemoState.event.value = '';
  permissionRequestDemoState.revision.value += 1;
}

/** The reviewed pattern a confirmed rule remembers, named in the report (HS2-9TA5HH). */
const patternReport = (key: string) => {
  const pattern = reviewedPermissionPattern(key);
  return pattern ? ` Remembered pattern: ${pattern.expression}` : '';
};

const decisionReport = (decision: PermissionDecision, scope: PermissionScope) =>
  decision === 'deny'
    ? 'Denied: the agent receives the answer and the request moves to history.'
    : scope === 'once'
      ? 'Allowed once: the agent receives the answer and the request moves to history.'
      : scope === 'chat'
        ? 'Allowed for this AI session: matching requests in the session no longer ask.'
        : 'Always allowed: the remembered rule answers matching requests in this project.';

/**
 * A decision button of the request card (HS2-RCVZZ9), as production answers it: Allow This AI Session
 * and Always Allow first open their confirmation in the card; Deny, Allow Once, and a confirmed rule
 * answer the request, which the card then shows as history.
 */
export function resolvePermissionRequestDemo(
  decision: PermissionDecision,
  scope: PermissionScope,
  confirmed: boolean,
  root?: ParentNode,
): void {
  if (scope !== 'once' && !confirmed) {
    setRememberedPermissionPreview(pending.key, scope, demoItem().action);
    permissionRequestDemoState.revision.value += 1;
    return;
  }
  const remembered = patternReport(pending.key);
  setRememberedPermissionPreview(pending.key);
  resetPermissionRequestDemoCountdown();
  permissionRequestSettings.variant.value = decision === 'deny' ? 'denied' : 'allowed';
  permissionRequestDemoState.decidedScope.value = scope;
  permissionRequestDemoState.event.value = decisionReport(decision, scope) + remembered;
  permissionRequestDemoState.revision.value += 1;
  if (root)
    syncSettingsControls(root, 'permission-request', { values: { variant: permissionRequestSettings.variant.value } });
}

/** Back or Skip Rule in the confirmation: return to the decision buttons. */
export function cancelPermissionRequestDemoRule(): void {
  setRememberedPermissionPreview(pending.key);
  permissionRequestDemoState.revision.value += 1;
}

/**
 * Ignore or Pause Notifications (HS2-RCVZZ9): the popup closes and its countdown pauses while the
 * request keeps waiting in Notifications; a Notification List presentation keeps showing it.
 */
export function hidePermissionRequestDemo(reason: 'ignored' | 'paused'): void {
  setRememberedPermissionPreview(pending.key);
  permissionRequestDemoState.hidden.value = reason;
  permissionRequestDemoState.event.value =
    reason === 'ignored'
      ? 'Ignored: the popup closes and its countdown pauses; the request waits in Notifications.'
      : 'Paused: permission popups stop in every project until Resume; requests keep collecting in Notifications.';
  permissionRequestDemoState.revision.value += 1;
}

export function resetPermissionRequestDemo(root?: ParentNode): void {
  resetPermissionRequestDemoCountdown();
  clearPermissionRequestOutcome();
  permissionRequestSettings.presentation.value = 'popup';
  permissionRequestSettings.variant.value = 'pending';
  permissionRequestSettings.request.value = 'edit';
  permissionRequestSettings.automation.value = 'allow';
  permissionRequestSettings.alwaysSupported.value = true;
  permissionRequestSettings.explanation.value = true;
  if (root)
    syncSettingsControls(root, 'permission-request', {
      values: {
        presentation: permissionRequestSettings.presentation.value,
        variant: permissionRequestSettings.variant.value,
        request: permissionRequestSettings.request.value,
        automation: permissionRequestSettings.automation.value,
      },
      checked: {
        'always-supported': permissionRequestSettings.alwaysSupported.value,
        explanation: permissionRequestSettings.explanation.value,
      },
    });
}

export function PermissionRequestDemo() {
  // The card's confirmation lives in its own preview store; the revision re-renders it.
  trackReactiveRead(permissionRequestDemoState.revision.value);
  const item = demoItem();
  const variant = permissionRequestSettings.variant.value;
  const resolved = isResolvedVariant(variant);
  const displayItem = resolved ? demoHistory(item, variant) : item;
  const automation = permissionRequestSettings.automation.value;
  const props = {
    item: displayItem,
    state: resolved ? undefined : variant,
    // A request no automatic decision answers (HS2-K99RB5) shows no countdown.
    countdown:
      !resolved && automation !== 'none' && automationDecides(item)
        ? formatPermissionCountdown(permissionDemoRemainingMs)
        : undefined,
    countdownAction: automation === 'deny' ? ('deny' as const) : ('allow' as const),
    explanation: permissionRequestSettings.explanation.value
      ? 'The agent is updating the notification surface requested for this project.'
      : undefined,
    error:
      variant === 'failed'
        ? 'The permission response could not be delivered.'
        : variant === 'disconnected'
          ? 'The agent disconnected before this request was answered.'
          : undefined,
  };
  const columned = ['flow', 'list'].includes(permissionRequestSettings.presentation.value);
  const hidden =
    permissionRequestDemoState.hidden.value !== undefined && permissionRequestSettings.presentation.value !== 'list';
  return (
    // The frame stands in for the shell's main column: it carries the `--app-shell-main` anchor the
    // top-layer popup positions against, and its centered 640px content column stands in for the AI
    // conversation's foreground that lays out the in-flow popup (KF-D532S2, HS2-ZESCM2, HS2-M2W2DP).
    <CatalogExample
      label="Interactive AI-Session Reach and Lifetime Review"
      viewport={{
        width: 'full',
        minHeight: 'app',
        anchorName: '--app-shell-main',
        // Only the in-flow and list presentations sit in the conversation column; the corner popups
        // keep the full main column.
        ...(columned ? { contentWidth: 'medium' as const, contentAlign: 'center' as const } : {}),
      }}
      rootAttributes={{ 'data-permission-request-demo': '' }}
    >
      {hidden ? undefined : permissionRequestSettings.presentation.value === 'flow' ? (
        <PermissionRequestPopup {...props} layer="flow" />
      ) : permissionRequestSettings.presentation.value !== 'list' ? (
        <PermissionRequestPopup
          {...props}
          layer={permissionRequestSettings.presentation.value === 'top-layer' ? 'top' : 'inline'}
        />
      ) : (
        <PermissionRequestCard {...props} presentation="list" />
      )}
      <DemoEvent>{permissionRequestDemoState.event.value}</DemoEvent>
    </CatalogExample>
  );
}

export function PermissionRequestSettings() {
  return (
    <DemoSettingsForm settings="permission-request">
      <Select
        name="presentation"
        label="Presentation"
        value={permissionRequestSettings.presentation.value}
        choices={[
          { value: 'popup', label: 'Popup' },
          { value: 'flow', label: 'In-Flow Popup (Conversation Foreground)' },
          { value: 'top-layer', label: 'Shell Popup (Top Layer)' },
          { value: 'list', label: 'Notification List' },
        ]}
      />
      <Select
        name="variant"
        label="State or Outcome"
        value={permissionRequestSettings.variant.value}
        choices={[
          { value: 'pending', label: 'Pending' },
          { value: 'resolving', label: 'Resolving' },
          { value: 'failed', label: 'Failed' },
          { value: 'disconnected', label: 'Disconnected' },
          { value: 'allowed', label: 'Allowed History' },
          { value: 'denied', label: 'Denied History' },
          { value: 'external', label: 'External Decision' },
        ]}
      />
      <Select
        name="request"
        label="Request Type"
        value={permissionRequestSettings.request.value}
        choices={[
          { value: 'command', label: 'Run Command' },
          { value: 'secret-command', label: 'Run Command With Secrets' },
          { value: 'edit', label: 'Edit File' },
          { value: 'read', label: 'Read File' },
          { value: 'tool-without-details', label: 'Tool Without Details' },
          { value: 'setup-refresh', label: 'Update AI Tool Files' },
        ]}
      />
      <Select
        name="automation"
        label="Automatic Decision"
        value={permissionRequestSettings.automation.value}
        choices={[
          { value: 'none', label: 'None' },
          { value: 'allow', label: 'Allow Countdown' },
          { value: 'deny', label: 'Deny Countdown' },
        ]}
      />
      <Checkbox
        name="always-supported"
        checked={permissionRequestSettings.alwaysSupported.value}
        label="Supports Always Allow"
      />
      <Checkbox name="explanation" checked={permissionRequestSettings.explanation.value} label="Show explanation" />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** The Notifications queue's own pending request, keyed apart from the popup demo's confirmation. */
export const notificationCenterDemoPending: PermissionItem = { ...pending, id: 43, key: 'hotsheet2:43' };

/** The Notifications queue after its actions (HS2-RCVZZ9); Reset restores the fixture. */
export const notificationCenterDemo = {
  pending: signal<readonly PermissionItem[]>([notificationCenterDemoPending]),
  history: signal<readonly PermissionHistoryItem[]>(history),
  event: signal(''),
  revision: signal(0),
};

export function resetNotificationCenterDemo(): void {
  setRememberedPermissionPreview(notificationCenterDemoPending.key);
  notificationCenterDemo.pending.value = [notificationCenterDemoPending];
  notificationCenterDemo.history.value = history;
  notificationCenterDemo.event.value = '';
  notificationCenterDemo.revision.value += 1;
}

/** A queue card's decision (HS2-RCVZZ9): confirm a remembered scope first, then move it to history. */
export function resolveNotificationCenterDemo(
  key: string,
  decision: PermissionDecision,
  scope: PermissionScope,
  confirmed: boolean,
): void {
  const item = notificationCenterDemo.pending.value.find((value) => value.key === key);
  if (!item) return;
  if (scope !== 'once' && !confirmed) {
    setRememberedPermissionPreview(key, scope, item.action);
    notificationCenterDemo.revision.value += 1;
    return;
  }
  const remembered = patternReport(key);
  setRememberedPermissionPreview(key);
  notificationCenterDemo.pending.value = notificationCenterDemo.pending.value.filter((value) => value.key !== key);
  notificationCenterDemo.history.value = [
    { ...item, ignored: false, decision, scope, resolvedAt: Date.now() },
    ...notificationCenterDemo.history.value,
  ];
  notificationCenterDemo.event.value = decisionReport(decision, scope) + remembered;
  notificationCenterDemo.revision.value += 1;
}

/** Ignore in the queue: no popup presents the request again; it stays here until answered. */
export function ignoreNotificationCenterDemo(key: string): void {
  setRememberedPermissionPreview(key);
  notificationCenterDemo.pending.value = notificationCenterDemo.pending.value.map((value) =>
    value.key === key ? { ...value, ignored: true } : value,
  );
  notificationCenterDemo.event.value = 'Ignored: no popup presents this request; it stays here until answered.';
  notificationCenterDemo.revision.value += 1;
}

export function cancelNotificationCenterDemoRule(key: string): void {
  setRememberedPermissionPreview(key);
  notificationCenterDemo.revision.value += 1;
}

/** The pending request a demo's confirmation belongs to, if that confirmation is open. */
function demoPendingItem(demo: 'request' | 'center', key: string): PermissionItem | undefined {
  const item =
    demo === 'request' ? demoItem() : notificationCenterDemo.pending.value.find((value) => value.key === key);
  return item && item.key === key && rememberedPermissionPreview(key) ? item : undefined;
}

function rerenderPermissionDemo(demo: 'request' | 'center'): void {
  if (demo === 'request') permissionRequestDemoState.revision.value += 1;
  else notificationCenterDemo.revision.value += 1;
}

/**
 * The confirmation's pattern editor (HS2-9TA5HH), through the same preview helpers production wires in
 * `interactions/notifications-and-links.ts`: a rule type starts from the action (regex escaped and
 * anchored), Use/Remove on a secret span rewrites the pattern, and the selection becomes `{{token}}`.
 */
export function changePermissionDemoPatternKind(
  demo: 'request' | 'center',
  key: string,
  kind: 'exact' | 'template' | 'regex',
): void {
  const item = demoPendingItem(demo, key);
  if (item && changeRememberedPermissionPatternKind(key, kind, item.action)) rerenderPermissionDemo(demo);
}

export function togglePermissionDemoSuggestion(demo: 'request' | 'center', key: string, index: number): void {
  const item = demoPendingItem(demo, key);
  if (!item || !Number.isInteger(index)) return;
  toggleRememberedPermissionSuggestion(item, index);
  rerenderPermissionDemo(demo);
}

/** Typing keeps the pattern without re-rendering the field under the caret, as in production. */
export function editPermissionDemoPattern(key: string, expression: string): void {
  setRememberedPermissionPattern(key, rememberedPermissionPreview(key)?.kind ?? 'template', expression);
}

export function insertPermissionDemoPlaceholder(
  key: string,
  value: string,
  start: number,
  end: number,
): string | undefined {
  return insertRememberedPermissionPlaceholder(key, value, start, end);
}

/** Which demo a request action belongs to, and its request key, decision, and scope. */
function requestAction(target: Element) {
  const element = target as HTMLElement;
  return {
    demo: element.closest('[data-notification-center-demo]')
      ? ('center' as const)
      : element.closest('[data-permission-request-demo]')
        ? ('request' as const)
        : undefined,
    key: element.dataset.requestKey ?? '',
    decision: (element.dataset.decision ?? 'allow') as PermissionDecision,
    scope: (element.dataset.scope ?? 'once') as PermissionScope,
    confirmed: element.dataset.ruleConfirmed === 'true',
  };
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wirePermissionComponentsDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  startPermissionRequestDemoCountdown(root, () => selectedId.value === 'permission-request');
  demoListeners.add(
    delegate(root, 'change', '[data-settings="permission-request"] [name]', (_event, target) => {
      const control = target as FormControl;
      switch (control.getAttribute('name')) {
        case 'presentation':
          permissionRequestSettings.presentation.value =
            control.value as typeof permissionRequestSettings.presentation.value;
          break;
        case 'variant':
          // Choosing a state presents that request afresh, without an earlier action's outcome.
          clearPermissionRequestOutcome();
          permissionRequestSettings.variant.value = control.value as typeof permissionRequestSettings.variant.value;
          break;
        case 'request':
          clearPermissionRequestOutcome();
          permissionRequestSettings.request.value = control.value as typeof permissionRequestSettings.request.value;
          break;
        case 'automation':
          resetPermissionRequestDemoCountdown();
          permissionRequestSettings.automation.value =
            control.value as typeof permissionRequestSettings.automation.value;
          break;
        case 'always-supported':
          permissionRequestSettings.alwaysSupported.value = control.checked;
          break;
        case 'explanation':
          permissionRequestSettings.explanation.value = control.checked;
          break;
        case null:
          break;
      }
    }),
  );
  demoListeners.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.resolvePermission.selector, (_event, target) => {
      const action = requestAction(target);
      if (action.demo === 'request')
        resolvePermissionRequestDemo(action.decision, action.scope, action.confirmed, root);
      else if (action.demo === 'center')
        resolveNotificationCenterDemo(action.key, action.decision, action.scope, action.confirmed);
    }),
  );
  demoListeners.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.cancelRememberedPermission.selector, (_event, target) => {
      const action = requestAction(target);
      if (action.demo === 'request') cancelPermissionRequestDemoRule();
      else if (action.demo === 'center') cancelNotificationCenterDemoRule(action.key);
    }),
  );
  demoListeners.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.ignorePermission.selector, (_event, target) => {
      const action = requestAction(target);
      if (action.demo === 'request') hidePermissionRequestDemo('ignored');
      else if (action.demo === 'center') ignoreNotificationCenterDemo(action.key);
    }),
  );
  demoListeners.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.pauseNotifications.selector, (_event, target) => {
      if (requestAction(target).demo === 'request') hidePermissionRequestDemo('paused');
    }),
  );
  const editorDemo = (target: Element) => requestAction(target).demo;
  demoListeners.add(
    delegate(root, 'change', '[data-permission-pattern-kind]', (_event, target) => {
      const control = target as HTMLSelectElement,
        demo = editorDemo(control),
        key = control.dataset.permissionPatternKind;
      if (demo && key) changePermissionDemoPatternKind(demo, key, control.value as 'exact' | 'template' | 'regex');
    }),
  );
  demoListeners.add(
    delegate(root, 'click', '[data-permission-suggestion-index]', (_event, target) => {
      const button = target as HTMLElement,
        demo = editorDemo(button);
      if (demo)
        togglePermissionDemoSuggestion(
          demo,
          button.dataset.requestKey ?? '',
          Number(button.dataset.permissionSuggestionIndex),
        );
    }),
  );
  demoListeners.add(
    delegate(root, 'input', '[data-permission-pattern-expression]', (_event, target) => {
      const field = target as HTMLTextAreaElement,
        key = field.dataset.permissionPatternExpression;
      if (editorDemo(field) && key) editPermissionDemoPattern(key, field.value);
    }),
  );
  demoListeners.add(
    delegate(root, 'click', '[data-permission-insert-placeholder]', (_event, target) => {
      const key = (target as HTMLElement).dataset.permissionInsertPlaceholder,
        field =
          key &&
          [...root.querySelectorAll<HTMLTextAreaElement>('[data-permission-pattern-expression]')].find(
            (item) => item.dataset.permissionPatternExpression === key,
          );
      if (!editorDemo(target) || !key || !field) return;
      const expression = insertPermissionDemoPlaceholder(key, field.value, field.selectionStart, field.selectionEnd);
      if (expression === undefined) return;
      field.value = expression;
      field.focus();
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.cancelPermissionAutomation.selector, (event) => {
      event.stopImmediatePropagation();
      stopPermissionRequestDemoAutomation(root);
    }),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The catalog entry this file renders (HS2-HMVBZW); notification-center-demo.tsx renders the queue it also wires. */
export const demoModule: DemoModule = {
  entries: {
    'permission-request': {
      catalogExamples: true,
      Demo: PermissionRequestDemo,
      Settings: PermissionRequestSettings,
      reset: resetPermissionRequestDemo,
    },
  },
  wire: wirePermissionComponentsDemo,
};
