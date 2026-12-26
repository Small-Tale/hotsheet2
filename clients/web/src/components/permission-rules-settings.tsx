import './permission-rules-settings.css';

import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { pct, remify } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { SegmentedControl } from '@kerfjs/ui/segmented-control';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { Ellipsis, RefreshCw, ShieldCheck, ShieldX } from 'lucide';

import type { ContextMenuPosition } from '../context-menu-position';
import {
  NOTIFICATIONS_AND_LINKS_ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS,
} from '../interaction-attrs/notifications-and-links';
import { SETTINGS_SELECTION_ACTIONS } from '../interaction-attrs/settings-selection';
import {
  type PermissionProject,
  type PermissionRule,
  permissionRuleHasCheckoutOwner,
  permissionRuleKey,
} from '../permission-notifications';
import type { LegacyPermissionPreview } from '../server-response-parsers';
import {
  PERMISSION_RULES_DIALOG_PAGE,
  PermissionRulesMenu,
  permissionRulesPage,
  type PermissionRulesSurface,
} from './permission-rules-menu';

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
    /** The selected answers' keys, from the shared settings selection (HS2-KEMJYW). */
    selected?: readonly string[];
    expandedActions?: readonly string[];
    busy?: boolean;
    confirmingDelete?: boolean;
    /** The open selection menu's anchor; absent while it is closed. */
    menu?: ContextMenuPosition;
  };
  preview?: {
    /** The selected answers' keys, from the shared settings selection (HS2-KEMJYW). */
    selected?: readonly string[];
    expandedActions?: readonly string[];
    busy?: boolean;
    confirmingDelete?: boolean;
    /** The open selection menu's anchor; absent while it is closed. */
    menu?: ContextMenuPosition;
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
 * fall back to the project rule). Rows are the shared selectable settings rows (HS2-JK2XD0, HS2-KEMJYW):
 * click, Cmd/Ctrl-click and Shift-click select, double-click edits the match, and right-click, Shift+F10
 * or the menu key open the selection menu, as do the workspace toolbar's "…" for the recent answers and
 * the all-answers dialog's own "…".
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
  function ruleRows(items: readonly PermissionRule[], surface: PermissionRulesSurface) {
    return items.map((rule) => {
      const key = permissionRuleKey(rule),
        allowed = rule.decision === 'allow',
        label = ruleLabel(rule, owner),
        selected = surface === 'dialog' ? dialogSelected.has(key) : previewSelected.has(key),
        busy = surface === 'dialog' ? dialog?.busy : preview?.busy,
        disabled = Boolean(busy) || revoking.includes(key),
        expanded = (surface === 'dialog' ? dialog?.expandedActions : preview?.expandedActions)?.includes(key) ?? false;
      return (
        <div
          class="permission-rules-settings__rule"
          data-permission-rule={key}
          data-permission-rule-scope={rule.scope}
          data-permission-rule-decision={rule.decision}
          data-permission-selection-surface={surface}
        >
          {/* HS2-KEMJYW: the row is the shared selectable settings row, so Kerf paints its selection. */}
          <ListItem
            action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
            itemId={key}
            rootAttributes={{
              'data-rule-key': key,
              ...NOTIFICATIONS_AND_LINKS_TARGETS.permissionRuleRow.attrs,
              // A busy row leaves the selectable rows until its change settles.
              'data-settings-selectable': disabled ? undefined : 'true',
              'data-settings-page': permissionRulesPage(surface),
              'data-settings-item-id': key,
            }}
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
            description={
              <span class="permission-rules-settings__details">
                {!allowed && <span>Denied</span>}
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
                <span>{`Applies to: ${reachLabel(rule)}`}</span>
                <span>{ruleOwner(rule, owner)}</span>
                {matchLabel(rule) && <span>{matchLabel(rule)}</span>}
                {rule.pattern && <code data-permission-pattern>{rule.pattern.expression}</code>}
              </span>
            }
            title={label}
            pressed={selected}
            disabled={disabled}
            accessibleLabel={`Select ${label}${allowed ? '; allowed' : ''}`}
          />
          {rule.exact_action && !rule.orchestrator && rule.match_type !== 'tool' && (
            <Row gap="xs" rootAttributes={{ 'data-permission-rule-expand': '' }}>
              <Button
                emphasis="plain"
                size="compact"
                action={NOTIFICATIONS_AND_LINKS_ACTIONS.togglePermissionRuleAction.value}
                rootAttributes={{ 'data-rule-key': key }}
                pressed={expanded}
                disabled={disabled}
              >
                {expanded ? 'Collapse action' : 'Expand action'}
              </Button>
            </Row>
          )}
        </div>
      );
    });
  }
  /** The selection menu of a surface, while it is open there (HS2-KEMJYW). */
  function selectionMenu(surface: PermissionRulesSurface) {
    const state = surface === 'preview' ? preview : dialog,
      selected = surface === 'preview' ? previewSelected : dialogSelected,
      selectedRules = ordered.filter((rule) => selected.has(permissionRuleKey(rule)));
    // The menu stays while a bulk change runs (its verbs refuse then), so the shell's own close of the
    // chosen menu clears its state instead of the menu returning when the change settles.
    return state?.menu && selectedRules.length > 0 ? (
      <PermissionRulesMenu x={state.menu.x} y={state.menu.y} selected={selectedRules} surface={surface} />
    ) : null;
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
            // The dialog is modal, so its header's own "…" opens the selection menu the workspace
            // toolbar's would (HS2-KEMJYW).
            headerActions={
              <ToolbarControlGroup single>
                <button
                  type="button"
                  disabled={selectedCount === 0 || dialog?.busy}
                  {...SETTINGS_SELECTION_ACTIONS.openSettingsSelectionActions.attrs}
                  data-settings-selection-page={PERMISSION_RULES_DIALOG_PAGE}
                  aria-label="More Actions for Selected Answers"
                  title="More actions for selected answers"
                >
                  <LucideIcon icon={Ellipsis} name="ellipsis" />
                </button>
              </ToolbarControlGroup>
            }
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
              {selectedCount > 0 && (
                <Row gap="xs" hAlign="right" vAlign="middle" wrap>
                  <Text tone="quiet" size="compact">{`${selectedCount} selected`}</Text>
                  <Button
                    emphasis="plain"
                    action={NOTIFICATIONS_AND_LINKS_ACTIONS.clearPermissionRuleSelection.value}
                    rootAttributes={{ 'data-permission-selection-surface': 'dialog' }}
                    disabled={dialog?.busy}
                  >
                    Clear
                  </Button>
                </Row>
              )}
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
            {selectionMenu('dialog')}
          </DialogSurface>
        </div>
      )}
      {selectionMenu('preview')}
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
