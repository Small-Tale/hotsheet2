import '@awesome.me/webawesome/dist/styles/utilities/visually-hidden.css';
import './quick-ticket-composer.css';

import { Button } from '@kerfjs/ui/button';
import { foregroundColorVar, remify } from '@kerfjs/ui/css-values';
import { FileDropZone, FilePickerTrigger } from '@kerfjs/ui/file-picker';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { SplitButton } from '@kerfjs/ui/split-button';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { DialogSurface, openDialog } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { Clock3, Minus, Paperclip, Plus, Star, Trash2, TriangleAlert, Upload } from 'lucide';

import { SEARCH_AND_COMPOSER_ACTIONS, SEARCH_AND_COMPOSER_TARGETS } from '../interaction-attrs/search-and-composer';
import { SHELL_AND_GLOBAL_TARGETS } from '../interaction-attrs/shell-and-global';
import { NEW_TICKET_COMPOSER_DROP_KEY } from '../ticket-drop-target';
import {
  type NewTicketDestination,
  newTicketDestinationActive,
  shownNewTicketDestination,
} from './new-ticket-destination';
import { type TicketPriority } from './priority-presentation';
import { TicketCategorySelect } from './ticket-category-select';
import { TicketPrioritySelect } from './ticket-priority-select';

/** The warning foreground of the composer's attachment notices. */
const WARNING_TEXT = foregroundColorVar('--wa-color-warning-on-quiet');
export interface QuickTicketComposerProps {
  expanded?: boolean;
  /**
   * An accepted close request is running Kerf's exit motion: the dialog is closing but keeps showing
   * the draft until it has closed (HS2-CR912H).
   */
  closing?: boolean;
  title?: string;
  followUpSource?: string;
  details?: string;
  category?: string;
  upNext?: boolean;
  /**
   * Why the selected source cannot start a ticket in Up Next (HS2-Y32T8A): the star stays mounted,
   * unpressed and disabled, with this reason as its tooltip.
   */
  upNextDisabledReason?: string;
  /** The new ticket's priority (HS2-V72HCC). */
  priority?: TicketPriority;
  milestone?: string;
  milestoneChoices?: readonly { value: string; label: string; disabled?: boolean }[];
  milestoneDisabledReason?: string;
  /** Create the ticket in Backlog instead of Not Started (HS2-V72HCC); Up Next clears it. */
  backlog?: boolean;
  /** The destination the toggle shows while neither Up Next nor Backlog is on (HS2-SMH0K5). */
  lastDestination?: NewTicketDestination;
  destinationOptionsOpen?: boolean;
  providerName?: string;
  /** The project default, which may differ from the selected or only writable source. */
  defaultSourceName?: string;
  sourceIsDefault?: boolean;
  /**
   * Writable ticket sources the new ticket can target. With two or more the footer offers a
   * source Select instead of the plain "Creating in" text (HS2-NZMJBJ).
   */
  sources?: readonly { value: string; label: string }[];
  /** The selected source's connection id. */
  source?: string;
  canCreate?: boolean;
  attachments?: readonly { id: string; name: string }[];
  attachmentsEnabled?: boolean;
  attachmentMessage?: string;
  attachmentError?: boolean;
  busy?: boolean;
  /** Unresolved recovery copies must be recovered or explicitly removed before Create. */
  recoveryBlocked?: boolean;
  submitting?: boolean;
  /** A dragged ticket is over the composer form (HS2-G8EK08). */
  dropTarget?: boolean;
  /** The body form's id, which the footer's Create ticket button names; unique per rendered composer. */
  formId?: string;
}

/**
 * Whether staged new-ticket files are stranded: the selected source cannot take attachments, so
 * creation is blocked until the user removes them or picks a source that can (HS2-8HHHK3).
 */
/** The error a blocked submit reports; a later source switch clears it (HS2-8HHHK3). */
export const STRANDED_ATTACHMENTS_MESSAGE =
  'Remove the staged attachments or choose a ticket source that supports attachments.';

