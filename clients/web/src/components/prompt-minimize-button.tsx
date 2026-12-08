import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { Minus } from 'lucide';

import { TOP_LAYER_DISMISS_ATTRIBUTE } from '../top-layer-overlay';

export interface PromptMinimizeButtonProps {
  /** The accessible name, such as "Minimize Question". */
  label: string;
  /** The minimize action's attributes and the prompt's key. */
  attributes: Record<string, string>;
}

/**
 * HS2-Y1MACR: the reader's Minimize control at an AI prompt's header end. It puts the prompt, unanswered,
 * into the Minimized control; it never answers, dismisses, or pauses notifications.
 */
export function PromptMinimizeButton({ label, attributes }: PromptMinimizeButtonProps) {
  return (
    <ToolbarControlGroup appearance="borderless" label="Prompt Window">
      <button
        type="button"
        aria-label={label}
        title="Minimize"
        data-prompt-minimize=""
        {...{ [TOP_LAYER_DISMISS_ATTRIBUTE]: '' }}
        {...attributes}
      >
        <LucideIcon icon={Minus} name="minus" />
      </button>
    </ToolbarControlGroup>
  );
}
