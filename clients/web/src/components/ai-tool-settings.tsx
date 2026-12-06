import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { ListActionRow } from '@kerfjs/ui/list-action-row';
import { ListHeader } from '@kerfjs/ui/list-header';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { RadioGroup } from '@kerfjs/ui/radio-group';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { Bot, Brain, MoreHorizontal, Pencil, Plus, ShieldAlert, ShieldCheck, Trash2 } from 'lucide';

import { providerSelection } from '../ai-provider-defaults';
import type { AiToolDefaults } from '../api';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import type { AiToolDescriptor } from './drive-options-menu';
import { effortGaugeIcon } from './effort-gauge-icon';

/** The Backup AI Providers list's `data-list-id`, which its reorder wiring matches (HS2-83KTJF). */
export const AI_BACKUP_LIST_ID = 'ai-backup-providers';
/** The Add Backup Provider dialog's radio name (HS2-CKEHAW). */
export const AI_BACKUP_CHOICE_NAME = 'ai-backup-choice';

/** The Add Backup Provider dialog's open state and chosen provider (HS2-CKEHAW). */
export interface AiBackupDialogState {
  choice: string;
}

/** The Select names of one provider's model and effort fields (HS2-EK24KF). */
export const aiProviderModelName = (tool: string) => `ai-provider-model-${tool}`;
export const aiProviderEffortName = (tool: string) => `ai-provider-effort-${tool}`;
export const aiProviderPermissionModeName = (tool: string) => `ai-provider-permission-mode-${tool}`;

/** A value that names no real model, used for the model menu's "Other…" choice. */
function otherModelValue(tool: AiToolDescriptor, modelId: string) {
  let value = '__hotsheet_other_model__';
  while (modelId === value || tool.models.some((item) => item.id === value)) value += '_';
  return value;
}

/** Every settings field shares one responsive column track, so model and effort wrap together on narrow panes. */
const FIELD_COLUMN = remify(224);

/** One provider's default model and effort, used whenever that provider is picked. */
function ProviderDefaults({
  tool,
  selection,
  isDefault,
}: {
  tool: AiToolDescriptor;
  selection: AiToolDefaults;
  isDefault: boolean;
}) {
  const modelId = selection.model ?? '',
    model = tool.models.find((item) => item.id === modelId),
    customModel = modelId && !model ? modelId : undefined,
    efforts = model?.effort_levels ?? [],
    other = otherModelValue(tool, modelId),
    modelChoices = [
      ...(customModel ? [{ value: customModel, label: customModel, icon: Brain, iconName: 'brain' }] : []),
      ...tool.models.map((item) => ({ value: item.id, label: item.label, icon: Brain, iconName: 'brain' })),
      { value: other, label: 'Other…', icon: Pencil, iconName: 'pencil', separatorBefore: true },
    ],
    // HS2-NHRDMW, HS2-53RV01: the provider's chat permission mode. Its hint describes the
    // selected mode; a mode with an explicit warning shows that warning instead.
    permissionModes = tool.permission_modes ?? [],
    permissionMode = permissionModes.find((mode) => mode.id === selection.permission_mode) ?? permissionModes.at(0);
  return (
    <section
      data-ai-provider={tool.id}
      data-ai-provider-default={String(isDefault)}
      data-other-model-value={other}
      data-permission-mode={permissionMode?.id}
      aria-label={`${tool.display_name} Defaults`}
    >
      <List gap="xs">
        <Text variant="h3" size="compact">
          {isDefault ? `${tool.display_name} (default)` : tool.display_name}
        </Text>
        <Grid minColumnWidth={FIELD_COLUMN} autoFill gap="m">
          <Select name={aiProviderModelName(tool.id)} label="Model" value={modelId} choices={modelChoices} />
          <Select
            name={aiProviderEffortName(tool.id)}
            label="Effort"
            value={selection.effort ?? efforts.at(0) ?? ''}
            disabled={!efforts.length}
            choices={efforts.map((value) => ({ value, label: value, icon: effortGaugeIcon(value), iconName: 'gauge' }))}
          />
          {permissionMode && (
            <Select
              name={aiProviderPermissionModeName(tool.id)}
              label="Chat Permissions"
              value={permissionMode.id}
              hint={permissionMode.warning ? `Warning: ${permissionMode.warning}` : permissionMode.description}
              choices={permissionModes.map((mode) => ({
                value: mode.id,
                label: mode.label,
                icon: mode.warning ? ShieldAlert : ShieldCheck,
                iconName: mode.warning ? 'shield-alert' : 'shield-check',
              }))}
            />
          )}
        </Grid>
      </List>
    </section>
  );
}

/**
 * Project Settings → AI tools (HS2-SW5S13, HS2-EK24KF): the project's default provider, then every
 * installed provider's own default model and effort.
 */