/** `wireFilePickers` id of the composer header's Add trigger. */
export const NEW_TICKET_ATTACHMENT_PICKER = 'new-ticket-attachments';

export function strandedNewTicketAttachments(attachmentCount: number, attachmentsEnabled: boolean): boolean {
  return !attachmentsEnabled && attachmentCount > 0;
}

/** The composer's Kerf DialogSurface, a native `<dialog>` (HS2-CR912H). */
function composerDialog(root: ParentNode): HTMLDialogElement | null {
  return root.querySelector<HTMLDialogElement>(SEARCH_AND_COMPOSER_TARGETS.quickTicketComposer.selector);
}

/**
 * Open the expanded composer as a modal. The controlled-open pass opens it after each render too;
 * this covers a caller that wants it open before that pass runs. Returns false when it already is.
 */
export function showQuickTicketComposer(root: ParentNode): boolean {
  const dialog = composerDialog(root);
  if (!dialog?.isConnected || dialog.getAttribute('data-controlled-open') !== 'true') return false;
  if (dialog.open && dialog.matches(':modal')) return false;
  openDialog(dialog);
  return true;
}

/** The open composer's visible panel, which minimize and restore motion fly from and to (HS2-3JR0ZH). */
export function quickTicketComposerPanel(root: ParentNode): Element | null {
  const dialog = composerDialog(root);
  return dialog?.open ? dialog : null;
}

/** The composer while it runs its exit motion after the app closed it, else null. */
export function quickTicketComposerClosing(root: ParentNode): HTMLDialogElement | null {
  const dialog = composerDialog(root);
  return dialog?.open && dialog.getAttribute('data-controlled-open') === 'false' ? dialog : null;
}

/**
 * Settles once the composer has finished closing, so a restore right after a minimize does not fly
 * into a dialog that is still running its exit motion (HS2-3JR0ZH). Kerf closes the native dialog when
 * that motion ends, which fires `close`; a reopen meanwhile reverses the exit, so it settles too.
 */
export function quickTicketComposerHidden(root: ParentNode): Promise<void> {
  const dialog = quickTicketComposerClosing(root);
  if (!dialog) return Promise.resolve();
  return new Promise((resolve) => {
    const observer = new MutationObserver(() => {
      if (dialog.getAttribute('data-controlled-open') === 'true') done();
    });
    function done() {
      observer.disconnect();
      dialog?.removeEventListener('close', done);
      resolve();
    }
    dialog.addEventListener('close', done, { once: true });
    observer.observe(dialog, { attributes: true, attributeFilter: ['data-controlled-open'] });
  });
}

export function focusQuickTicketComposerTitle(root: ParentNode): boolean {
  const input = root.querySelector<HTMLElement>('[name="new-ticket-title"]');
  if (!input) return false;
  const composer = input.closest(SEARCH_AND_COMPOSER_TARGETS.quickTicketComposer.selector),
    active = input.ownerDocument.activeElement;
  // Deferred open/restore/staging frames must not override a newer field choice (HS2-2QR67T).
  if (active && active !== input && composer?.contains(active)) return false;
  input.focus({ preventScroll: true });
  return true;
}

const DESTINATION_COPY: Record<NewTicketDestination, { name: string; icon: typeof Star; iconName: string }> = {
  'up-next': { name: 'Up Next', icon: Star, iconName: 'star' },
  backlog: { name: 'Backlog', icon: Clock3, iconName: 'clock-3' },
};

/**
 * The new ticket's destination (HS2-SMH0K5): an icon toggle for the shown destination, star for Up
 * Next or clock for Backlog, and a menu that chooses between them. The quiet SplitButton owns the
 * two native buttons while PopupMenu owns the radio items and focus (HS2-9A4ABT, KF-MC9HXC).
 */
