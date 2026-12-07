import './ticket-code-review.css';

import { Text } from '@kerfjs/ui/text';

/**
 * The notice shown where review actions need a configured Git diff tool. Code review owns it, and
 * the change-evidence dialog composes it rather than rendering this component's class (HS2-WP69TD).
 */
export function DiffToolMissingNotice() {
  return (
    <div class="ticket-code-review__notice" role="status">
      <Text variant="p" size="compact" tone="quiet" flush>
        No Git diff tool is configured for this checkout. Set <code>diff.tool</code> to enable review actions.
      </Text>
    </div>
  );
}
