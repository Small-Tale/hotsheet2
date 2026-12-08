import './ai-conversation.css';

import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { ProgressRing } from '@kerfjs/ui/progress-ring';
import { Text } from '@kerfjs/ui/text';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { Brain, ChevronDown, Download, Square } from 'lucide';

import { hostActionsAvailableHere, hostOnlyDisabledReason } from '../host-only-actions';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import type { AIConversationProps } from './ai-conversation';
import { providerModelEffortEntries } from './provider-model-effort-menu';

/**
 * The conversation's toolbar controls: the provider/model/effort selector, Save, and Stop. The
 * dialog renders them in its header toolbar; the bottom drawer renders them in its tab toolbar,
 * so the embedded presentation carries no title bar or settings row (HS2-DMH8MX, HS2-59F7WK).
 * Every control dispatches the same delegated actions `wireAiConversation` handles.
 */
export function AIConversationToolbar({
  tool,
  messages,
  busy,
  interruptible,
  presentation = 'dialog',
  providerId,
  providers = [],
  canChangeProvider = false,
  model,
  effort,
  models = [],
  efforts = [],
  canChangeModel = false,
  canChangeEffort = false,
  permissionMode,
  permissionModes = [],
  canChangePermissionMode = false,
  readOnly = false,
  readOnlyContext = 'saved',
  hostActionsAvailable = hostActionsAvailableHere(),
  contextReading,
  contextCompact = false,
}: AIConversationProps) {
  const previewOnly = readOnly && readOnlyContext === 'preview',
    // The drawer's tab toolbar uses compact borderless groups beside its own controls, and its
    // menu opens upward from the bottom drawer; the dialog header keeps contained default groups
    // and opens the menu downward.
    embedded = presentation === 'embedded',
    groupStyle = embedded ? ({ appearance: 'borderless', size: 'compact' } as const) : {};
  const saveAction = previewOnly ? null : (
    <button
      type="button"
      {...COMMANDS_AND_AI_ACTIONS.saveConversation.attrs}
      disabled={busy || messages.length === 0 || !hostActionsAvailable}
      aria-label="Save Conversation"
      title={
        hostOnlyDisabledReason('conversation-export', hostActionsAvailable) ??
        (busy ? 'Wait for the active response before saving' : 'Save conversation')
      }
    >
      <LucideIcon icon={Download} name="download" />
    </button>
  );
  const stopAction =
    busy && interruptible ? (
      <button
        type="button"
        {...COMMANDS_AND_AI_ACTIONS.stopConversation.attrs}
        aria-label={`Stop ${tool}`}
        title={`Stop ${tool}`}
      >
        <LucideIcon icon={Square} name="square" />
      </button>
    ) : null;
  const activeModel = models.find((item) => item.id === model),
    currentModelLabel = activeModel?.label ?? model ?? '',
    customModel = model && !activeModel ? model : undefined,
    currentEffort = effort ?? (efforts.length ? efforts[0] : undefined);
  const providerChoices = providers.filter((item) => item.id !== providerId),
    providerChangeable = canChangeProvider && providerChoices.length > 0,
    currentProviderLabel = providers.find((item) => item.id === providerId)?.label ?? tool,
    permissionChangeable = canChangePermissionMode && permissionModes.length > 0;
  const sessionControls =
    !readOnly &&
    (providerChangeable ||
      (canChangeModel && models.length) ||
      (canChangeEffort && efforts.length) ||
      permissionChangeable) ? (
      <>
        <ToolbarControlGroup single nestedDropdown content="mixed" {...groupStyle}>
          <PopupMenu
            label={
              permissionChangeable
                ? 'Change Provider, Model, Effort, and Permissions'
                : 'Change Provider, Model, and Effort'
            }
            triggerContent={
              <span class="ai-conversation__model" data-component="conversation-model-control">
                {/* HS2-RH6AJ3: a reported window fills the ring; without one the brain icon stays. */}
                {contextReading?.windowTokens !== undefined ? (
                  <ProgressRing
                    size="small"
                    value={contextReading.usedTokens}
                    max={contextReading.windowTokens}
                    label="Context used"
                    valueText={contextReading.title}
                    tone={contextReading.tone}
                    rootAttributes={{ 'data-conversation-context-ring': '' }}
                  />
                ) : (
                  <LucideIcon icon={Brain} name="brain" color={uiColor('neutral-on-quiet')} />
                )}
                {canChangeModel && currentModelLabel ? (
                  <span class="ai-conversation__model-name">
                    <Text variant="span" size="compact" wrap="truncate" title={model}>
                      {currentModelLabel}
                    </Text>
                  </span>
                ) : null}
                {contextReading && !contextCompact ? (
                  <Text variant="span" size="compact" tone="quiet" data-conversation-context="">
                    {`· ${contextReading.text}`}
                  </Text>
                ) : null}
                <LucideIcon icon={ChevronDown} name="chevron-down" color={uiColor('neutral-on-quiet')} />
              </span>
            }
            caret={false}
            placement={embedded ? 'top-end' : 'bottom-end'}
            rootAttributes={{ 'data-conversation-model-menu': 'true' }}
            items={[
              // HS2-RH6AJ3: the exact reading heads the menu, above Provider.
              ...(contextReading
                ? [{ kind: 'heading' as const, label: contextReading.title }, { kind: 'divider' as const }]
                : []),
              ...providerModelEffortEntries({
                actions: {
                  provider: 'select-conversation-provider',
                  model: 'select-conversation-model',
                  effort: 'select-conversation-effort',
                  manualModel: 'open-conversation-manual-model',
                  permissionMode: 'select-conversation-permission-mode',
                },
                providers: providerChangeable
                  ? { choices: providers, currentId: providerId, currentLabel: currentProviderLabel }
                  : undefined,
                model:
                  canChangeModel && models.length > 0
                    ? { choices: models, currentId: activeModel?.id, currentLabel: currentModelLabel, customModel }
                    : undefined,
                effort: canChangeEffort && efforts.length > 0 ? { efforts, current: currentEffort } : undefined,
                permission: permissionChangeable ? { modes: permissionModes, current: permissionMode } : undefined,
              }),
            ]}
          />
        </ToolbarControlGroup>
      </>
    ) : null;
  return (
    <>
      {sessionControls}
      {(saveAction || stopAction) && (
        <ToolbarControlGroup label={`${tool} Conversation Actions`} {...groupStyle}>
          <>
            {saveAction}
            {stopAction}
          </>
        </ToolbarControlGroup>
      )}
    </>
  );
}
