import { Button } from '@kerfjs/ui/button';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { FolderPlus, Plus } from 'lucide';

import { AUTOMATION_ACTIONS } from '../interaction-attrs/automation';
import { CLAIM_BACKEND_ACTIONS } from '../interaction-attrs/claim-backends';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { MILESTONE_ACTIONS } from '../interaction-attrs/milestones';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import { ORCHESTRATION_SETTINGS_ACTIONS } from '../interaction-attrs/orchestration-settings';
import { REMOTE_CHANGE_ACTIONS } from '../interaction-attrs/remote-change';
import { SHELL_AND_GLOBAL_ACTIONS } from '../interaction-attrs/shell-and-global';
import { TICKET_GROUP_SETTINGS_ACTIONS } from '../interaction-attrs/ticket-groups';
import { TICKET_GUIDANCE_ACTIONS } from '../interaction-attrs/ticket-guidance';
import { EmptyTrashAction } from './empty-trash-action';
import { QuickTicketLauncher } from './quick-ticket-launcher';

/** The current ticket view's primary action: create a ticket, or empty the trash in the Trash view. It is
 * data so each placement renders it as literal zone JSX that Kerf's composition rule can check
 * (HS2-PNCDAE). */
export type TicketViewActionSpec =
  | {
      kind: 'new-ticket';
      attachmentsEnabled?: boolean;
      label?: string;
      size?: 'default' | 'compact';
      /** A dragged ticket is over the launcher (HS2-G8EK08). */
      dropTarget?: boolean;
      /** The selected project is not ready: the launcher stays, disabled with this tooltip (HS2-H0QGK7). */
      disabledReason?: string;
    }
  | { kind: 'empty-trash' }
  /** Settings → Ticket sources: open the add-source dialog (HS2-G9J35B). */
  | { kind: 'add-data-source' }
  /** Settings → Ticket groups: name a new, empty group (HS2-GXKX1Q). */
  | { kind: 'new-group' }
  | { kind: 'new-milestone'; size?: 'default' | 'compact' }
  /** Settings › Automation: add a rule (HS2-Q60S9A); `compact` shortens the label to "Rule…". */
  | { kind: 'new-automation-rule'; size?: 'default' | 'compact' }
  | { kind: 'add-tag-guidance'; size?: 'default' | 'compact' }
  /** App Settings › Devices: open Add Device (HS2-6348BN); `compact` shortens it to "Device…". It stays
   * disabled, with `disabledReason` as its tooltip, while this session cannot enroll a device. */
  | { kind: 'add-device'; size?: 'default' | 'compact'; disabledReason?: string }
  /** App Settings › General › Host health disks: open Add Disk (HS2-3QWC22); `compact` shortens it to
   * "Disk…". */
  | { kind: 'add-host-disk'; size?: 'default' | 'compact' }
  /** Project Settings › AI tools: open Add Backup Provider (HS2-ZXPBRX); `compact` shortens it to
   * "Backup Provider…". Disabled with `disabledReason` when no installed provider is left to add. */
  | { kind: 'add-backup-provider'; size?: 'default' | 'compact'; disabledReason?: string }
  /** Settings › Orchestration: Add Project… opens the add menu below itself (HS2-H9ZRQM) and New Template…
   * opens a blank template in the editor (HS2-0HST1D). Two pills until Kerf offers a pill-shaped menu
   * trigger (KF-MN8PV8); `compact` shortens them to "Project…" and "Template…". Each is disabled with
   * its reason: projects or templates still loading, or projects that cannot be added here. */
  | {
      kind: 'orchestration-settings';
      size?: 'default' | 'compact';
      projectAddDisabledReason?: string;
      templateAddDisabledReason?: string;
    }
  /** App Settings › Notifications: add a channel or a rule (HS2-Q10YY2). Two pills until Kerf offers a
   * pill-shaped menu trigger (KF-MN8PV8), as Settings › Commands has; Add Rule… waits for a channel. */
  | { kind: 'notification-settings'; size?: 'default' | 'compact'; ready?: boolean; hasChannels?: boolean }
  /** Settings › Claim backends: add a configuration (HS2-VXGJTD); `compact` shortens it to "Backend…". */
  | { kind: 'add-claim-backend'; size?: 'default' | 'compact' }
  /** Settings › Remote changes: add a connection (HS2-9DHKTF); `compact` shortens it to "Connection…". */
  | { kind: 'add-remote-change-connection'; size?: 'default' | 'compact' }
  /** Settings → Commands: add a command group, then add a command (HS2-YKB7HS). `compact` (the
   * narrow page header) uses small pills with shorter "Group…" and "Command…" labels. `ready: false`
   * disables both until the project's command settings have loaded (HS2-A6K8D5). */
  | { kind: 'command-settings'; size?: 'default' | 'compact'; ready?: boolean };