function NewTicketDestinationControl({
  upNext,
  backlog,
  lastDestination,
  optionsOpen,
  upNextDisabledReason,
  disabled,
}: {
  upNext: boolean;
  backlog: boolean;
  lastDestination: NewTicketDestination;
  optionsOpen: boolean;
  upNextDisabledReason?: string;
  disabled: boolean;
}) {
  const state = { upNext, backlog, last: lastDestination },
    shown = shownNewTicketDestination(state),
    active = newTicketDestinationActive(state),
    { name, icon, iconName } = DESTINATION_COPY[shown],
    unavailable = shown === 'up-next' ? upNextDisabledReason : undefined;
  return (
    <>
      <SplitButton
        action={SEARCH_AND_COMPOSER_ACTIONS.toggleNewTicketDestination.value}
        optionsAction={SEARCH_AND_COMPOSER_ACTIONS.toggleNewTicketDestinationOptions.value}
        optionsLabel="Choose Destination"
        optionsExpanded={optionsOpen}
        optionsDisabled={disabled}
        rootAttributes={{ 'data-new-ticket-destination': shown }}
        // Outlined like the category select beside it (HS2-BYSAKP, KF-VQ8CQ8).
        emphasis="secondary"
        tone="neutral"
        pressed={active}
        disabled={disabled || Boolean(unavailable)}
        accessibleLabel={active ? `Remove new ticket from ${name}` : `Add new ticket to ${name}`}
        title={unavailable ?? (active ? `Remove from ${name}` : `Add to ${name}`)}
        // Only the star fills when on, as everywhere else; a filled clock would hide its hands.
        icon={
          <LucideIcon icon={icon} name={iconName} appearance={active && shown === 'up-next' ? 'solid' : 'outline'} />
        }
      />
      <PopupMenu
        label="Choose Destination"
        context
        placement="bottom-end"
        rootAttributes={SEARCH_AND_COMPOSER_TARGETS.newTicketDestinationMenu.attrs}
        items={(['up-next', 'backlog'] as const).map((destination) => ({
          kind: 'radio' as const,
          label: DESTINATION_COPY[destination].name,
          icon: <LucideIcon icon={DESTINATION_COPY[destination].icon} name={DESTINATION_COPY[destination].iconName} />,
          action: SEARCH_AND_COMPOSER_ACTIONS.chooseNewTicketDestination.value,
          value: destination,
          checked: shown === destination,
          disabled: destination === 'up-next' && Boolean(upNextDisabledReason),
          disabledReason: destination === 'up-next' ? upNextDisabledReason : undefined,
        }))}
      />
    </>
  );
}