export function AiToolSettings({
  tools,
  selection,
  loading = false,
  readError = '',
  saveError = '',
  addBackupDialog,
}: {
  tools: readonly AiToolDescriptor[];
  selection: AiToolDefaults;
  loading?: boolean;
  readError?: string;
  saveError?: string;
  /** The open Add Backup Provider dialog, if any (HS2-CKEHAW). */
  addBackupDialog?: AiBackupDialogState;
}) {
  const feedback = (
    <>
      {readError && (
        <Text tone="danger" role="alert">
          {readError}
        </Text>
      )}
      {saveError && saveError !== readError && <Text tone="danger">{saveError}</Text>}
    </>
  );
  if (!tools.length)
    return (
      <section data-component="ai-tool-settings" aria-busy={String(loading)}>
        {loading && <Text tone="quiet">Loading AI tools…</Text>}
        {!loading && !readError && (
          <EmptyState
            icon={<LucideIcon size="xl" icon={Bot} name="bot" />}
            title="No AI Tools Detected"
            detail="Install or enable a drivable AI-tool plugin to configure Drive, AI shells, and AI chat."
          />
        )}
        {feedback}
      </section>
    );
  const active = tools.find((tool) => tool.id === selection.tool) ?? tools.at(0)!,
    backups = (selection.fallback_tools ?? []).filter((id) => id !== active.id && tools.some((tool) => tool.id === id)),
    unused = tools.filter((tool) => tool.id !== active.id && !backups.includes(tool.id)),
    // A default provider that is no longer installed contributes neither its model nor its effort.
    base: AiToolDefaults =
      active.id === selection.tool ? selection : { tool: active.id, providers: selection.providers };
  return (
    <section data-component="ai-tool-settings" aria-busy={String(loading)}>
      <List gap="l">
        <Text tone="quiet" className="ai-tool-settings__intro">
          Choose this project's AI defaults on this machine. Each provider keeps its own model and effort.
        </Text>
        {feedback}
        <Grid minColumnWidth={FIELD_COLUMN} autoFill className="ai-tool-settings__default">
          <Select
            name="ai-default-tool"
            label="Default AI Provider"
            hint="Used by Drive, AI shells, and AI chat unless you pick another provider."
            value={active.id}
            choices={tools.map((tool) => ({ value: tool.id, label: tool.display_name, icon: Bot, iconName: 'bot' }))}
          />
        </Grid>
        <section aria-label="Backup AI Providers">
          <List gap="xs">
            {/* HS2-CKEHAW: a ListHeader whose logical-end "+" opens the add dialog, as Commands' group
                headers carry their action; it is absent when no installed provider is left to add. Not
                `inline`: an inline header's action hit layer overflows the settings scroller by 4px
                (KF-D9Q0QY), while the standard header's inline margin contains it. */}
            {unused.length > 0 ? (
              <ListHeader
                label="Backup AI Providers"
                headingLevel={3}
                action={COMMANDS_AND_AI_ACTIONS.openAiBackupDialog.value}
                actionLabel="Add Backup Provider…"
                actionIcon={<LucideIcon icon={Plus} name="plus" />}
              />
            ) : (
              <ListHeader label="Backup AI Providers" headingLevel={3} />
            )}
            <Text tone="quiet">Automatic grouping tries these in order if an earlier provider cannot finish.</Text>
            {backups.length > 0 && (
              // HS2-83KTJF: the Commands list's rows (ListActionRow with a trailing "…" menu), dragged or
              // moved with Alt+Shift+Arrow through Kerf's wireListReorder; the order shown is the order tried.
              <List
                frame
                surface="base"
                ariaLabel="Backup AI Providers"
                rootAttributes={{ 'data-list-id': AI_BACKUP_LIST_ID }}
              >
                {backups.map((id) => {
                  const label = tools.find((tool) => tool.id === id)?.display_name ?? id;
                  return (
                    <ListActionRow
                      label={label}
                      icon={<LucideIcon icon={Bot} name="bot" />}
                      // The row's own activation opens the same "…" menu: Remove is its only command.
                      action={COMMANDS_AND_AI_ACTIONS.openAiBackupMenu.value}
                      itemId={id}
                      draggable={backups.length > 1}
                      rootAttributes={{ 'data-ai-backup': id }}
                      trailingMenu={{
                        label: `Actions for ${label}`,
                        icon: <LucideIcon icon={MoreHorizontal} name="more-horizontal" />,
                        items: [
                          {
                            label: 'Remove',
                            action: COMMANDS_AND_AI_ACTIONS.removeAiBackup.value,
                            tone: 'danger',
                            icon: <LucideIcon icon={Trash2} name="trash-2" />,
                            attributes: { 'data-tool': id },
                          },
                        ],
                      }}
                    />
                  );
                })}
              </List>
            )}
          </List>
        </section>
        {unused.length > 0 && <AddBackupDialog unused={unused} state={addBackupDialog} />}
        {tools.map((tool) => (
          <ProviderDefaults
            tool={tool}
            selection={providerSelection(base, tools, tool.id)}
            isDefault={tool.id === active.id}
          />
        ))}
      </List>
    </section>
  );
}

/**
 * Add Backup Provider (HS2-CKEHAW): the installed providers that are neither the default nor already a
 * backup, one chosen at a time; Add appends it to the end of the backups.
 */
function AddBackupDialog({ unused, state }: { unused: readonly AiToolDescriptor[]; state?: AiBackupDialogState }) {
  const chosen = state && unused.some((tool) => tool.id === state.choice) ? state.choice : unused[0].id;
  return (
    <DialogSurface
      label="Add Backup Provider"
      preferredWidth={remify(480)}
      viewportGutter={remify(16)}
      // Controlled open: the post-render pass opens and closes the native dialog (HS2-KMDJRH).
      rootAttributes={{ 'data-ai-backup-dialog': '', 'data-controlled-open': String(Boolean(state)) }}
      footer={
        <Row gap="xs" hAlign="right" wrap>
          <Button emphasis="plain" action={COMMANDS_AND_AI_ACTIONS.closeAiBackupDialog.value}>
            Cancel
          </Button>
          <Button
            emphasis="primary"
            action={COMMANDS_AND_AI_ACTIONS.addAiBackup.value}
            rootAttributes={{ 'data-tool': chosen }}
          >
            Add Provider
          </Button>
        </Row>
      }
    >
      {/* Kerf's RadioGroup: one of a few visible choices with native keyboard behavior. */}
      <RadioGroup
        name={AI_BACKUP_CHOICE_NAME}
        label="Provider"
        value={chosen}
        choices={unused.map((tool) => ({ value: tool.id, label: tool.display_name }))}
      />
    </DialogSurface>
  );
}
