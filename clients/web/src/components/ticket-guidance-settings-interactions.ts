import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { TICKET_GUIDANCE_ACTIONS, TICKET_GUIDANCE_TARGETS } from '../interaction-attrs/ticket-guidance';
import type { TicketGuidanceKind } from '../ticket-guidance';

/** What Project Settings › Ticket guidance does for each action (HS2-6HNKGA). */
export interface TicketGuidanceSettingsBindings {
  addTag(): void;
  edit(kind: TicketGuidanceKind, key: string): void;
  turnOff(kind: TicketGuidanceKind, key: string): void;
  reset(kind: TicketGuidanceKind, key: string): void;
  remove(key: string): void;
  /** The Tag, Guidance or Save To changed: keep the typed fields and re-check the tag (no write). */
  changeDraft(form: FormData): void;
  submit(form: FormData): void;
  cancel(): void;
  resetFromDialog(): void;
  retry(): void;
}

/** The entry an action targets: a row's or menu item's `data-guidance-type` and `data-guidance-key`. */
function entryOf(target: Element): { kind: TicketGuidanceKind; key: string } | undefined {
  const element = target.closest<HTMLElement>('[data-guidance-key]'),
    kind = element?.dataset.guidanceType,
    key = element?.dataset.guidanceKey;
  return (kind === 'category' || kind === 'tag') && key !== undefined ? { kind, key } : undefined;
}

/**
 * Wire Project Settings › Ticket guidance (HS2-6HNKGA): Add Tag Guidance…, each row and its "…" menu, and the
 * Edit/Add Guidance dialog. Shared by the app and its UX demo; returns a disposer.
 */
export function wireTicketGuidanceSettings(root: HTMLElement, bindings: TicketGuidanceSettingsBindings): () => void {
  const lifetime = createScope();
  const click = (selector: string, run: (target: Element) => void) => {
    lifetime.add(
      delegate(root, 'click', selector, (_event, target) => {
        run(target);
      }),
    );
  };
  const each = (selector: string, run: (kind: TicketGuidanceKind, key: string) => void) => {
    click(selector, (target) => {
      const entry = entryOf(target);
      if (entry) run(entry.kind, entry.key);
    });
  };
  click(TICKET_GUIDANCE_ACTIONS.addTagGuidance.selector, () => {
    bindings.addTag();
  });
  each(TICKET_GUIDANCE_ACTIONS.editTicketGuidance.selector, (kind, key) => {
    bindings.edit(kind, key);
  });
  each(TICKET_GUIDANCE_ACTIONS.turnOffTicketGuidance.selector, (kind, key) => {
    bindings.turnOff(kind, key);
  });
  each(TICKET_GUIDANCE_ACTIONS.resetTicketGuidance.selector, (kind, key) => {
    bindings.reset(kind, key);
  });
  each(TICKET_GUIDANCE_ACTIONS.deleteTicketGuidance.selector, (_kind, key) => {
    bindings.remove(key);
  });
  click(TICKET_GUIDANCE_ACTIONS.cancelTicketGuidance.selector, () => {
    bindings.cancel();
  });
  click(TICKET_GUIDANCE_ACTIONS.resetTicketGuidanceFromDialog.selector, () => {
    bindings.resetFromDialog();
  });
  click(TICKET_GUIDANCE_ACTIONS.retryTicketGuidance.selector, () => {
    bindings.retry();
  });
  const changed = (_event: Event, target: Element) => {
    const form = target.closest('form');
    if (form) bindings.changeDraft(new FormData(form));
  };
  // The Tag and Guidance fields report typing once it pauses (Kerf `commitDelay`), so a keystroke never
  // re-renders the dialog; Save To reports its choice at once.
  for (const field of [TICKET_GUIDANCE_TARGETS.tag.selector, TICKET_GUIDANCE_TARGETS.text.selector])
    lifetime.add(delegate(root, 'kui-commit', `${TICKET_GUIDANCE_TARGETS.dialog.selector} ${field}`, changed));
  lifetime.add(
    delegate(root, 'change', `${TICKET_GUIDANCE_TARGETS.dialog.selector} [name="ticket-guidance-scope"]`, changed),
  );
  lifetime.add(
    delegate(root, 'submit', TICKET_GUIDANCE_ACTIONS.submitTicketGuidance.selector, (event, target) => {
      event.preventDefault();
      bindings.submit(new FormData(target as HTMLFormElement));
    }),
  );
  lifetime.add(
    delegate(root, 'kui-request-close', TICKET_GUIDANCE_TARGETS.dialog.selector, (event, target) => {
      // Only the dialog's own close request counts.
      if (event.target !== target) return;
      bindings.cancel();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
