import { Button } from '@kerfjs/ui/button';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Trash2 } from 'lucide';

import { TICKET_SELECTION_ACTIONS } from '../interaction-attrs/ticket-selection';

/** The Trash view's standalone outlined danger action. */
export function EmptyTrashAction() {
  return (
    <Button
      emphasis="secondary"
      tone="danger"
      action={TICKET_SELECTION_ACTIONS.openEmptyTrash.value}
      icon={<LucideIcon icon={Trash2} name="trash-2" />}
    >
      Empty Trash
    </Button>
  );
}
