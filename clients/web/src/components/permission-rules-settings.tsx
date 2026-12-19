import './permission-rules-settings.css';

import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { pct, remify } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { SegmentedControl } from '@kerfjs/ui/segmented-control';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { Clock3, Copy, Ellipsis, Pencil, Pin, RefreshCw, ShieldCheck, ShieldX, Trash2 } from 'lucide';

import {
  NOTIFICATIONS_AND_LINKS_ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS,
} from '../interaction-attrs/notifications-and-links';
import {
  type PermissionProject,
  type PermissionRule,
  permissionRuleHasCheckoutOwner,
  permissionRuleKey,
} from '../permission-notifications';
import type { LegacyPermissionPreview } from '../server-response-parsers';

export type PermissionRuleMatchKind = 'exact' | 'template' | 'regex';
export interface PermissionRuleEditorState {
  ruleKey: string;
  kind: PermissionRuleMatchKind;
  expression: string;
  busy: boolean;
  error?: string;
}

export interface PermissionRulesSettingsProps {
  rules: readonly PermissionRule[];
  owner?: Pick<PermissionProject, 'id' | 'name' | 'root'>;
  editor?: PermissionRuleEditorState;
  dialog?: {
    query: string;
    visibleCount: number;
    lifetime?: PermissionRuleLifetimeFilter;
    decision?: PermissionRuleDecisionFilter;
    selected?: readonly string[];
    expandedActions?: readonly string[];
    busy?: boolean;
    confirmingDelete?: boolean;
  };
  preview?: {
    selected?: readonly string[];
    expandedActions?: readonly string[];
    busy?: boolean;
    confirmingDelete?: boolean;
  };
  /** Rule keys whose revoke request is in flight. */
  revoking?: readonly string[];
  message?: string;
  locked?: boolean;
  /** The last list refresh failed; the rows are the last good copy and Retry reloads them (HS2-9YVX6Q). */
  refreshFailed?: boolean;
  loading?: boolean;
  legacy?: {
    sources: readonly { id: string; name: string; locator: string }[];
    review?: {
      projectId: string;
      sourceId: string;
      preview?: LegacyPermissionPreview;
      busy: boolean;
      error?: string;
    };
  };
}

export const PERMISSION_RULE_BATCH_SIZE = 100;
export type PermissionRuleLifetimeFilter = 'permanent' | 'session';
export type PermissionRuleDecisionFilter = 'allow' | 'deny';
export interface PermissionRuleFilters {
  lifetime: PermissionRuleLifetimeFilter;
  decision: PermissionRuleDecisionFilter;
}

/** The API returns oldest first. Search the action and its visible context. */
export function permissionRulesList(
  rules: readonly PermissionRule[],
  query: string,
  requestedVisibleCount: number,
  filters?: PermissionRuleFilters,
  owner?: PermissionRulesSettingsProps['owner'],
) {
  const term = query.trim().toLocaleLowerCase(),
    matches = [...rules]
      .reverse()
      .filter(
        (rule) =>
          (!filters || (filters.lifetime === 'permanent' ? rule.scope === 'always' : rule.scope !== 'always')) &&
          (!filters || rule.decision === filters.decision),
      )
      .filter((rule) => {
        return ruleLabel(rule, owner).toLocaleLowerCase().includes(term);
      }),
    visibleCount = Math.min(
      Math.max(
        PERMISSION_RULE_BATCH_SIZE,
        Math.ceil(requestedVisibleCount / PERMISSION_RULE_BATCH_SIZE) * PERMISSION_RULE_BATCH_SIZE,
      ),
      Math.max(PERMISSION_RULE_BATCH_SIZE, matches.length),
    ),
    rows = matches.slice(0, visibleCount);
  return { matches, visibleCount, rows, remainingCount: matches.length - rows.length };
}

const SCOPE_LABELS: Record<PermissionRule['scope'], string> = {
  chat: 'Until this AI session ends',
  session: 'Until Hot Sheet restarts',
  always: 'Persistent',
};

/** HS2-7T5GPN: only the checkout namespace proves code-project ownership. */
function ruleOwner(rule: PermissionRule, owner?: PermissionRulesSettingsProps['owner']) {
  // HS2-XHQ1EH: a remembered orchestrator rule names the project it acts in.
  if (rule.orchestrator) return `Target project: ${rule.orchestrator.target_label}`;
  if (owner && permissionRuleHasCheckoutOwner(rule.project, owner.id)) {
    const path = owner.root === owner.id ? '' : ` · ${owner.root}`;
    return `Code project: ${owner.name}${path}`;
  }
  if (rule.project.startsWith('checkout:')) return `Code project identity unavailable (${rule.project})`;
  return `Legacy ticket-source answer: ${rule.project}`;
}

