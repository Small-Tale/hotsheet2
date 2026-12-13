import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { createAttachmentRepairController } from '../features/attachment-repair';
import {
  ATTACHMENT_REPAIR_ACTIONS,
  ATTACHMENT_REPAIR_DIALOG,
  ATTACHMENT_REPAIR_SOURCE,
} from '../interaction-attrs/attachment-repair';

function formText(form: FormData, name: string): string {
  const value = form.get(name);
  return typeof value === 'string' ? value : '';
}

export function wireAttachmentRepairDialog(
  root: HTMLElement,
  repair: ReturnType<typeof createAttachmentRepairController>,
) {
  const lifetime = createScope();
  function close(): void {
    repair.close();
    if (!repair.state.peek()) {
      queueMicrotask(() => root.querySelector<HTMLElement>(ATTACHMENT_REPAIR_ACTIONS.open.selector)?.focus());
    }
  }
  lifetime.add(delegate(root, 'click', ATTACHMENT_REPAIR_ACTIONS.close.selector, close));
  lifetime.add(
    delegate(root, 'kui-request-close', ATTACHMENT_REPAIR_DIALOG.selector, (event) => {
      event.preventDefault();
      close();
    }),
  );
  lifetime.add(
    delegate(root, 'change', ATTACHMENT_REPAIR_SOURCE.selector, (_event, target) => {
      const form = target.closest('form');
      if (!form) return;
      const values = new FormData(form);
      repair.select(formText(values, 'source'), formText(values, 'backup'));
    }),
  );
  lifetime.add(
    delegate(root, 'submit', ATTACHMENT_REPAIR_ACTIONS.submit.selector, (event, target) => {
      event.preventDefault();
      if (!(target instanceof HTMLFormElement)) return;
      const values = new FormData(target);
      void repair.submit(formText(values, 'backup'), values.has('lfs-ready'));
    }),
  );
  return lifetime.dispose;
}
