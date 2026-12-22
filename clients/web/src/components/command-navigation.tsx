import './command-navigation.css';

import { rem } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import {
  ArrowLeftRight,
  Balloon,
  Bot,
  CircleCheckBig,
  FileText,
  GitCompare,
  GitCompareArrows,
  Globe,
  Hammer,
  type IconNode,
  Send,
  SoapDispenserDroplet,
  SquareTerminal,
  TestTube2,
  Wand,
} from 'lucide';

import { commandGroupSections } from '../command-order';
import { lucideCatalogVersion } from '../lucide-catalog';
import { resolveCommandIcon } from './command-icon';
import { COMMAND_CUSTOMIZATION_COLORS, resolveCommandColor } from './customization-palette';

const icons = {
  send: [Send, 'send'],
  test: [TestTube2, 'test-tube-2'],
  build: [Hammer, 'hammer'],
  'file-text': [FileText, 'file-text'],
  'arrow-left-right': [ArrowLeftRight, 'arrow-left-right'],
  'soap-dispenser-droplet': [SoapDispenserDroplet, 'soap-dispenser-droplet'],
  'circle-check-big': [CircleCheckBig, 'circle-check-big'],
  balloon: [Balloon, 'balloon'],
  'git-compare': [GitCompare, 'git-compare'],
  'git-compare-arrows': [GitCompareArrows, 'git-compare-arrows'],
  wand: [Wand, 'wand'],
  globe: [Globe, 'globe'],
} as const satisfies Record<string, readonly [IconNode, string]>;

export type CommandNavigationIcon = keyof typeof icons;
export function isCommandNavigationIcon(value: string): value is CommandNavigationIcon {
  return Object.hasOwn(icons, value);
}
/** The selectable command icons (key + Lucide node + name), for the command editor's icon picker. */
export const COMMAND_ICONS = (Object.entries(icons) as [CommandNavigationIcon, readonly [IconNode, string]][]).map(
  ([key, [icon, name]]) => ({ key, icon, name }),
);
export interface CommandNavigationItem {
  id: string;
  label: string;
  color: string;
  icon: string;
  kind?: 'program' | 'shell' | 'ai';
  group?: string;
  running?: boolean;
  /** HS2-YT619Z: program lifecycle and output are shown by the shared Job Inspector. */
  jobBacked?: boolean;
  runningLabel?: string;
  pending?: boolean;
  lastRun?: string;
  /** What clicking an AI command does, named in its tooltip (HS2-17Y2EC). */
  actionLabel?: string;
}
export interface CommandNavigationProps {
  label: string;
  commands: CommandNavigationItem[];
  expanded: boolean;
  collapsedGroups?: readonly string[];
}
/** The button tooltip: an AI command's click action first (HS2-17Y2EC), then its run history hint. */
function commandTooltip(command: CommandNavigationItem): string | undefined {
  if (command.jobBacked)
    return command.lastRun ? `Last run: ${command.lastRun}. Press and hold for Job details.` : undefined;
  const history = command.lastRun
    ? `Last run: ${command.lastRun}. Press and hold for output.`
    : 'Press and hold for command history.';
  return command.actionLabel ? `Click: ${command.actionLabel}. ${history}` : history;
}
export function CommandNavigation({ label, commands, expanded, collapsedGroups = [] }: CommandNavigationProps) {
  const groups = commandGroupSections(commands);
  return (
    <section
      class="command-navigation"
      data-component="command-navigation"
      data-icon-catalog={lucideCatalogVersion.value}
    >
      <List gap="2xs">
        <ListHeader label={label} action="toggle-command-group" expanded={expanded} toggle />
        {expanded &&
          groups.map(({ group, commands: items }) => {
            const groupExpanded = !group || !collapsedGroups.includes(group);
            return (
              <List gap="2xs" rootAttributes={{ 'data-command-group': group || undefined }}>
                {group ? (
                  <ListHeader
                    label={group}
                    size="xs"
                    density="compact"
                    action="toggle-command-section"
                    expanded={groupExpanded}
                    toggle
                  />
                ) : null}
                {groupExpanded && (
                  <List className="command-navigation__items" gap={rem(0.3)}>
                    {items.map((command) => {
                      const { icon, name } = resolveCommandIcon(command.icon),
                        type =
                          command.kind === 'shell'
                            ? { icon: SquareTerminal, name: 'square-terminal', label: 'Shell Command' }
                            : command.kind === 'ai'
                              ? { icon: Bot, name: 'bot', label: 'AI command' }
                              : undefined;
                      const color = resolveCommandColor(command.color);
                      const palette = COMMAND_CUSTOMIZATION_COLORS.find(
                        (option) => option.value === color,
                      )!.label.toLowerCase();
                      return (
                        <div
                          class="command-navigation__command"
                          data-command-palette={palette}
                          style={palette === 'transparent' ? undefined : `--command-color:var(--hs-command-${palette})`}
                        >
                          <ListItem
                            action="run-command"
                            itemId={command.id}
                            rootAttributes={{ 'data-command-color': color, 'data-command-palette': palette }}
                            pressed={Boolean(command.running)}
                            busy={Boolean(command.running || command.pending)}
                            title={commandTooltip(command)}
                            icon={<LucideIcon icon={icon} name={name} />}
                            label={
                              command.running ? `${command.runningLabel ?? 'Running'} ${command.label}` : command.label
                            }
                            trailing={
                              !command.running && type ? (
                                <span class="command-navigation__type" aria-label={type.label} title={type.label}>
                                  <LucideIcon size="s" icon={type.icon} name={type.name} />
                                </span>
                              ) : undefined
                            }
                          />
                        </div>
                      );
                    })}
                  </List>
                )}
              </List>
            );
          })}
      </List>
    </section>
  );
}
