import './stable-value.css';

import { Text } from '@kerfjs/ui/text';

export interface StableValueProps {
  /** The current reading, such as `36.1 MB/s`. */
  value: string;
  /**
   * The widest value the slot is expected to show, such as `888.8 MB/s` (HS2-KJH8H0). It is drawn invisibly
   * under the value, so the slot is never narrower than it, and is hidden from assistive technology.
   */
  template: string;
  /** Where the value sits inside the reserved width: `end` for a numeric table column, `start` beside an icon. */
  align?: 'start' | 'end';
  tone?: 'default' | 'quiet';
  title?: string;
}

/**
 * A compact numeric reading that keeps a stable minimum width (HS2-KJH8H0): its slot is at least as wide as a
 * max-value template in the same type, and its digits are tabular, so a changing value never moves its
 * neighbors. A value wider than the template still shows whole and widens the slot.
 */
export function StableValue({ value, template, align = 'end', tone = 'default', title }: StableValueProps) {
  return (
    <span class="stable-value" data-align={align} data-stable-template={template}>
      <span class="stable-value__template" aria-hidden="true">
        <Text variant="span" size="compact" wrap="nowrap">
          {template}
        </Text>
      </span>
      <span class="stable-value__value">
        <Text variant="span" size="compact" tone={tone} align={align} wrap="nowrap" title={title}>
          {value}
        </Text>
      </span>
    </span>
  );
}