/** Renders a {@link TicketViewActionSpec} with standalone Kerf Buttons (HS2-H2ASWT). Settings pages
 * put their page-level add actions here, like New ticket… in ticket views; a trailing "…" marks an
 * action that opens a dialog or prompt (HS2-G9J35B, HS2-YKB7HS). */
export function TicketViewAction({ action }: { action: TicketViewActionSpec }) {
  switch (action.kind) {
    case 'empty-trash':
      return <EmptyTrashAction />;
    case 'new-ticket':
      return (
        <QuickTicketLauncher
          attachmentsEnabled={action.attachmentsEnabled}
          label={action.label}
          size={action.size}
          dropTarget={action.dropTarget}
          disabledReason={action.disabledReason}
        />
      );
    case 'add-data-source':
      return (
        <Button
          tone="brand"
          shape="pill"
          action={COMMANDS_AND_AI_ACTIONS.openProviderDialog.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          Data Source…
        </Button>
      );
    case 'new-milestone':
      return (
        <Button
          tone="brand"
          shape="pill"
          size={action.size}
          action={MILESTONE_ACTIONS.create.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          {action.size === 'compact' ? 'Milestone…' : 'New Milestone…'}
        </Button>
      );
    case 'new-automation-rule':
      return (
        <Button
          tone="brand"
          shape="pill"
          size={action.size}
          action={AUTOMATION_ACTIONS.newAutomationRule.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          {action.size === 'compact' ? 'Rule…' : 'New Rule…'}
        </Button>
      );
    case 'add-claim-backend':
      return (
        <Button
          tone="brand"
          shape="pill"
          size={action.size}
          action={CLAIM_BACKEND_ACTIONS.addClaimBackend.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          {action.size === 'compact' ? 'Backend…' : 'Add Backend…'}
        </Button>
      );
    case 'add-remote-change-connection':
      return (
        <Button
          tone="brand"
          shape="pill"
          size={action.size}
          action={REMOTE_CHANGE_ACTIONS.addRemoteChangeConnection.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          {action.size === 'compact' ? 'Connection…' : 'Add Connection…'}
        </Button>
      );
    case 'add-device':
      return (
        <Button
          tone="brand"
          shape="pill"
          size={action.size}
          disabled={Boolean(action.disabledReason)}
          title={action.disabledReason ?? 'Add a device with a one-time enrollment link'}
          action={NOTIFICATIONS_AND_LINKS_ACTIONS.openDeviceEnrollment.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          {action.size === 'compact' ? 'Device…' : 'Add Device…'}
        </Button>
      );
    case 'add-host-disk':
      return (
        <Button
          tone="brand"
          shape="pill"
          size={action.size}
          title="Add a disk by a path on the server's machine"
          action={SHELL_AND_GLOBAL_ACTIONS.openAddHostDisk.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          {action.size === 'compact' ? 'Disk…' : 'Add Disk…'}
        </Button>
      );
    case 'add-backup-provider':
      return (
        <Button
          tone="brand"
          shape="pill"
          size={action.size}
          disabled={Boolean(action.disabledReason)}
          title={action.disabledReason ?? 'Add a backup AI provider'}
          action={COMMANDS_AND_AI_ACTIONS.openAiBackupDialog.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          {action.size === 'compact' ? 'Backup Provider…' : 'Add Backup Provider…'}
        </Button>
      );
    case 'orchestration-settings':
      return (
        <Row gap="xs" vAlign="middle">
          <Button
            tone="brand"
            shape="pill"
            size={action.size}
            disabled={Boolean(action.projectAddDisabledReason)}
            title={action.projectAddDisabledReason ?? 'Add a project to orchestrate'}
            action={ORCHESTRATION_SETTINGS_ACTIONS.showAddProjectMenu.value}
            icon={<LucideIcon size="s" icon={Plus} name="plus" />}
          >
            {action.size === 'compact' ? 'Project…' : 'Add Project…'}
          </Button>
          <Button
            emphasis="secondary"
            shape="pill"
            size={action.size}
            disabled={Boolean(action.templateAddDisabledReason)}
            title={action.templateAddDisabledReason ?? 'Open a blank orchestration template'}
            action={ORCHESTRATION_SETTINGS_ACTIONS.newTemplate.value}
            icon={<LucideIcon size="s" icon={Plus} name="plus" />}
          >
            {action.size === 'compact' ? 'Template…' : 'New Template…'}
          </Button>
        </Row>
      );
    case 'notification-settings':
      return (
        <Row gap="xs" vAlign="middle">
          <Button
            tone="brand"
            shape="pill"
            size={action.size === 'compact' ? 'compact' : 'default'}
            title="Add a notification channel"
            disabled={action.ready === false}
            action={NOTIFICATIONS_AND_LINKS_ACTIONS.addNotificationChannel.value}
            icon={<LucideIcon size="s" icon={Plus} name="plus" />}
          >
            {action.size === 'compact' ? 'Channel…' : 'Add Channel…'}
          </Button>
          <Button
            emphasis="secondary"
            shape="pill"
            size={action.size === 'compact' ? 'compact' : 'default'}
            title={action.hasChannels === false ? 'Add a channel first.' : 'Add a notification rule'}
            disabled={action.ready === false || action.hasChannels === false}
            action={NOTIFICATIONS_AND_LINKS_ACTIONS.addNotificationRule.value}
            icon={<LucideIcon size="s" icon={Plus} name="plus" />}
          >
            {action.size === 'compact' ? 'Rule…' : 'Add Rule…'}
          </Button>
        </Row>
      );
    case 'add-tag-guidance':
      return (
        <Button
          tone="brand"
          shape="pill"
          size={action.size}
          action={TICKET_GUIDANCE_ACTIONS.addTagGuidance.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          {action.size === 'compact' ? 'Tag Guidance…' : 'Add Tag Guidance…'}
        </Button>
      );
    case 'new-group':
      return (
        <Button
          tone="brand"
          shape="pill"
          action={TICKET_GROUP_SETTINGS_ACTIONS.newSettingsGroup.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          New Group
        </Button>
      );
    case 'command-settings':
      return (
        <Row gap="xs" vAlign="middle">
          <Button
            emphasis="secondary"
            shape="pill"
            size={action.size === 'compact' ? 'compact' : 'default'}
            title="Add a command group"
            disabled={action.ready === false}
            action={COMMANDS_AND_AI_ACTIONS.addCommandGroup.value}
            icon={<LucideIcon size="s" icon={FolderPlus} name="folder-plus" />}
          >
            {action.size === 'compact' ? 'Group…' : 'Add group…'}
          </Button>
          <Button
            tone="brand"
            shape="pill"
            size={action.size === 'compact' ? 'compact' : 'default'}
            title="Add a custom command"
            disabled={action.ready === false}
            action={COMMANDS_AND_AI_ACTIONS.addCommandSetting.value}
            icon={<LucideIcon size="s" icon={Plus} name="plus" />}
          >
            {action.size === 'compact' ? 'Command…' : 'Add command…'}
          </Button>
        </Row>
      );
    default:
      return action satisfies never;
  }
}