function ruleLabel(rule: PermissionRule, owner?: PermissionRulesSettingsProps['owner']) {
  return `${rule.tool} · ${rule.exact_action ?? 'Action unavailable'} · ${reachLabel(rule)} · ${ruleOwner(rule, owner)} · ${SCOPE_LABELS[rule.scope]} · ${rule.match_type ?? 'exact'} match · ${rule.pattern?.expression ?? ''}`;
}

function reachLabel(rule: PermissionRule) {
  if (rule.orchestrator) return `The orchestrator of ${rule.orchestrator.owner_label}`;
  return rule.scope === 'chat' ? 'This AI session only' : 'All AI sessions';
}

function matchLabel(rule: PermissionRule) {
  if (rule.match_type === 'tool') return 'Any arguments'; // HS2-MYDER8: a session answer for an MCP tool.
  return rule.match_type === 'template' ? 'Placeholder match' : rule.match_type === 'regex' ? 'Regex match' : undefined;
}

/**
 * Settings → Permissions: every answer Hot Sheet remembers for this project (HS2-JNHAYB) — "Allow for
 * this chat" rules, session rules, and durable "Always Allow" rules — each revocable. Chat rules
 * outrank project rules for their chat; revoking one makes the next identical request ask again (or
 * fall back to the project rule).
 */
