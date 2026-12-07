import './terminal-visibility-dialog.css';

import { Button } from '@kerfjs/ui/button';
import { Checkbox } from '@kerfjs/ui/checkbox';
import { remify } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { TabBar } from '@kerfjs/ui/tab-bar';
import { TabBarItem } from '@kerfjs/ui/tab-bar-item';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { Eye, EyeOff, MessageSquare, Pencil, Plus, Sparkles, Terminal, Trash2 } from 'lucide';

import { contextMenuAnchor } from '../context-menu-position';
import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';
import { MINIMIZED_PROJECTS_LABEL, partitionMinimizedProjects } from '../project-minimization';
import {
  DEFAULT_TERMINAL_VISIBILITY_GROUP_ID,
  effectiveTerminalVisibleTypes,
  projectVisibilityToggleTarget,
  scopeTerminalVisibilityTypes,
  terminalVisibilityItems,
  terminalVisibilityItemsNoun,
  type TerminalVisibilityState,
  type TerminalVisibilityType,
} from '../terminal-visibility';
import type { TerminalDashboardGroup } from './terminal-dashboard';

export interface TerminalVisibilityDialogProps {
  open: boolean;
  state: TerminalVisibilityState;
  scope: string;
  /** The projects the workspace lists: the caller leaves minimized ones out unless shown (HS2-W1XEH7). */
  groups: TerminalDashboardGroup[];
  /** Whether the AI chat feature area is on; off, AI Chats shows only while a chat is listed (HS2-4TKASN). */
  chatFeatureOn: boolean;
  /**
   * Minimized project tabs (HS2-VYN8Q0): when the workspace shows them, their sections follow the
   * open projects' under a Minimized Projects heading.
   */
  minimizedProjectIds?: readonly string[];
  contextMenu?: { id: string; x: number; y: number };
}

export const TERMINAL_VISIBILITY_SCROLL_TARGET = {
  scroller: 'terminal-visibility-rows',
  bottom: 'terminal-visibility-footer',
} as const;

const TYPE_CHOICES: readonly {
  value: TerminalVisibilityType;
  label: string;
  icon: typeof Terminal;
  iconName: string;
}[] = [
  { value: 'shell', label: 'Terminals', icon: Terminal, iconName: 'terminal' },
  { value: 'ai', label: 'AI Shells', icon: Sparkles, iconName: 'sparkles' },
  { value: 'chat', label: 'AI Chats', icon: MessageSquare, iconName: 'message-square' },
];

export interface TerminalVisibilityNamePrompt {
  mode: 'add' | 'rename';
  groupId?: string;
  value: string;
}

export function TerminalVisibilityNameDialog({ prompt }: { prompt?: TerminalVisibilityNamePrompt }) {
  const adding = prompt?.mode === 'add';
  return (
    <div data-key="terminal-visibility-dialog">
      <DialogSurface
        label={adding ? 'Add Visibility Group' : 'Rename Visibility Group'}
        preferredWidth={remify(448)}
        viewportGutter={remify(16)}
        rootAttributes={{
          'data-key': 'terminal-visibility-dialog',
          'data-terminal-visibility-name-dialog': '',
          'data-controlled-open': String(Boolean(prompt)),
        }}
      >
        <form {...TERMINALS_ACTIONS.submitTerminalVisibilityName.attrs}>
          <List gap="l">
            <TextField
              name="terminal-visibility-group-name"
              label="Group Name"
              value={prompt?.value ?? ''}
              required
              autofocus
            />
            <Row hAlign="right" vAlign="middle" gap="xs">
              <Button emphasis="plain" type="button" action={TERMINALS_ACTIONS.cancelTerminalVisibilityName.value}>
                Cancel
              </Button>
              <Button emphasis="primary" type="submit">
                {adding ? 'Add' : 'Rename'}
              </Button>
            </Row>
          </List>
        </form>
      </DialogSurface>
    </div>
  );
}

