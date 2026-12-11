const transcriptSelector = '[data-conversation-transcript-key]';
const messageSelector = '[data-action="pick-conversation-message"][data-message-id]';
const activityDisclosureSelector = 'button[data-action="toggle-conversation-activity"]';
const focusSelector = `${messageSelector}, ${activityDisclosureSelector}`;

function rowFocusKey(element: HTMLElement): string | undefined {
  if (element.matches(messageSelector)) return `message:${element.dataset.messageId}`;
  if (element.matches(activityDisclosureSelector)) {
    const groupId = element.closest<HTMLElement>('[data-activity-group]')?.dataset.activityGroup;
    if (groupId) return `activity:${groupId}`;
  }
  return undefined;
}

interface FollowedRow {
  element: HTMLElement;
  transcriptKey: string;
  rowKey: string;
}

export interface ConversationRowFocusContinuity {
  wire(root: HTMLElement): () => void;
  sync(): void;
}

/** HS2-P5FKWX: restore the focus a replaced transcript row displaced during a render. */
export function createConversationRowFocusContinuity(document: Document): ConversationRowFocusContinuity {
  let root: HTMLElement | undefined;
  let followed: FollowedRow | undefined;

  return {
    wire(container) {
      root = container;
      const remember = (event: FocusEvent) => {
        const { target } = event;
        if (target === document.body) return;
        followed = undefined;
        if (!(target instanceof HTMLElement) || !container.contains(target)) return;
        const transcriptKey = target.closest<HTMLElement>(transcriptSelector)?.dataset.conversationTranscriptKey;
        const rowKey = rowFocusKey(target);
        if (transcriptKey && rowKey) followed = { element: target, transcriptKey, rowKey };
      };
      const stopFollowing = (event: PointerEvent) => {
        const { target } = event;
        if (!(target instanceof Node) || !followed?.element.contains(target)) followed = undefined;
      };
      document.addEventListener('focusin', remember, true);
      document.addEventListener('pointerdown', stopFollowing, true);
      return () => {
        document.removeEventListener('focusin', remember, true);
        document.removeEventListener('pointerdown', stopFollowing, true);
        followed = undefined;
        root = undefined;
      };
    },
    sync() {
      if (!root || !followed || followed.element.isConnected) return;
      if (document.activeElement && document.activeElement !== document.body) {
        followed = undefined;
        return;
      }

      const { transcriptKey, rowKey } = followed;
      followed = undefined;
      for (const transcript of root.querySelectorAll<HTMLElement>(transcriptSelector)) {
        if (transcript.dataset.conversationTranscriptKey !== transcriptKey) continue;
        if (transcript.closest('[hidden], [aria-hidden="true"], dialog:not([open])')) continue;
        const replacement = [...transcript.querySelectorAll<HTMLElement>(focusSelector)].find(
          (element) => rowFocusKey(element) === rowKey,
        );
        if (!replacement) continue;
        replacement.focus({ preventScroll: true });
        if (document.activeElement === replacement) return;
      }
    },
  };
}
