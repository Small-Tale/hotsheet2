import { wireMessageComposers } from '@kerfjs/ui/wire-message-composers';
import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { revealContextPopupMenu, viewportSafePointerPosition } from '../context-menu-position';
import { toggleActivityGroup } from '../conversation-activity-disclosure';
import { composerConversationId } from '../conversation-composers';
import { conversationContextMenu } from '../conversation-context-menu';
import { type ConversationHistoryDirection, conversationHistoryDirection } from '../conversation-history';
import type { ConversationRowFocusContinuity } from '../conversation-row-focus';
import { followConversationEnd } from '../conversation-scroll';
import { type ConversationSelectionModifiers, conversationSelectionModifiers } from '../conversation-selection';
import { coalescedKeyedDraft, scheduleDraft } from '../draft-input-coalescing';
import { COMMANDS_AND_AI_ACTIONS, COMMANDS_AND_AI_TARGETS } from '../interaction-attrs/commands-and-ai';
import { wireKeyboardContextMenu } from '../keyboard-context-menu';
import { isConversationSurfaceLifecycleEvent } from './ai-conversation';
import { wireContextMenuDismissal } from './context-menu-dismissal';
import { wireDialogFooterFollow } from './dialog-footer-follow';
import { wireEmbeddedComposerClearance } from './embedded-composer-clearance';

/**
 * Side effects for the AIConversation surface (HS2-RWY78R). Production passes the conversation
 * controller; the UX demo passes fixture scenario changes, so both run the same handlers.
 */
export interface AiConversationBindings {
  readonly rowFocus?: ConversationRowFocusContinuity;
  /** The conversation surface itself (not a nested popup) finished hiding. */
  readonly onHidden: () => void;
  readonly save: () => void;
  /** Plain, toggle (Cmd on Apple platforms, Ctrl elsewhere), or Shift-extend pick (HS2-WV88W3). */
  readonly pickMessage: (connectionId: string, messageId: string, modifiers: ConversationSelectionModifiers) => void;
  readonly contextMessageIds: (connectionId: string, messageId: string) => readonly string[];
  readonly copyMessages: (connectionId: string, messageIds: readonly string[]) => void;
  readonly downloadMessages: (connectionId: string, messageIds: readonly string[]) => void;
  /**
   * Record the composer's text for `connectionId` (the active conversation when omitted). It arrives at
   * a typing pause, focus loss, send, history recall or close, not per keystroke; a key that empties or
   * fills the field publishes at once, so Send never lags the text (HS2-VX4PW6).
   */
  readonly setDraft: (value: string, connectionId?: string) => void;
  /**
   * Whether the app's recorded draft for `connectionId` is blank. A key that changes that publishes at
   * once; without it every key publishes at once.
   */
  readonly draftIsBlank?: (connectionId?: string) => boolean;
  /**
   * Step the composer through its own conversation's sent messages (HS2-AJQKK0), `connectionId`
   * (the active conversation when omitted, HS2-TZ88ZS). Returns the text to show, or `undefined`
   * when there is nowhere to go and the arrow key keeps its default.
   */
  readonly recallHistory: (
    direction: ConversationHistoryDirection,
    currentValue: string,
    connectionId?: string,
  ) => string | undefined;
  /**
   * Send the draft of the conversation whose composer submitted, `connectionId` (the active
   * conversation when the composer names none). Never the globally active one (HS2-TZ88ZS).
   */
  readonly send: (connectionId?: string) => void;
  readonly stop: () => void;
  readonly selectProvider: (id: string) => void;
  /** HS2-NAR3Y0: continue a chat whose provider is at its limit on `tool`, in a new chat. */
  readonly continueElsewhere?: (connectionId: string, tool: string) => void;
  readonly selectModel: (model: string) => void;
  readonly selectEffort: (effort: string) => void;
  /** Switch the chat's permission mode (HS2-NHRDMW). */
  readonly selectPermissionMode?: (mode: string) => Promise<void> | void;
  readonly openManualModel: () => void;
}

const valueOf = (target: Element) => (target as HTMLElement).dataset.value ?? '';

const NESTED_MESSAGE_CONTROL = 'a,button,input,select,textarea';

function pickedMessage(target: Element) {
  return {
    connectionId: target.closest<HTMLElement>('[data-selection-id]')?.dataset.selectionId,
    messageId: (target as HTMLElement).dataset.messageId,
  };
}