export function TerminalVisibilityDialog({
  open,
  state,
  scope,
  groups,
  chatFeatureOn,
  minimizedProjectIds = [],
  contextMenu,
}: TerminalVisibilityDialogProps) {
  const activeId = state.activeByScope[scope] ?? DEFAULT_TERMINAL_VISIBILITY_GROUP_ID;
  const active = state.groups.find((group) => group.id === activeId) ?? state.groups[0];
  const available = scopeTerminalVisibilityTypes(groups, scope, chatFeatureOn);
  const types = effectiveTerminalVisibleTypes(active, available);
  const choices = TYPE_CHOICES.filter((choice) => available.includes(choice.value));
  const visibleGroups = terminalVisibilityItems(groups, scope, types);
  // HS2-VYN8Q0: open projects' sections first, minimized ones after, each in tab order.
  const { open: openGroups, minimized: minimizedGroups } = partitionMinimizedProjects(
    visibleGroups,
    (group) => group.projectId,
    minimizedProjectIds,
  );
  const hidden = new Set(active.hiddenKeys);
  const projectSection = (group: (typeof visibleGroups)[number], headingLevel: 2 | 3) => {
    const show = projectVisibilityToggleTarget(
      group.items.map((item) => item.key),
      active.hiddenKeys,
    );
    return (
      <section data-key={group.projectId}>
        {/* The project name itself acts on the project's listed items (HS2-HC67SP, HS2-DZH5GH):
          any hidden shows all, otherwise it hides all. Kerf ListHeader's title-action mode keeps
          it one named stop inside the heading. */}
        <ListHeader
          label={group.projectName}
          headingLevel={headingLevel}
          titleAction={TERMINALS_ACTIONS.toggleTerminalVisibilityProject.value}
          titleActionLabel={`${show ? 'Show' : 'Hide'} All ${group.projectName} ${terminalVisibilityItemsNoun(
            group.items.map((item) => item.kind),
          )}`}
          titleTriggerAttributes={{ 'data-project-id': group.projectId }}
        />
        <List className="terminal-visibility-dialog__rows">
          {group.items.map((item) => {
            const { key, label } = item;
            const visible = !hidden.has(key);
            return (
              <ListItem
                action="toggle-terminal-visibility"
                itemId={key}
                accessibleLabel={`${visible ? 'Hide' : 'Show'} ${label}`}
                state={visible ? 'visible' : 'hidden'}
                icon={<LucideIcon icon={visible ? Eye : EyeOff} name={visible ? 'eye' : 'eye-off'} />}
                label={
                  visible ? (
                    label
                  ) : (
                    <Text variant="span" tone="quiet">
                      {label}
                    </Text>
                  )
                }
                trailing={
                  <Text variant="span" size="compact" tone="quiet">
                    {visible ? 'Visible' : 'Hidden'}
                  </Text>
                }
              />
            );
          })}
        </List>
      </section>
    );
  };

  return (
    <div className="terminal-visibility-dialog" data-key="terminal-visibility-dialog-2">
      <DialogSurface
        label="Manage Workspace Visibility"
        preferredWidth={remify(672)}
        viewportGutter={remify(16)}
        height={remify(704)}
        bodyInset="none"
        bodyLayout="fill-last"
        footerInset="none"
        rootAttributes={{
          'data-key': 'terminal-visibility-dialog-2',
          'data-terminal-visibility-dialog': '',
          'data-controlled-open': String(open),
        }}
        footer={
          <List id={TERMINAL_VISIBILITY_SCROLL_TARGET.bottom} controlInsets="trbl" flex>
            <Row hAlign="space-between" vAlign="middle" gap="xs" wrap>
              {/* Per workspace, off by default: minimized projects are left out unless shown (HS2-W1XEH7). */}
              <Checkbox
                label="Show minimized"
                checked={Boolean(active.showMinimized)}
                action={TERMINALS_ACTIONS.toggleTerminalVisibilityShowMinimized.value}
              />
              <Row hAlign="right" vAlign="middle" gap="xs">
                <Button
                  emphasis="plain"
                  type="button"
                  action={'hide-all-terminals-in-group'}
                  disabled={visibleGroups.length === 0}
                >
                  Hide Listed
                </Button>
                <Button
                  emphasis="plain"
                  type="button"
                  action={'show-all-terminals-in-group'}
                  disabled={visibleGroups.length === 0}
                >
                  Show Listed
                </Button>
              </Row>
            </Row>
          </List>
        }
      >
        <List dividerSides="b">
          <TabBar
            id="terminal-visibility-groups"
            label="Terminal Visibility Groups"
            className="terminal-visibility-dialog__toolbar"
            trailingPlacement="adjacent"
            trailing={
              <ToolbarControlGroup single appearance="borderless" size="compact" content="icon">
                <button
                  type="button"
                  {...TERMINALS_ACTIONS.addTerminalVisibilityGroup.attrs}
                  aria-label="Add Visibility Group"
                  title="Add visibility group"
                >
                  <LucideIcon icon={Plus} name="plus" size={16} />
                </button>
              </ToolbarControlGroup>
            }
          >
            {state.groups.map((group) => (
              <TabBarItem
                id={group.id}
                name={group.name}
                selected={group.id === active.id}
                closable={false}
                className="terminal-visibility-dialog__tab"
                selectAction="select-terminal-visibility-tab"
                rootAttributes={{ 'data-visibility-group-id': group.id }}
              />
            ))}
          </TabBar>
          <List controlInsets="trbl">
            <div role="group" aria-label="Item Types">
              <div className="terminal-visibility-dialog__type-grid" data-type-count={String(choices.length)}>
                {choices.map((choice) => (
                  <Button
                    action={TERMINALS_ACTIONS.toggleTerminalVisibilityType.value}
                    rootAttributes={{ 'data-visibility-type': choice.value }}
                    size="compact"
                    fill
                    emphasis="secondary"
                    pressed={types.includes(choice.value)}
                    icon={<LucideIcon icon={choice.icon} name={choice.iconName} size={16} />}
                  >
                    {choice.label}
                  </Button>
                ))}
              </div>
            </div>
          </List>
        </List>
        <List id={TERMINAL_VISIBILITY_SCROLL_TARGET.scroller} gap="l" controlInsets="trbl" scrollable>
          {visibleGroups.length === 0 ? (
            <Text tone="quiet">No workspace items match the selected types.</Text>
          ) : (
            <>
              {openGroups.map((group) => projectSection(group, 2))}
              {minimizedGroups.length > 0 && (
                <section data-key="minimized-projects" data-terminal-visibility-minimized="">
                  <ListHeader
                    label={MINIMIZED_PROJECTS_LABEL}
                    size="m"
                    divider={openGroups.length > 0 ? 'before' : 'none'}
                    count={minimizedGroups.length}
                    countLabel={`${minimizedGroups.length} minimized project${minimizedGroups.length === 1 ? '' : 's'}`}
                  />
                  <List gap="l">{minimizedGroups.map((group) => projectSection(group, 3))}</List>
                </section>
              )}
            </>
          )}
        </List>
        {contextMenu && contextMenu.id !== DEFAULT_TERMINAL_VISIBILITY_GROUP_ID && (
          // A context-mode Kerf PopupMenu anchored at the pointer (HS2-84751P); the app owns the open
          // state through `contextMenu` and reveals the rendered menu with `revealContextPopupMenu`.
          <PopupMenu
            context
            anchor={contextMenuAnchor(contextMenu.x, contextMenu.y)}
            label="Visibility Group Actions"
            rootAttributes={{
              'data-context-menu': 'terminal-visibility-group',
              'data-context-group-id': contextMenu.id,
            }}
            items={[
              {
                label: 'Rename…',
                action: 'rename-terminal-visibility-group',
                icon: <LucideIcon icon={Pencil} name="pencil" />,
              },
              {
                label: 'Delete',
                action: 'remove-terminal-visibility-group',
                tone: 'danger',
                icon: <LucideIcon icon={Trash2} name="trash-2" />,
              },
            ]}
          />
        )}
      </DialogSurface>
    </div>
  );
}