export function QuickTicketComposer({
  expanded = false,
  closing = false,
  title = '',
  followUpSource,
  details = '',
  category = 'task',
  upNext: requestedUpNext = false,
  upNextDisabledReason,
  priority = 'default',
  milestone = '',
  milestoneChoices,
  milestoneDisabledReason,
  backlog = false,
  lastDestination = 'up-next',
  destinationOptionsOpen = false,
  providerName = 'Hot Sheet',
  defaultSourceName = providerName,
  sourceIsDefault = true,
  sources = [],
  source,
  canCreate = true,
  attachments = [],
  attachmentsEnabled = true,
  attachmentMessage = '',
  attachmentError = false,
  busy = false,
  recoveryBlocked = false,
  submitting = false,
  dropTarget = false,
  formId = 'new-ticket-form',
}: QuickTicketComposerProps) {
  // Files staged for a source that takes attachments stay listed after switching to one that does
  // not; creation is blocked until the user removes them or switches back (HS2-8HHHK3).
  const strandedAttachments = strandedNewTicketAttachments(attachments.length, attachmentsEnabled);
  // A source without Up Next never shows the star pressed, even when the draft chose it elsewhere.
  const upNext = requestedUpNext && !upNextDisabledReason;
  const showDraft = expanded || closing;
  // The actions are the DialogSurface footer, docked below the scrolling body, so Cancel and Create
  // ticket stay in view however tall the draft grows on a phone (HS2-QNKA3Z). The submit button
  // joins the body's form through its form attribute.
  const footer = showDraft ? (
    <div class="quick-ticket-composer__footer">
      {sources.length > 1 && sources[0] ? (
        <Row gap="xs" vAlign="middle" className="quick-ticket-composer__source">
          <Text variant="span" tone="quiet" size="compact" border="none" flush aria-hidden="true">
            Creating in
          </Text>
          <Select
            name="new-ticket-source"
            ariaLabel="Ticket Source"
            value={source ?? sources[0].value}
            choices={sources}
            size="compact"
            triggerWidth="fit-content"
            disabled={submitting}
          />
        </Row>
      ) : (
        <Text variant="span" tone="quiet" size="compact" border="none" flush>
          Creating in {providerName}
        </Text>
      )}
      <div class="quick-ticket-composer__actions">
        <Button
          type="button"
          emphasis="plain"
          action={'cancel-ticket-composer'}
          disabled={submitting}
          rootAttributes={{ 'data-dialog-close': '' }}
        >
          Cancel
        </Button>
        <Button
          type="submit"
          form={formId}
          emphasis="primary"
          disabled={!canCreate || strandedAttachments || busy || submitting || recoveryBlocked}
        >
          {submitting ? 'Creating…' : 'Create ticket'}
        </Button>
      </div>
    </div>
  ) : undefined;
  return (
    // Kerf DialogSurface owns the modal panel, title, Close, width, and viewport cap (HS2-CR912H); the
    // controlled-open pass opens and closes it from `expanded`. A close request clears that state in
    // the same turn (quick-ticket-composer-interactions.ts).
    <DialogSurface
      label={followUpSource ? `Create follow-up to ${followUpSource}` : 'Create ticket'}
      preferredWidth={remify(928)}
      viewportGutter={remify(16)}
      // The dynamic viewport bounds the height on every width instead of the phone default's 80vh, so
      // a phone composer uses the space below it (HS2-QNKA3Z).
      maxHeight="viewport"
      bodyInset="none"
      footer={footer}
      rootAttributes={{
        ...SEARCH_AND_COMPOSER_TARGETS.quickTicketComposer.attrs,
        'data-key': 'quick-ticket-composer',
        'data-controlled-open': String(expanded),
      }}
      headerActions={
        // Minimize keeps the draft and lists it in the Minimized control, with the reader's
        // Minimize icon beside the dialog's Close (HS2-3JR0ZH).
        showDraft ? (
          <Button
            emphasis="plain"
            action={SEARCH_AND_COMPOSER_ACTIONS.minimizeTicketComposer.value}
            disabled={submitting}
            ariaLabel="Minimize New Ticket"
            title="Minimize"
            icon={<LucideIcon icon={Minus} name="minus" />}
          />
        ) : undefined
      }
    >
      {showDraft && (
        <form
          id={formId}
          class="quick-ticket-composer"
          {...SEARCH_AND_COMPOSER_ACTIONS.createTicketForm.attrs}
          {...SEARCH_AND_COMPOSER_TARGETS.newTicketDropTarget.attrs}
          {...SHELL_AND_GLOBAL_TARGETS.duplicateTicketDropAction.attrs}
          data-ticket-drop-key={NEW_TICKET_COMPOSER_DROP_KEY}
          data-dragging-ticket={dropTarget ? 'true' : undefined}
          data-submitting={String(submitting)}
        >
          {!sourceIsDefault && (
            <div class="quick-ticket-composer__source-warning">
              <StateBanner
                title={`Creating in ${providerName}`}
                detail={`This is not the default ticket source (${defaultSourceName}).`}
                tone="warning"
                urgency="status"
                copyLayout="stacked"
                icon={<LucideIcon icon={TriangleAlert} name="triangle-alert" />}
              />
            </div>
          )}
          <TextField
            className="quick-ticket-composer__title"
            name="new-ticket-title"
            label="Ticket Title"
            value={title}
            autofocus
            required
          />
          <div class="quick-ticket-composer__metadata">
            <TicketCategorySelect name="new-ticket-category" label="Category" value={category} />
            <NewTicketDestinationControl
              upNext={upNext}
              backlog={backlog}
              lastDestination={lastDestination}
              optionsOpen={destinationOptionsOpen}
              upNextDisabledReason={upNextDisabledReason}
              disabled={submitting}
            />
          </div>
          <div class="quick-ticket-composer__placement" data-milestone={milestoneChoices ? 'true' : undefined}>
            <div class="quick-ticket-composer__priority">
              <TicketPrioritySelect name="new-ticket-priority" label="Priority" value={priority} />
            </div>
            {milestoneChoices && (
              <div class="quick-ticket-composer__milestone">
                <Select
                  label="Milestone"
                  name="new-ticket-milestone"
                  value={milestoneDisabledReason ? '' : milestone}
                  choices={milestoneChoices}
                  disabled={Boolean(milestoneDisabledReason) || submitting}
                  hint={milestoneDisabledReason}
                />
              </div>
            )}
          </div>
          <label class="quick-ticket-composer__details">
            <span>Details</span>
            <textarea name="new-ticket-details" rows={1} data-morph-skip>
              {details}
            </textarea>
          </label>
          <section class="quick-ticket-composer__attachments" aria-label="New Ticket Attachments">
            <header>
              <span>
                <LucideIcon size={14.4} icon={Paperclip} name="paperclip" />
                Attachments
              </span>
              {attachmentsEnabled && (
                <FilePickerTrigger
                  label="Add"
                  accessibleLabel="Browse attachments for new ticket"
                  icon={<LucideIcon icon={Plus} name="plus" />}
                  multiple
                  name="new-ticket-attachments"
                  pickerId={NEW_TICKET_ATTACHMENT_PICKER}
                />
              )}
              {strandedAttachments && (
                <Button
                  emphasis="plain"
                  tone={'danger'}
                  size="compact"
                  action={SEARCH_AND_COMPOSER_ACTIONS.clearNewTicketAttachments.value}
                  disabled={submitting}
                  ariaLabel="Remove All Staged Attachments"
                  icon={<LucideIcon size={14.4} icon={Trash2} name="trash-2" />}
                >
                  Remove All
                </Button>
              )}
            </header>
            {attachments.length > 0 && (
              <div class="quick-ticket-composer__attachment-list">
                {attachments.map((item) => (
                  <div class="quick-ticket-composer__attachment" data-pending-attachment-id={item.id}>
                    <LucideIcon size={14.4} icon={Paperclip} name="paperclip" />
                    <span title={item.name}>{item.name}</span>
                    <Button
                      icon={<LucideIcon icon={Trash2} name="trash-2" />}
                      ariaLabel={`Remove ${item.name}`}
                      action={SEARCH_AND_COMPOSER_ACTIONS.removeNewTicketAttachment.value}
                      emphasis="plain"
                      tone="danger"
                      size="compact"
                      rootAttributes={{ 'data-pending-attachment-id': item.id }}
                    />
                  </div>
                ))}
              </div>
            )}
            {attachmentsEnabled ? (
              <FileDropZone
                title="Drop attachment files anywhere in this area or browse"
                accessibleLabel="Drop or browse attachments for new ticket"
                icon={<LucideIcon icon={Upload} name="upload" />}
                multiple
                name="new-ticket-attachments"
                pickerId={NEW_TICKET_ATTACHMENT_PICKER}
              />
            ) : strandedAttachments ? (
              <Text
                variant="p"
                size="compact"
                flush
                color={WARNING_TEXT}
                role="status"
                data-new-ticket-attachments-stranded="true"
              >
                {providerName} does not support attachments. Remove the{' '}
                {attachments.length === 1 ? 'staged file' : `${attachments.length} staged files`} or choose a source
                that supports attachments to create this ticket.
              </Text>
            ) : (
              <Text variant="p" size="compact" flush color={WARNING_TEXT}>
                This ticket provider does not support attachments.
              </Text>
            )}
            {attachmentMessage && (
              <Text
                variant="p"
                size="compact"
                flush
                tone={attachmentError ? 'danger' : 'quiet'}
                role={attachmentError ? 'alert' : 'status'}
              >
                {attachmentMessage}
              </Text>
            )}
          </section>
          {!canCreate && (
            <p class="quick-ticket-composer__notice" role="status">
              This ticket provider does not support creating tickets.
            </p>
          )}
        </form>
      )}
    </DialogSurface>
  );
}