/** Wire the AIConversation surface, composer, and AI menus under `root`. */
export function wireAiConversation(root: HTMLElement, bindings: AiConversationBindings): () => void {
  const lifetime = createScope();
  if (bindings.rowFocus) lifetime.add(bindings.rowFocus.wire(root));
  // The reader's text selection as it stood when the current secondary press went down (HS2-FZ4RQN).
  // WebKit and macOS select the word under the pointer as part of a secondary click, before
  // `contextmenu`, so only a selection that already existed at the press keeps the native menu.
  let selectionBeforeSecondaryPress: string | undefined;
  const openMessageMenu = (target: Element, x: number, y: number) => {
    const { connectionId, messageId } = pickedMessage(target);
    if (!connectionId || !messageId) return;
    const messageIds = bindings.contextMessageIds(connectionId, messageId);
    if (!messageIds.length) return;
    // Kerf flips and shifts the menu at the point; the app estimates no menu size (HS2-52JZA3).
    const anchor = viewportSafePointerPosition(x, y, window.innerWidth, window.innerHeight);
    conversationContextMenu.value = { connectionId, messageIds: [...messageIds], ...anchor };
    revealContextPopupMenu('conversation', undefined, root);
  };
  lifetime.add(
    wireContextMenuDismissal(root, [
      {
        surface: 'conversation',
        isOpen: () => Boolean(conversationContextMenu.value),
        stateToken: () => conversationContextMenu.value,
        close: () => {
          conversationContextMenu.value = undefined;
        },
        hide: true,
      },
    ]),
  );
  lifetime.add(
    delegateCapture(
      root,
      'kui-request-close',
      COMMANDS_AND_AI_TARGETS.aiConversationDialog.selector,
      (event, target) => {
        if (isConversationSurfaceLifecycleEvent(event, target)) {
          conversationContextMenu.value = undefined;
          bindings.onHidden();
        }
      },
    ),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.saveConversation.selector, () => {
      bindings.save();
    }),
  );
  lifetime.add(
    delegate(root, 'contextmenu', COMMANDS_AND_AI_ACTIONS.pickConversationMessage.selector, (event, target) => {
      const readerSelection = selectionBeforeSecondaryPress ?? window.getSelection()?.toString();
      selectionBeforeSecondaryPress = undefined;
      if ((event.target as Element).closest(NESTED_MESSAGE_CONTROL) || readerSelection) return;
      event.preventDefault();
      const pointer = event as MouseEvent;
      openMessageMenu(target, pointer.clientX, pointer.clientY);
    }),
  );
  lifetime.add(
    delegate(root, 'click', '[data-conversation-context-action]', (_event, target) => {
      const request = conversationContextMenu.value;
      if (!request) return;
      conversationContextMenu.value = undefined;
      if ((target as HTMLElement).dataset.conversationContextAction === 'copy')
        bindings.copyMessages(request.connectionId, request.messageIds);
      else bindings.downloadMessages(request.connectionId, request.messageIds);
    }),
  );
  // Shift- and Cmd/Ctrl-clicks pick messages instead of extending the page's text selection. A
  // secondary press (right button, or Ctrl-click on macOS) records the selection before the press.
  lifetime.add(
    delegateCapture(root, 'mousedown', COMMANDS_AND_AI_ACTIONS.pickConversationMessage.selector, (event) => {
      const press = event as MouseEvent;
      if (press.button === 2 || (press.button === 0 && press.ctrlKey))
        selectionBeforeSecondaryPress = window.getSelection()?.toString() ?? '';
      const modifiers = conversationSelectionModifiers(press);
      if ((modifiers.extend || modifiers.toggle) && !(event.target as Element).closest(NESTED_MESSAGE_CONTROL))
        event.preventDefault();
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.pickConversationMessage.selector, (event, target) => {
      // A press that ends in a click (Ctrl-click off macOS) opened no context menu.
      selectionBeforeSecondaryPress = undefined;
      const modifiers = conversationSelectionModifiers(event as MouseEvent);
      if ((event.target as Element).closest(NESTED_MESSAGE_CONTROL)) return;
      // A plain click that ends a text drag is reading, not picking; a modified click is always a pick.
      if (!modifiers.extend && !modifiers.toggle && window.getSelection()?.toString()) return;
      const { connectionId, messageId } = pickedMessage(target);
      if (connectionId && messageId) bindings.pickMessage(connectionId, messageId, modifiers);
    }),
  );
  // Kerf activates a focused message on plain Enter/Space as a click without modifiers; Shift or
  // Cmd/Ctrl with Enter/Space is handled here first and cancelled so Kerf skips it (KF-45RNDS).
  lifetime.add(
    delegateCapture(root, 'keydown', COMMANDS_AND_AI_ACTIONS.pickConversationMessage.selector, (event, target) => {
      const keyboard = event as KeyboardEvent,
        modifiers = conversationSelectionModifiers(keyboard);
      if (event.target !== target || keyboard.altKey || !(modifiers.extend || modifiers.toggle)) return;
      if (keyboard.key !== 'Enter' && keyboard.key !== ' ' && keyboard.key !== 'Spacebar') return;
      event.preventDefault();
      if (keyboard.repeat) return;
      const { connectionId, messageId } = pickedMessage(target);
      if (connectionId && messageId) bindings.pickMessage(connectionId, messageId, modifiers);
    }),
  );
  // HS2-XT3BA1: Shift+F10 or the context-menu key on the focused message, through the shared helper, whose
  // echo guard keeps Chromium's keyboard `contextmenu` from reopening the menu at the pointer handler.
  lifetime.add(
    wireKeyboardContextMenu(root, COMMANDS_AND_AI_ACTIONS.pickConversationMessage.selector, (target, keyboard) => {
      if (keyboard.target !== target) return false;
      // A held key keeps the open menu, and still takes the key from the browser.
      if (keyboard.repeat) return true;
      const rect = target.getBoundingClientRect();
      openMessageMenu(target, rect.left + 20, rect.top + 20);
      return true;
    }),
  );
  // A click anywhere in an activity group toggles it collapsed/expanded, except on its nested
  // feedback controls or links, or while the person is selecting its text (HS2-Y3SGH3). The header
  // toggle is a Kerf ListHeader button, so Enter and Space reach this handler as a click.
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.toggleConversationActivity.selector, (event, target) => {
      const control = (event.target as Element).closest('a,button,wa-button,input,select,textarea');
      if (control && !control.matches(COMMANDS_AND_AI_ACTIONS.toggleConversationActivity.selector)) return;
      if (!control && window.getSelection()?.toString()) return;
      const groupId =
        (target as HTMLElement).dataset.activityGroup ??
        target.closest<HTMLElement>('[data-activity-group]')?.dataset.activityGroup;
      if (groupId)
        toggleActivityGroup(target.closest<HTMLElement>('[data-selection-id]')?.dataset.selectionId, groupId);
    }),
  );
  // Writing the draft re-renders the whole app (HS2-VX4PW6). Keyed by conversation, so a draft still
  // waiting for its pause lands in its own conversation even when another one becomes active.
  const draftInput = coalescedKeyedDraft<{ connectionId?: string; value: string }>(
      ({ connectionId }) => connectionId ?? '',
      ({ connectionId, value }) => {
        bindings.setDraft(value, connectionId);
      },
    ),
    flushDraft = () => {
      draftInput.flush();
    };
  lifetime.add(flushDraft);
  lifetime.add(
    delegate(root, 'input', COMMANDS_AND_AI_TARGETS.conversationDraftField.selector, (_event, target) => {
      const value = (target as HTMLTextAreaElement).value,
        blank = !value.trim(),
        connectionId = composerConversationId(target);
      // A key that blanks or fills the recorded draft publishes at once, so Send follows the text.
      scheduleDraft(draftInput, { connectionId, value }, bindings.draftIsBlank?.(connectionId) !== blank);
    }),
  );
  lifetime.add(delegate(root, 'focusout', COMMANDS_AND_AI_TARGETS.conversationDraftField.selector, flushDraft));
  // Up/Down on the composer's first/last line browse sent messages like a shell (HS2-AJQKK0).
  lifetime.add(
    delegate(root, 'keydown', COMMANDS_AND_AI_TARGETS.conversationDraftField.selector, (event, target) => {
      const field = target as HTMLTextAreaElement,
        direction = conversationHistoryDirection(event as KeyboardEvent, field);
      if (!direction || field.disabled || field.readOnly) return;
      // A typed draft lands before history replaces it, so it never overwrites the recalled text.
      flushDraft();
      const value = bindings.recallHistory(direction, field.value, composerConversationId(field));
      if (value === undefined) return;
      event.preventDefault();
      field.value = value;
      field.setSelectionRange(value.length, value.length);
    }),
  );
  // Kerf owns Enter-to-send (IME, empty, and auto-repeat guards) for the submitOnEnter MessageComposer.
  lifetime.add(wireMessageComposers(root));
  // The drawer chat's transcript clears its floating composer by the measured height (HS2-W0KJVQ); a
  // transcript following its latest message stays at the end each clearance change moves (HS2-4J9QFX).
  lifetime.add(
    wireEmbeddedComposerClearance(root, {
      onClearanceChange: (conversation) => {
        followConversationEnd(conversation);
      },
    }),
  );
  // The dialog's floating footer clearance is Kerf's, republished on the dialog's style as the pill or
  // stuck banner grows the footer; a following transcript stays at the end it moves (HS2-H307VR).
  lifetime.add(
    wireDialogFooterFollow(root, {
      selector: COMMANDS_AND_AI_TARGETS.aiConversationDialog.selector,
      follow: (dialog) => {
        followConversationEnd(dialog);
      },
    }),
  );
  lifetime.add(
    delegate(root, 'submit', COMMANDS_AND_AI_ACTIONS.sendConversationTurn.selector, (event, target) => {
      event.preventDefault();
      flushDraft();
      // The submitting composer's own conversation: the dialog chat may have left another active.
      bindings.send(composerConversationId(target));
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.stopConversation.selector, () => {
      bindings.stop();
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.selectConversationProvider.selector, (_event, target) => {
      bindings.selectProvider(valueOf(target));
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.continueConversationElsewhere.selector, (_event, target) => {
      const { connectionId, continueTool } = (target as HTMLElement).dataset;
      if (connectionId && continueTool) bindings.continueElsewhere?.(connectionId, continueTool);
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.selectConversationModel.selector, (_event, target) => {
      bindings.selectModel(valueOf(target));
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.selectConversationEffort.selector, (_event, target) => {
      bindings.selectEffort(valueOf(target));
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.selectConversationPermissionMode.selector, (_event, target) => {
      void bindings.selectPermissionMode?.(valueOf(target));
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.openConversationManualModel.selector, () => {
      bindings.openManualModel();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
