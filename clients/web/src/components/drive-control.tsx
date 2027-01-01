import { SplitButton } from '@kerfjs/ui/split-button';

import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';

export interface DriveControlProps {
  running: boolean;
  tool?: string;
  disabled?: boolean;
  disabledReason?: string;
  optionsOpen?: boolean;
  optionsDisabled?: boolean;
  /**
   * Why Drive names this provider rather than the default, such as "Codex is at its usage limit
   * until 7:38 AM." (HS2-99S0ME). It joins the tooltip, which browsers also expose as the primary
   * half's accessible description; the accessible name stays "Drive with <provider>".
   */
  note?: string;
}

/**
 * The project sidebar's Drive action with its provider/model/effort options trigger: a Kerf
 * SplitButton on the success fill that switches to the neutral fill while the workflow runs
 * (KF-KFC7C2, HS2-TQDZET). The unstyled wrapper keeps the `drive-control` identity and running
 * state that the sidebar and tests read. With no provider override, `tool` is the provider the
 * default walk will use, and `note` says why it is not the default (HS2-99S0ME).
 */
export function DriveControl({
  running,
  tool = 'AI tool',
  disabled = false,
  disabledReason,
  optionsOpen = false,
  optionsDisabled = false,
  note,
}: DriveControlProps) {
  const actionLabel = running ? `${tool} workflow is running` : `Drive with ${tool}`,
    tooltip = !running && note ? `${actionLabel}. ${note}` : actionLabel;
  return (
    <div data-component="drive-control" data-running={String(running)}>
      <SplitButton
        label={running ? `${tool} running` : `Drive with ${tool}`}
        accessibleLabel={actionLabel}
        action={COMMANDS_AND_AI_ACTIONS.toggleDrive.value}
        optionsLabel="Choose Drive Provider, Model, and Effort"
        optionsAction={COMMANDS_AND_AI_ACTIONS.toggleDriveOptions.value}
        optionsExpanded={optionsOpen}
        tone={running ? 'neutral' : 'success'}
        fill
        disabled={disabled}
        optionsDisabled={optionsDisabled}
        title={disabledReason ?? tooltip}
      />
    </div>
  );
}