export function PermissionRulesSettings({
  rules,
  owner,
  editor,
  dialog,
  preview,
  revoking = [],
  message = '',
  locked = false,
  refreshFailed = false,
  loading = false,
  legacy,
}: PermissionRulesSettingsProps) {
  const editingRule = editor && rules.find((rule) => permissionRuleKey(rule) === editor.ruleKey);
  const ordered = permissionRulesList(rules, '', PERMISSION_RULE_BATCH_SIZE, undefined, owner).matches,
    filters: PermissionRuleFilters = {
      lifetime: dialog?.lifetime ?? 'permanent',
      decision: dialog?.decision ?? 'allow',
    },
    list = dialog ? permissionRulesList(rules, dialog.query, dialog.visibleCount, filters, owner) : undefined,
    dialogSelected = new Set(dialog?.selected ?? []),
    previewSelected = new Set(preview?.selected ?? []),
    selectedCount = rules.filter((rule) => dialogSelected.has(permissionRuleKey(rule))).length,
    previewSelectedCount = rules.filter((rule) => previewSelected.has(permissionRuleKey(rule))).length;
  function rowActions(rule: PermissionRule, key: string, surface: 'preview' | 'dialog'): PopupMenuEntry[] {
    const attributes = { 'data-rule-key': key, 'data-permission-selection-surface': surface };
    return [
      {
        label: 'Copy Exact Action',
        action: NOTIFICATIONS_AND_LINKS_ACTIONS.copyPermissionRuleAction.value,
        icon: <LucideIcon icon={Copy} name="copy" />,
        disabled: !rule.exact_action,
        attributes,
      },
      {
        label: 'Edit Match',
        action: NOTIFICATIONS_AND_LINKS_ACTIONS.openPermissionRuleEditor.value,
        icon: <LucideIcon icon={Pencil} name="pencil" />,
        // HS2-XHQ1EH: an orchestrator rule matches its key exactly; it is kept or deleted.
        disabled: !rule.exact_action || Boolean(rule.orchestrator),
        attributes,
      },
      { kind: 'divider' },
      {
        label: 'Delete Selected',
        action: NOTIFICATIONS_AND_LINKS_ACTIONS.requestDeleteSelectedPermissionRules.value,
        icon: <LucideIcon icon={Trash2} name="trash-2" />,
        tone: 'danger',
        attributes,
      },
    ];
  }
  function ruleRows(items: readonly PermissionRule[], surface: 'preview' | 'dialog') {
    return items.map((rule) => {
      const key = permissionRuleKey(rule),
        allowed = rule.decision === 'allow',
        label = ruleLabel(rule, owner),
        selected = surface === 'dialog' ? dialogSelected.has(key) : previewSelected.has(key),
        busy = surface === 'dialog' ? dialog?.busy : preview?.busy,
        expanded = (surface === 'dialog' ? dialog?.expandedActions : preview?.expandedActions)?.includes(key) ?? false;
      return (
        <div
          class="permission-rules-settings__rule"
          data-permission-rule={key}
          data-permission-rule-scope={rule.scope}
          data-permission-rule-decision={rule.decision}
          data-rule-selected={selected ? 'true' : undefined}
          data-rule-disabled={busy || revoking.includes(key) ? 'true' : undefined}
          data-selectable=""
          data-permission-selection-surface={surface}
        >
          <div class="permission-rules-settings__answer">
            <ListItem
              action={NOTIFICATIONS_AND_LINKS_ACTIONS.selectPermissionRuleRow.value}
              rootAttributes={{ 'data-rule-key': key }}
              density="compact"
              icon={<LucideIcon icon={allowed ? ShieldCheck : ShieldX} name={allowed ? 'shield-check' : 'shield-x'} />}
              multiline
              label={
                // HS2-7NGC69: an orchestrator rule's action is a sentence, set in body type;
                // commands and file actions keep code type.
                rule.orchestrator ? (
                  // HS2-AY0XPM: one bounded sentence, shown in full; nothing to expand.
                  <Text variant="span" wrap="anywhere" data-exact-action>
                    {rule.exact_action ?? 'Action unavailable — revoke and review again'}
                  </Text>
                ) : (
                  <Text
                    variant="span"
                    font="monospace"
                    border="none"
                    wrap="anywhere"
                    maxLines={expanded ? undefined : 2}
                    data-exact-action
                  >
                    <code class="permission-rules-settings__command">
                      {rule.exact_action ?? 'Action unavailable — revoke and review again'}
                    </code>
                  </Text>
                )
              }
              description={allowed ? undefined : 'Denied'}
              title={label}
              pressed={selected}
              disabled={busy || revoking.includes(key)}
              accessibleLabel={`Select ${label}${allowed ? '; allowed' : ''}`}
            />
            <div class="permission-rules-settings__details">
              <Row wrap gap="xs" vAlign="middle" rootAttributes={{ 'data-permission-rule-badges': '' }}>
                <Badge size="compact" maxWidth={pct(100)} ariaHidden rootAttributes={{ 'data-rule-tool-badge': '' }}>
                  {rule.tool}
                </Badge>
                <Badge
                  size="compact"
                  maxWidth={pct(100)}
                  ariaHidden
                  rootAttributes={{ 'data-rule-lifetime-badge': '' }}
                >
                  {SCOPE_LABELS[rule.scope]}
                </Badge>
              </Row>

              <span class="permission-rules-settings__context">{`Applies to: ${reachLabel(rule)}`}</span>
              <span class="permission-rules-settings__context">{ruleOwner(rule, owner)}</span>
              {matchLabel(rule) && <span class="permission-rules-settings__context">{matchLabel(rule)}</span>}
              {rule.exact_action && !rule.orchestrator && rule.match_type !== 'tool' && (
                <Row gap="xs">
                  <Button
                    emphasis="plain"
                    size="compact"
                    action={NOTIFICATIONS_AND_LINKS_ACTIONS.togglePermissionRuleAction.value}
                    rootAttributes={{ 'data-rule-key': key }}
                    pressed={expanded}
                    disabled={busy || revoking.includes(key)}
                  >
                    {expanded ? 'Collapse action' : 'Expand action'}
                  </Button>
                </Row>
              )}
              {rule.pattern && <code data-permission-pattern>{rule.pattern.expression}</code>}
            </div>
          </div>
          <PopupMenu
            context
            label={`Actions for ${rule.tool}`}
            rootAttributes={{ 'data-permission-rule-menu': '', 'data-permission-selection-surface': surface }}
            items={rowActions(rule, key, surface)}
          />
        </div>
      );
    });
  }
  function selectedActions(surface: 'preview' | 'dialog', count: number, busy = false) {
    const selected = surface === 'preview' ? previewSelected : dialogSelected;
    const selectedRules = ordered.filter((rule) => selected.has(permissionRuleKey(rule)));
    const copyable = selectedRules.some((rule) => rule.exact_action);
    const [onlyRule] = selectedRules;
    const singleKey =
      selectedRules.length === 1 && onlyRule?.exact_action && !onlyRule.orchestrator
        ? permissionRuleKey(onlyRule)
        : undefined;
    // HS2-XHQ1EH: an orchestrator rule's answer and lifetime are fixed; it can only be deleted.
    const changeable = !selectedRules.some((rule) => rule.orchestrator);
    const attributes = { 'data-permission-selection-surface': surface };
    const items: PopupMenuEntry[] = [
      {
        label: 'Copy Selected Actions',
        action: NOTIFICATIONS_AND_LINKS_ACTIONS.copySelectedPermissionRuleActions.value,
        icon: <LucideIcon icon={Copy} name="copy" />,
        disabled: !copyable,
        attributes,
      },
      {
        label: 'Edit Match',
        action: NOTIFICATIONS_AND_LINKS_ACTIONS.openPermissionRuleEditor.value,
        icon: <LucideIcon icon={Pencil} name="pencil" />,
        disabled: !singleKey,
        attributes: { ...attributes, 'data-rule-key': singleKey ?? '' },
      },
      { kind: 'divider' },
      {
        label: 'Allow Selected',
        action: NOTIFICATIONS_AND_LINKS_ACTIONS.editSelectedPermissionRules.value,
        icon: <LucideIcon icon={ShieldCheck} name="shield-check" />,
        disabled: !changeable,
        attributes: { ...attributes, 'data-decision': 'allow' },
      },
      {
        label: 'Deny Selected',
        action: NOTIFICATIONS_AND_LINKS_ACTIONS.editSelectedPermissionRules.value,
        icon: <LucideIcon icon={ShieldX} name="shield-x" />,
        disabled: !changeable,
        attributes: { ...attributes, 'data-decision': 'deny' },
      },
      { kind: 'divider' },
      {
        label: 'Remember Until Hot Sheet Restarts',
        action: NOTIFICATIONS_AND_LINKS_ACTIONS.changeSelectedPermissionRuleScope.value,
        icon: <LucideIcon icon={Clock3} name="clock-3" />,
        disabled: !changeable,
        attributes: { ...attributes, 'data-scope': 'session' },
      },
      {
        label: 'Set Selected to Persistent',
        action: NOTIFICATIONS_AND_LINKS_ACTIONS.changeSelectedPermissionRuleScope.value,
        icon: <LucideIcon icon={Pin} name="pin" />,
        disabled: !changeable,
        attributes: { ...attributes, 'data-scope': 'always' },
      },
      { kind: 'divider' },
      {
        label: 'Delete Selected',
        action: NOTIFICATIONS_AND_LINKS_ACTIONS.requestDeleteSelectedPermissionRules.value,
        tone: 'danger',
        icon: <LucideIcon icon={Trash2} name="trash-2" />,
        attributes,
      },
    ];
    return (
      <ToolbarControlGroup single>
        <PopupMenu
          label="Selected Answer Actions"
          icon={<LucideIcon icon={Ellipsis} name="ellipsis" />}
          caret={false}
          placement="bottom-end"
          disabled={count === 0 || busy}
          rootAttributes={{ 'data-permission-bulk-menu': '', 'data-permission-selection-surface': surface }}
          items={items}
        />
      </ToolbarControlGroup>
    );
  }
  /** The status line, with a list-only Retry after a failed refresh; it never resends a change (HS2-9YVX6Q). */
  function status(text: string, busy = false) {
    const line = (
      <Text tone="quiet" size="compact" role="status">
        {text}
      </Text>
    );
    if (!refreshFailed || locked) return line;
    return (
      <Row gap="xs" vAlign="middle" wrap>
        {line}
        <Button
          emphasis="plain"
          icon={<LucideIcon icon={RefreshCw} name="refresh-cw" />}
          action={NOTIFICATIONS_AND_LINKS_ACTIONS.retryPermissionRules.value}
          disabled={busy || loading}
        >
          Retry
        </Button>
      </Row>
    );
  }
  return (
    <section
      class="permission-rules-settings"
      data-component="permission-rules-settings"
      aria-label="Remembered Permission Answers"
    >
      <List gap="xs">
        <ListHeader label="Remembered Answers" headingLevel={3} density="compact" />
        {locked && (
          <EmptyState
            icon={<LucideIcon size="xl" icon={ShieldX} name="shield-x" />}
            title="Remembered Answers Locked"
            detail={
              rules.length === 0
                ? 'The permission key or encrypted rule data is unavailable. Saved rules cannot approve requests until access is restored.'
                : 'The permission key or encrypted rule data is unavailable. Saved AI tool rules cannot approve requests until access is restored. The orchestrator answers below are stored separately and still apply.'
            }
          />
        )}
        {rules.length === 0 && (locked || loading || refreshFailed) ? null : rules.length === 0 ? (
          <EmptyState
            icon={<LucideIcon size="xl" icon={ShieldCheck} name="shield-check" />}
            title="No Remembered Answers"
            detail="Answers you give with Allow This AI Session or Always Allow appear here so you can revoke them."
          />
        ) : (
          <>
            <Row gap="xs" hAlign="right" vAlign="middle" wrap>
              {previewSelectedCount > 0 && (
                <Text tone="quiet" size="compact">{`${previewSelectedCount} selected`}</Text>
              )}
              {previewSelectedCount > 0 && (
                <Button
                  emphasis="plain"
                  action={NOTIFICATIONS_AND_LINKS_ACTIONS.clearPermissionRuleSelection.value}
                  rootAttributes={{ 'data-permission-selection-surface': 'preview' }}
                  disabled={preview?.busy}
                >
                  Clear
                </Button>
              )}
              {selectedActions('preview', previewSelectedCount, preview?.busy)}
            </Row>
            {preview?.confirmingDelete && previewSelectedCount > 0 && (
              <Row
                gap="xs"
                vAlign="middle"
                wrap
                rootAttributes={{ role: 'group', 'aria-label': 'Confirm preview deletion' }}
              >
                <Text size="compact">{`Delete ${previewSelectedCount} remembered answers? Future matching requests will ask again.`}</Text>
                <Button
                  emphasis="primary"
                  action={NOTIFICATIONS_AND_LINKS_ACTIONS.confirmDeleteSelectedPermissionRules.value}
                  rootAttributes={{ 'data-permission-selection-surface': 'preview' }}
                  disabled={preview.busy}
                >
                  Confirm Delete
                </Button>
                <Button
                  emphasis="plain"
                  action={NOTIFICATIONS_AND_LINKS_ACTIONS.cancelDeleteSelectedPermissionRules.value}
                  rootAttributes={{ 'data-permission-selection-surface': 'preview' }}
                  disabled={preview.busy}
                >
                  Cancel
                </Button>
              </Row>
            )}
            <List
              gap="xs"
              className="permission-rules-settings__recent"
              rootAttributes={{ role: 'list', 'aria-label': 'Recent Remembered Answers' }}
            >
              {ruleRows(ordered.slice(0, 3), 'preview')}
            </List>
            {ordered.length > 0 && (
              <Row hAlign="center" controlInsets="tb">
                <Button
                  type="button"
                  emphasis="secondary"
                  shape="pill"
                  action={NOTIFICATIONS_AND_LINKS_ACTIONS.openPermissionRules.value}
                >
                  {`Show all ${ordered.length} ${ordered.length === 1 ? 'answer' : 'answers'}`}
                </Button>
              </Row>
            )}
          </>
        )}
        {status(message || (loading && rules.length === 0 ? 'Loading remembered answers…' : ''))}
      </List>
      {legacy && legacy.sources.length > 0 && (
        <section class="permission-rules-settings__migration" aria-label="Legacy Permission Answers">
          <ListHeader label="Legacy Answers" headingLevel={3} density="compact" />
          <div class="permission-rules-settings__migration-content">
            <Text tone="quiet" size="compact">
              Old ticket-source answers can be discarded. Future requests will need fresh approval.
            </Text>
            <Row gap="xs" wrap>
              {legacy.sources.map((source) => (
                <Button
                  emphasis="secondary"
                  size="compact"
                  action={NOTIFICATIONS_AND_LINKS_ACTIONS.openLegacyPermissionDiscard.value}
                  rootAttributes={{ 'data-source-id': source.id }}
                  title={source.locator}
                >
                  {`Discard ${source.name} answers`}
                </Button>
              ))}
            </Row>
          </div>
        </section>
      )}
      {legacy?.review && (
        <DialogSurface
          label="Discard legacy permission answers"
          preferredWidth={remify(640)}
          viewportGutter={remify(16)}
          rootAttributes={{
            ...NOTIFICATIONS_AND_LINKS_TARGETS.legacyPermissionDialog.attrs,
            'data-controlled-open': 'true',
          }}
          footer={
            <Row gap="xs" hAlign="right" wrap>
              <Button
                emphasis="plain"
                action={NOTIFICATIONS_AND_LINKS_ACTIONS.closeLegacyPermissionDiscard.value}
                disabled={legacy.review.busy}
              >
                Cancel
              </Button>
              <Button
                emphasis="primary"
                action={NOTIFICATIONS_AND_LINKS_ACTIONS.applyLegacyPermissionDiscard.value}
                disabled={legacy.review.busy || !legacy.review.preview}
              >
                Discard Answers
              </Button>
            </Row>
          }
        >
          <div class="permission-rules-settings__migration-review">
            <Text>{`Discard old answers for ${legacy.sources.find((source) => source.id === legacy.review?.sourceId)?.name ?? 'this Git source'}? This removes them for every linked project. Future requests will need fresh approval.`}</Text>
            {legacy.review.preview && (
              <Text>{`${legacy.review.preview.count} legacy answer${legacy.review.preview.count === 1 ? '' : 's'} will be discarded.`}</Text>
            )}
            {legacy.review.busy && <Text role="status">Working…</Text>}
            {legacy.review.error && <Text role="alert">{legacy.review.error}</Text>}
          </div>
        </DialogSurface>
      )}
      {list && (
        <div data-key="permission-rules-dialog">
          <DialogSurface
            label="Remembered answers"
            preferredWidth={remify(640)}
            viewportGutter={remify(16)}
            rootAttributes={{
              'data-key': 'permission-rules-dialog',
              ...NOTIFICATIONS_AND_LINKS_TARGETS.permissionRulesDialog.attrs,
              'data-controlled-open': 'true',
            }}
            footer={
              list.remainingCount > 0 ? (
                <Button
                  emphasis="plain"
                  action={NOTIFICATIONS_AND_LINKS_ACTIONS.loadMorePermissionRules.value}
                  disabled={dialog?.busy}
                >
                  {`Load ${Math.min(PERMISSION_RULE_BATCH_SIZE, list.remainingCount)} more answers`}
                </Button>
              ) : undefined
            }
          >
            <List gap="m">
              <TextField
                name={NOTIFICATIONS_AND_LINKS_TARGETS.permissionRulesSearch.value}
                type="search"
                ariaLabel="Search Remembered Answers"
                placeholder="Filter"
                value={dialog?.query ?? ''}
                clearable
                autofocus
              />
              <div class="permission-rules-settings__filters">
                <SegmentedControl<PermissionRuleLifetimeFilter>
                  id="permission-rule-lifetime"
                  label="Answer lifetime"
                  layout="equal"
                  value={filters.lifetime}
                  choices={[
                    { value: 'permanent', label: 'Permanent' },
                    {
                      value: 'session',
                      label: 'Temporary',
                      title: 'Answers that end with an AI session or Hot Sheet restart',
                    },
                  ]}
                  action={NOTIFICATIONS_AND_LINKS_ACTIONS.filterPermissionRuleLifetime.value}
                  disabled={dialog?.busy}
                />
                <SegmentedControl<PermissionRuleDecisionFilter>
                  id="permission-rule-decision"
                  label="Answer decision"
                  layout="equal"
                  value={filters.decision}
                  choices={[
                    { value: 'allow', label: 'Allow' },
                    { value: 'deny', label: 'Disallow' },
                  ]}
                  action={NOTIFICATIONS_AND_LINKS_ACTIONS.filterPermissionRuleDecision.value}
                  disabled={dialog?.busy}
                />
              </div>
              <Row gap="xs" hAlign="right" vAlign="middle" wrap>
                {selectedCount > 0 && <Text tone="quiet" size="compact">{`${selectedCount} selected`}</Text>}
                {selectedCount > 0 && (
                  <Button
                    emphasis="plain"
                    action={NOTIFICATIONS_AND_LINKS_ACTIONS.clearPermissionRuleSelection.value}
                    rootAttributes={{ 'data-permission-selection-surface': 'dialog' }}
                    disabled={dialog?.busy}
                  >
                    Clear
                  </Button>
                )}
                {selectedActions('dialog', selectedCount, dialog?.busy)}
              </Row>
              {dialog?.confirmingDelete && selectedCount > 0 && (
                <Row
                  gap="xs"
                  vAlign="middle"
                  wrap
                  rootAttributes={{ role: 'group', 'aria-label': 'Confirm bulk deletion' }}
                >
                  <Text size="compact">{`Delete ${selectedCount} remembered answers? Future matching requests will ask again.`}</Text>
                  <Button
                    emphasis="primary"
                    action={NOTIFICATIONS_AND_LINKS_ACTIONS.confirmDeleteSelectedPermissionRules.value}
                    rootAttributes={{ 'data-permission-selection-surface': 'dialog' }}
                    disabled={dialog.busy}
                  >
                    Confirm Delete
                  </Button>
                  <Button
                    emphasis="plain"
                    action={NOTIFICATIONS_AND_LINKS_ACTIONS.cancelDeleteSelectedPermissionRules.value}
                    rootAttributes={{ 'data-permission-selection-surface': 'dialog' }}
                    disabled={dialog.busy}
                  >
                    Cancel
                  </Button>
                </Row>
              )}
              {status(
                dialog?.busy ? 'Updating selected answers…' : message || (loading ? 'Loading remembered answers…' : ''),
                dialog?.busy,
              )}
              {list.rows.length ? (
                <div class="permission-rules-settings__all" tabindex="0" aria-label="Scrollable Remembered Answers">
                  <List gap="xs" rootAttributes={{ role: 'list', 'aria-label': 'All Remembered Answers' }}>
                    {ruleRows(list.rows, 'dialog')}
                  </List>
                </div>
              ) : loading || refreshFailed || locked ? null : (
                <EmptyState
                  title="No Matching Answers"
                  detail="Try a tool or visible fingerprint, or change the filters."
                />
              )}
            </List>
          </DialogSurface>
        </div>
      )}
      {editor && editingRule && (
        <div data-key="permission-rule-editor">
          <DialogSurface
            label="Edit Remembered Answer"
            preferredWidth={remify(640)}
            viewportGutter={remify(16)}
            rootAttributes={{
              'data-key': 'permission-rule-editor',
              ...NOTIFICATIONS_AND_LINKS_TARGETS.permissionRuleEditor.attrs,
              'data-controlled-open': 'true',
            }}
            footer={
              <Row hAlign="right" gap="xs">
                <Button
                  emphasis="plain"
                  action={NOTIFICATIONS_AND_LINKS_ACTIONS.closePermissionRuleEditor.value}
                  disabled={editor.busy}
                >
                  Cancel
                </Button>
                <Button
                  emphasis="primary"
                  action={NOTIFICATIONS_AND_LINKS_ACTIONS.savePermissionRuleEditor.value}
                  loading={editor.busy}
                  disabled={editor.busy}
                >
                  Save Reviewed Match
                </Button>
              </Row>
            }
          >
            <List gap="m">
              <Text
                size="compact"
                flush
              >{`${editingRule.tool} · ${reachLabel(editingRule)} · ${ruleOwner(editingRule, owner)}`}</Text>
              <TextField label="Exact Action" value={editingRule.exact_action ?? ''} multiline rows={3} readOnly />
              <SegmentedControl<PermissionRuleMatchKind>
                id="permission-rule-editor-kind"
                label="Rule type"
                layout="equal"
                value={editor.kind}
                choices={[
                  { value: 'exact', label: 'Exact Action' },
                  { value: 'template', label: 'Placeholders' },
                  { value: 'regex', label: 'Regex' },
                ]}
                action={NOTIFICATIONS_AND_LINKS_ACTIONS.changePermissionRuleEditorKind.value}
                disabled={editor.busy}
              />
              {editor.kind !== 'exact' && (
                <TextField
                  name={NOTIFICATIONS_AND_LINKS_TARGETS.permissionRuleEditorPattern.value}
                  label={`Pattern for ${editingRule.tool}`}
                  value={editor.expression}
                  multiline
                  rows={5}
                  disabled={editor.busy}
                  error={editor.error}
                  hint={
                    editor.kind === 'template'
                      ? 'Use {{token}} for one unquoted token or {{quoted}} for text inside existing quotes.'
                      : 'Anchor the complete action with ^ and $. Use a literal prefix and at least one bounded character class; wildcards and alternation are rejected.'
                  }
                />
              )}
              <Text size="compact" tone="quiet" flush>
                {editor.kind === 'exact'
                  ? 'Only the original exact action will match.'
                  : 'The complete action must match. This can change which future requests are answered automatically.'}
              </Text>
              {Boolean(editor.error) && editor.kind === 'exact' && (
                <Text tone="danger" role="alert" flush>
                  {editor.error}
                </Text>
              )}
            </List>
          </DialogSurface>
        </div>
      )}
    </section>
  );
}
