import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import {
  ArrowLeft,
  ArrowRight,
  CircleAlert,
  CircleX,
  Hand,
  HandHelping,
  Heart,
  HeartOff,
  type IconNode,
  Minus,
  Pause,
  Pencil,
  Trash2,
  X,
} from 'lucide';

import type { TerminalOrchestrator } from '../api';
import { contextMenuAnchor } from '../context-menu-position';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import type { FeedbackPrimaryMenuItem } from '../terminal-feedback-primary';
import type { AppTabKind } from './project-tab-context-menu';

export function AppTabContextMenu({
  kind,
  id,
  x,
  y,
  direction = 'right',
  orchestrator,
  restoreFailure = false,
  feedback,
  lockedReason,
  waitingSession,
}: {
  kind: AppTabKind;
  id: string;
  x: number;
  y: number;
  direction?: 'left' | 'right';
  orchestrator?: Pick<TerminalOrchestrator, 'owner'>;
  restoreFailure?: boolean;
  feedback?: FeedbackPrimaryMenuItem;
  lockedReason?: string;
  waitingSession?: string;
}) {
  const directional =
    direction === 'left'
      ? { id: 'close-left', label: 'Close Tabs to the Left', icon: ArrowLeft, iconName: 'arrow-left' }
      : { id: 'close-right', label: 'Close Tabs to the Right', icon: ArrowRight, iconName: 'arrow-right' };
  const actions: ReadonlyArray<{
    id: string;
    label: string;
    icon: IconNode;
    iconName: string;
    danger?: boolean;
    description?: string;
    disabledReason?: string;
    action?: string;
  }> = [
    // HS2-QEWM8K: the keyboard and pointer route back to a dismissed halted-session or question prompt.
    // It is the attention icon's command, so it carries that icon and the icon's label.
    ...(kind === 'project' && !restoreFailure && waitingSession
      ? [
          {
            id: 'show-waiting-session',
            label: 'Show Waiting Session',
            icon: CircleAlert,
            iconName: 'circle-alert',
            description: waitingSession,
            action: NOTIFICATIONS_AND_LINKS_ACTIONS.showWaitingSession.value,
          },
        ]
      : []),
    ...(kind === 'terminal' ? [{ id: 'rename', label: 'Rename…', icon: Pencil, iconName: 'pencil' }] : []),
    // HS2-H3S7YQ: choose this AI session as the project's feedback-primary, or clear the choice.
    ...(kind === 'terminal' && feedback
      ? [
          {
            id: `feedback-primary-${feedback.command}`,
            label: feedback.label,
            icon: feedback.command === 'clear' ? HeartOff : Heart,
            iconName: feedback.command === 'clear' ? 'heart-off' : 'heart',
            description: feedback.description,
            disabledReason: feedback.disabledReason,
          },
        ]
      : []),
    // HS2-6MNMVB: a person takes an orchestrator-started session over at this machine; once it is
    // theirs the orchestrator leaves it alone, and these are no longer offered.
    ...(kind === 'terminal' && orchestrator?.owner === 'orchestrator'
      ? [
          { id: 'orchestrator-takeover', label: 'Take Over from Orchestrator', icon: Hand, iconName: 'hand' },
          { id: 'orchestrator-pause', label: 'Take Over and Pause', icon: Pause, iconName: 'pause' },
        ]
      : []),
    // HS2-KR28FS: a session a person took over or paused can go back to its orchestrator.
    ...(kind === 'terminal' && orchestrator?.owner === 'human'
      ? [
          {
            id: 'orchestrator-hand-back',
            label: 'Hand Back to Orchestrator',
            icon: HandHelping,
            iconName: 'hand-helping',
          },
        ]
      : []),
    ...(kind === 'project' && !restoreFailure
      ? [{ id: 'minimize', label: 'Minimize Tab', icon: Minus, iconName: 'minus' }]
      : []),
    { id: 'close', label: 'Close Tab', icon: X, iconName: 'x' },
    // HS2-TGYKHQ: Close Tab is the one actionable command for an unavailable project.
    ...(!(kind === 'project' && restoreFailure)
      ? [
          { id: 'close-others', label: 'Close Other Tabs', icon: CircleX, iconName: 'circle-x' },
          directional,
          { id: 'close-all', label: 'Close All Tabs', icon: Trash2, iconName: 'trash-2', danger: true },
        ]
      : []),
  ];
  const shown = lockedReason ? actions.map((item) => ({ ...item, disabledReason: lockedReason })) : actions;
  const { legacyId, label, action } = (() => {
    switch (kind) {
      case 'project':
        return {
          legacyId: { 'data-project-id': id },
          label: 'Project',
          action: 'project-tab-context-action',
        };
      case 'terminal':
        return {
          legacyId: { 'data-terminal-id': id },
          label: 'Terminal',
          action: 'terminal-tab-context-action',
        };
      case 'ai-chat':
        return {
          legacyId: { 'data-chat-id': id },
          label: 'AI Chat',
          action: 'terminal-tab-context-action',
        };
      default:
        return kind satisfies never;
    }
  })();
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={`${label} Tab Actions`}
      rootAttributes={{ 'data-context-menu': 'app-tab', 'data-tab-kind': kind, 'data-tab-id': id, ...legacyId }}
      items={shown.flatMap((item): PopupMenuEntry[] => [
        ...(item.id === 'close-all' ||
        (kind === 'project' && !restoreFailure && item.id === 'close') ||
        (item.id === 'minimize' && waitingSession)
          ? [{ kind: 'divider' } as const]
          : []),
        {
          label: item.label,
          action: item.action ?? action,
          tone: item.danger ? 'danger' : 'default',
          icon: <LucideIcon icon={item.icon} name={item.iconName} />,
          ...(item.description && !item.disabledReason ? { description: item.description } : {}),
          ...(item.disabledReason ? { disabled: true, disabledReason: item.disabledReason } : {}),
          attributes: { 'data-tab-action': item.id, 'data-tab-kind': kind, 'data-tab-id': id, ...legacyId },
        },
      ])}
    />
  );
}
