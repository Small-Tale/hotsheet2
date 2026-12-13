import { readSearchField } from '@kerfjs/ui/search-field';
import type { SearchFieldModel } from '@kerfjs/ui/search-field-model';
import { wireSearchFields } from '@kerfjs/ui/wire-search-fields';
import { attr, batch, delegate, delegateCapture, type Signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { type TicketRow as WireTicketRow } from '../api';
import {
  chooseNewTicketDestination,
  type NewTicketDestination,
  type NewTicketDestinationState,
  toggleNewTicketDestination,
} from '../components/new-ticket-destination';
import { ticketPriorityValue } from '../components/priority-presentation';
import { STRANDED_ATTACHMENTS_MESSAGE } from '../components/quick-ticket-composer';
import { wireQuickTicketComposer } from '../components/quick-ticket-composer-interactions';
import { wireSearchScopeToolbar } from '../components/search-scope-toolbar';
import { ticketRowKey, wireTicketRowUpNextToggle } from '../components/ticket-collection-interactions';
import {
  type WorkspaceSort,
  type WorkspaceSortDirection,
  type WorkspaceViewMode,
} from '../components/workspace-header';
import { wireWorkspaceHeaderActions } from '../components/workspace-header-interactions';
import { type MenuTrigger, menuTriggerAnchor } from '../context-menu-position';
import { draftFiles } from '../draft-file-recovery';
import { type InlineSearchToken } from '../inline-search';
import { restoreInlineSearchCaret } from '../inline-search-caret';
import { SEARCH_AND_COMPOSER_ACTIONS } from '../interaction-attrs/search-and-composer';
import { NEEDS_YOU_SEARCH } from '../project-live-summary';
import { isWhitespaceOnlySearch, keepSearchOpenForShadowTarget } from '../search-collapse';
import { pastePlainSearchText } from '../search-paste';
import { TERMINAL_SEARCH_FIELD_ID } from '../terminal-search';
import { type BulkTicketAction } from '../ticket-bulk-operations';
import { saveLastTicketCategory } from '../ticket-category-preference';
import { type TicketHistory } from '../ticket-operations';
import { replaceTicketSearch } from '../ticket-search-model';
import type { StoredPendingAttachment } from '../workspace-session';
import { insertSearchSyntax, wireTicketSearchFields } from './ticket-search-field';
import { type PendingEvidence, type Project } from './types';

/** Live application bindings used by this handler group. */
export interface SearchAndComposerInteractionsDependencies {
  readonly searchOpen: Signal<boolean>;
  readonly guidanceSearchOpen: Signal<boolean>;
  /** The terminal drawer's collapsible search (HS2-TWZSZF); its searching is wired with the terminals. */
  readonly terminalSearchOpen: Signal<boolean>;
  readonly terminalSearchModel: SearchFieldModel;
  readonly guidanceRecommendationsOpen: Signal<boolean>;
  readonly guidanceUpdatesOpen: Signal<boolean>;
  readonly checkGuidanceUpdates: (force?: boolean) => Promise<void>;
  readonly guidanceSearchModel: SearchFieldModel;
  readonly guidanceSearchActive: () => boolean;
  /** Kerf-managed ticket search models, keyed by their TicketSearchField ids (HS2-5JXBQY). */
  readonly workspaceSearchModel: SearchFieldModel;
  readonly savedViewSearchModel: SearchFieldModel;
  /** A chip's caret position in each model, for focus restoration around Kerf's chip actions. */
  readonly workspaceSearchTokenOffset: (raw: string) => number | undefined;
  readonly savedViewSearchTokenOffset: (raw: string) => number | undefined;
  readonly focusSavedViewQuery: (offset?: number) => void;
  readonly searchHelpOpen: Signal<boolean>;
  readonly savedViewHelpOpen: Signal<boolean>;
  readonly focusWorkspaceSearch: (offset?: number) => void;
  /** Publish workspace search text still waiting for its typing pause, which then searches at once (HS2-XQ3FZW). */
  readonly flushWorkspaceSearch: () => void;
  readonly searchQuery: Signal<string>;
  readonly searchTokens: Signal<InlineSearchToken[]>;
  readonly scheduleTicketSearch: () => void;
  /** Switch the active search into All Tickets and back (HS2-4J6764). */
  readonly setAllTicketsSearch: (allTickets: boolean) => void;
  readonly refreshProject: (options?: { showLoading?: boolean }) => Promise<unknown>;
  readonly sort: { value: WorkspaceSort };
  readonly sortDirection: { value: WorkspaceSortDirection };
  readonly resetProgressiveTicketRendering: () => void;
  readonly persistWorkspacePreferences: () => void;
  readonly selectedRows: () => WireTicketRow[];
  readonly executeBulkTicketAction: (action: BulkTicketAction, targetSlugs?: string[]) => Promise<boolean>;
  readonly ticketContextMenu: Signal<
    { x: number; y: number; trigger?: MenuTrigger; ticketKey: string; hideUpNext?: boolean; group?: string } | undefined
  >;
  readonly viewMode: Signal<WorkspaceViewMode>;
  readonly openTicketComposer: (trigger?: HTMLElement) => void;
  readonly composerSubmitting: Signal<boolean>;
  readonly composerExpanded: Signal<boolean>;
  /** An accepted close request is running the composer's exit motion (HS2-CR912H). */
  readonly composerClosing: Signal<boolean>;
  readonly resetTicketComposer: (clearStored?: boolean) => void;
  /** Minimize the open composer into the Minimized control (HS2-3JR0ZH). */
  readonly minimizeTicketComposer: () => void;
  readonly composerTitle: Signal<string>;
  readonly scheduleProjectSessionPersistence: () => void;
  readonly composerDetails: Signal<string>;
  readonly composerCategory: Signal<string>;
  readonly composerUpNext: Signal<boolean>;
  readonly composerPriority: Signal<string>;
  readonly composerMilestone: Signal<string>;
  readonly composerBacklog: Signal<boolean>;
  readonly composerLastDestination: Signal<NewTicketDestination>;
  readonly composerDestinationOptionsOpen: Signal<boolean>;
  readonly composerSource: Signal<string | undefined>;
  readonly addNewTicketFiles: (files: FileList | File[]) => Promise<void>;
  readonly draftScope: (kind: 'composer' | 'not-working', projectId?: string) => string;
  readonly composerAttachments: Signal<PendingEvidence[]>;
  readonly composerUnrestoredAttachments: Signal<StoredPendingAttachment[]>;
  readonly composerAttachmentMessage: Signal<string>;
  readonly composerAttachmentError: Signal<boolean>;
  /** A ticket drag in progress; `wholeGroup` marks a dragged board group (HS2-4AYKJK). */
  draggedTickets: { keys: string[]; source: Project; wholeGroup?: boolean } | undefined;
  readonly submitNewTicket: () => Promise<void>;
  readonly tickets: Signal<WireTicketRow[]>;
  readonly history: (projectId?: string) => TicketHistory;
}

/** Register this group only when the application wiring owner invokes it. */
export function wireSearchAndComposerInteractions(dependencies: SearchAndComposerInteractionsDependencies) {
  const lifetime = createScope();
  const {
    searchOpen,
    guidanceSearchOpen,
    guidanceSearchModel,
    terminalSearchOpen,
    terminalSearchModel,
    guidanceSearchActive,
    workspaceSearchModel,
    savedViewSearchModel,
    workspaceSearchTokenOffset,
    savedViewSearchTokenOffset,
    focusSavedViewQuery,
    searchHelpOpen,
    savedViewHelpOpen,
    focusWorkspaceSearch,
    flushWorkspaceSearch,
    searchQuery,
    searchTokens,
    scheduleTicketSearch,
    setAllTicketsSearch,
    refreshProject,
    sort,
    sortDirection,
    resetProgressiveTicketRendering,
    persistWorkspacePreferences,
    selectedRows,
    executeBulkTicketAction,
    ticketContextMenu,
    viewMode,
    openTicketComposer,
    composerSubmitting,
    composerExpanded,
    composerClosing,
    resetTicketComposer,
    minimizeTicketComposer,
    composerTitle,
    scheduleProjectSessionPersistence,
    composerDetails,
    composerCategory,
    composerUpNext,
    composerPriority,
    composerMilestone,
    composerBacklog,
    composerLastDestination,
    composerDestinationOptionsOpen,
    composerSource,
    addNewTicketFiles,
    draftScope,
    composerAttachments,
    composerUnrestoredAttachments,
    composerAttachmentMessage,
    composerAttachmentError,
    submitNewTicket,
    tickets,
    history,
  } = dependencies;
  // One registration serves every TicketSearchField (workspace header, workspace-grid rail,
  // saved-view dialog); each callback routes by the owning field id (HS2-N5G6JS). It is wired
  // before Kerf's so the focus handlers read a chip's position before Kerf removes or expands it.
  const modelFor = (id: string) =>
      id === 'workspace-search'
        ? workspaceSearchModel
        : id === 'saved-view-query'
          ? savedViewSearchModel
          : id === 'guidance-search'
            ? guidanceSearchModel
            : undefined,
    focusField = (id: string, offset?: number) => {
      if (id === 'workspace-search') focusWorkspaceSearch(offset);
      else if (id === 'saved-view-query') focusSavedViewQuery(offset);
      else if (id === 'guidance-search')
        restoreInlineSearchCaret(document, '[data-search-field-editor="guidance-search"]', offset);
    },
    tokenOffset = (id: string, raw: string) =>
      id === 'workspace-search'
        ? workspaceSearchTokenOffset(raw)
        : id === 'saved-view-query'
          ? savedViewSearchTokenOffset(raw)
          : id === 'guidance-search'
            ? guidanceSearchModel.state.value.tokens.find((token) => token.value === raw)?.offset
            : undefined;
  lifetime.add(
    wireTicketSearchFields(document.body, {
      applyDate: (id, _prefix, value) => {
        modelFor(id)?.commit(value);
        focusField(id);
      },
      insertSyntax: (id, token) => {
        const model = modelFor(id);
        if (!model) return;
        insertSearchSyntax(model, token);
        if (id === 'workspace-search') searchHelpOpen.value = false;
        else if (id === 'saved-view-query') savedViewHelpOpen.value = false;
        requestAnimationFrame(() => {
          focusField(id);
        });
      },
      toggleHelp: (id) => {
        if (id === 'workspace-search') searchHelpOpen.value = !searchHelpOpen.value;
        else if (id === 'saved-view-query') savedViewHelpOpen.value = !savedViewHelpOpen.value;
      },
      clear: (id) => {
        if (id === 'workspace-search') searchHelpOpen.value = false;
        else if (id === 'saved-view-query') savedViewHelpOpen.value = false;
      },
      // Kerf removes or expands the chip in its own handler and re-renders the editor afterwards; the
      // caret goes back once that frame has painted the rebuilt editor.
      removeToken: (id, raw) => {
        const offset = tokenOffset(id, raw);
        requestAnimationFrame(() => {
          focusField(id, offset);
        });
      },
      editToken: (id, raw) => {
        const offset = tokenOffset(id, raw);
        requestAnimationFrame(() => {
          focusField(id, offset === undefined ? undefined : offset + raw.length);
        });
      },
    }),
  );
  // Every search field pastes plain text that Undo can reverse. Registered before Kerf's own
  // capture paste handler, which then skips the default-prevented event (HS2-PQWZRG, KF-TBH48Z).
  lifetime.add(
    delegateCapture(document.body, 'paste', '[data-search-field-editor]', (event, target) => {
      pastePlainSearchText(event as ClipboardEvent, target as HTMLElement);
    }),
  );
  // Kerf owns the token-search editor chrome, collapsible reveal/focus/Escape/empty-blur, Enter
  // submit, and, through the registered models, parsing, chips, suggestions, chip edit/removal,
  // and clear (HS2-5JXBQY). Hot Sheet adopts its persisted workspace signal and retains the
  // caller-owned date/help surfaces.
  // An empty search blurred by a pointer press collapses only after that press's click, so the
  // collapsing row never shifts the control the user pressed (Kerf KF-64W0RN, HS2-YVBGW3).
  const tokenSearchFields = wireSearchFields(document.body, {
    models: {
      'workspace-search': workspaceSearchModel,
      'saved-view-query': savedViewSearchModel,
      'guidance-search': guidanceSearchModel,
      [TERMINAL_SEARCH_FIELD_ID]: terminalSearchModel,
    },
    collapsible: {
      signals: {
        'workspace-search': searchOpen,
        'guidance-search': guidanceSearchOpen,
        [TERMINAL_SEARCH_FIELD_ID]: terminalSearchOpen,
      },
      keepOpenOn: keepSearchOpenForShadowTarget,
    },
    // Enter commits a trailing filter through the model; the rebuilt editor gets its caret back at the end.
    // Enter also ends the workspace search's typing pause, so its results are fetched at once (HS2-XQ3FZW).
    onSubmit: ({ id }) => {
      if (id === 'workspace-search') flushWorkspaceSearch();
      focusField(id);
    },
  });
  lifetime.add(tokenSearchFields);
  const workspaceSearchEditor = attr('data-search-field-editor', 'workspace-search');
  // Kerf's empty-blur check counts whitespace as content. For the workspace's collapsible
  // field, whitespace has no search meaning, so close it once focus really leaves. Defer a
  // pointer blur until after click, just as Kerf does for a completely empty field.
  let pointerDown = false;
  let pendingWhitespaceBlur: (() => void) | undefined;
  let pointerReleaseTimer: ReturnType<typeof setTimeout> | undefined;
  const flushWhitespaceBlur = () => {
    if (pointerReleaseTimer !== undefined) clearTimeout(pointerReleaseTimer);
    pointerReleaseTimer = undefined;
    pointerDown = false;
    pendingWhitespaceBlur?.();
    pendingWhitespaceBlur = undefined;
  };
  const onPointerDown = () => {
    pointerDown = true;
  };
  const onPointerUp = () => {
    pointerReleaseTimer = setTimeout(flushWhitespaceBlur, 0);
  };
  document.addEventListener('pointerdown', onPointerDown, true);
  document.addEventListener('pointerup', onPointerUp, true);
  document.addEventListener('pointercancel', flushWhitespaceBlur, true);
  lifetime.add(() => {
    document.removeEventListener('pointerdown', onPointerDown, true);
    document.removeEventListener('pointerup', onPointerUp, true);
    document.removeEventListener('pointercancel', flushWhitespaceBlur, true);
    if (pointerReleaseTimer !== undefined) clearTimeout(pointerReleaseTimer);
  });
  lifetime.add(
    delegate(document.body, 'focusout', workspaceSearchEditor.selector, (event, target) => {
      const editor = target as HTMLElement;
      const field = editor.closest<HTMLElement>('[data-component="search-field"]');
      if (!field || field.dataset.collapsible !== 'true') return;
      const value = readSearchField(editor);
      if (!isWhitespaceOnlySearch(value)) return;
      const next = (event as FocusEvent).relatedTarget;
      if (next instanceof Element && (field.contains(next) || next.closest('[data-search-field-keep-open]'))) return;
      const collapse = () => {
        const current = document.querySelector<HTMLElement>(workspaceSearchEditor.selector);
        if (
          !current ||
          field.contains(document.activeElement) ||
          document.activeElement?.closest('[data-search-field-keep-open]')
        )
          return;
        const currentValue = readSearchField(current);
        if (isWhitespaceOnlySearch(currentValue)) {
          workspaceSearchModel.replace({ query: '', tokens: [] });
          searchOpen.value = false;
        }
      };
      if (pointerDown) pendingWhitespaceBlur = collapse;
      else queueMicrotask(collapse);
    }),
  );
  const applyWorkspaceSort = (next: { sort: WorkspaceSort; direction: WorkspaceSortDirection }) => {
    resetProgressiveTicketRendering();
    sort.value = next.sort;
    sortDirection.value = next.direction;
    persistWorkspacePreferences();
    // Workers orders the loaded worker groups in place; there is nothing to refetch (HS2-YCYXQ3).
    if (viewMode.value === 'workers') return;
    if (searchQuery.value.trim() || searchTokens.value.length) scheduleTicketSearch();
    else void refreshProject({ showLoading: false });
  };
  lifetime.add(
    wireWorkspaceHeaderActions(document.body, {
      currentSort: () => ({ sort: sort.value, direction: sortDirection.value }),
      sort: applyWorkspaceSort,
      toggleSelectedUpNext: () => {
        const selected = selectedRows();
        if (selected.length > 0)
          void executeBulkTicketAction(
            { kind: 'up-next', value: !selected.every((ticket) => ticket.up_next) },
            selected.map((ticket) => ticket.qualified_id),
          );
      },
      openSelectedTicketActions: (anchor) => {
        const selected = selectedRows();
        if (selected.length === 0) return;
        // The menu anchors to the button, trailing edges aligned, below it when it fits (HS2-52JZA3).
        ticketContextMenu.value = {
          ...menuTriggerAnchor(anchor),
          ticketKey: selected[0].qualified_id,
          hideUpNext: true,
        };
      },
      openSearch: () => {
        tokenSearchFields.open(guidanceSearchActive() ? 'guidance-search' : 'workspace-search');
      },
      openGuidanceRecommendations: () => {
        if (guidanceSearchActive()) dependencies.guidanceRecommendationsOpen.value = true;
      },
      openGuidanceUpdates: () => {
        if (guidanceSearchActive()) {
          dependencies.guidanceUpdatesOpen.value = true;
          void dependencies.checkGuidanceUpdates(true);
        }
      },
      setViewMode: (mode) => {
        resetProgressiveTicketRendering();
        viewMode.value = mode;
        if (mode !== 'settings') {
          dependencies.guidanceRecommendationsOpen.value = false;
          dependencies.guidanceUpdatesOpen.value = false;
        }
        persistWorkspacePreferences();
        if (mode === 'list' || mode === 'board') void refreshProject({ showLoading: false });
      },
    }),
  );
  lifetime.add(wireSearchScopeToolbar(document.body, { setAllTickets: setAllTicketsSearch }));
  // HS2-15TCAN: the Live section's Needs-you chip lists exactly the tickets it counts, in every view.
  lifetime.add(
    delegate(document.body, 'click', SEARCH_AND_COMPOSER_ACTIONS.showNeedsYouTickets.selector, () => {
      replaceTicketSearch(workspaceSearchModel, NEEDS_YOU_SEARCH);
      searchOpen.value = true;
      setAllTicketsSearch(true);
      scheduleTicketSearch();
    }),
  );
  const resetComposerAttachmentMessage = () => {
    composerAttachmentMessage.value = '';
    composerAttachmentError.value = false;
  };
  const applyComposerDestination = ({ upNext, backlog, last }: NewTicketDestinationState) => {
    composerUpNext.value = upNext;
    composerBacklog.value = backlog;
    composerLastDestination.value = last;
    scheduleProjectSessionPersistence();
  };
  lifetime.add(
    wireQuickTicketComposer(document.body, {
      expand: openTicketComposer,
      expanded: () => composerExpanded.value,
      canHide: () => !composerSubmitting.value,
      closeRequested: () => {
        batch(() => {
          composerClosing.value = true;
          composerExpanded.value = false;
        });
        scheduleProjectSessionPersistence();
      },
      closing: () => composerClosing.value,
      closed: () => {
        composerClosing.value = false;
      },
      dismissed: resetTicketComposer,
      minimize: minimizeTicketComposer,
      setTitle: (title) => {
        composerTitle.value = title;
        scheduleProjectSessionPersistence();
      },
      setDetails: (details) => {
        composerDetails.value = details;
        scheduleProjectSessionPersistence();
      },
      setCategory: (category) => {
        composerCategory.value = category;
        saveLastTicketCategory(localStorage, composerCategory.value);
        scheduleProjectSessionPersistence();
      },
      setSource: (source) => {
        // In-memory only: the pick lasts while the composer is open; creating remembers it (HS2-NZMJBJ).
        composerSource.value = source;
        // A blocked-submit explanation is about the previous source; the new one shows its own state.
        if (composerAttachmentMessage.value === STRANDED_ATTACHMENTS_MESSAGE) resetComposerAttachmentMessage();
      },
      // Up Next tickets start as Not Started, so the two placements are exclusive (HS2-V72HCC); one
      // destination control toggles and chooses between them (HS2-SMH0K5).
      setDestinationOptionsOpen: (open) => {
        composerDestinationOptionsOpen.value = open;
      },
      toggleDestination: () => {
        applyComposerDestination(
          toggleNewTicketDestination({
            upNext: composerUpNext.value,
            backlog: composerBacklog.value,
            last: composerLastDestination.value,
          }),
        );
      },
      setPriority: (priority) => {
        composerPriority.value = ticketPriorityValue(priority);
        scheduleProjectSessionPersistence();
      },
      setMilestone: (milestone) => {
        composerMilestone.value = milestone;
        scheduleProjectSessionPersistence();
      },
      chooseDestination: (destination) => {
        applyComposerDestination(chooseNewTicketDestination(destination));
      },
      addFiles: (files) => {
        void addNewTicketFiles(files);
      },
      removeAttachment: (id) => {
        if (id) void draftFiles.remove(draftScope('composer'), [id]).catch(() => undefined);
        composerAttachments.value = composerAttachments.value.filter((item) => item.id !== id);
        composerUnrestoredAttachments.value = composerUnrestoredAttachments.value.filter((item) => item.id !== id);
        resetComposerAttachmentMessage();
        scheduleProjectSessionPersistence();
      },
      clearAttachments: () => {
        // Drops every file staged for a source that cannot take attachments (HS2-8HHHK3).
        const ids = [...composerAttachments.value, ...composerUnrestoredAttachments.value].map((item) => item.id);
        if (ids.length) void draftFiles.remove(draftScope('composer'), ids).catch(() => undefined);
        composerAttachments.value = [];
        composerUnrestoredAttachments.value = [];
        resetComposerAttachmentMessage();
        scheduleProjectSessionPersistence();
      },
      draggingTickets: () => Boolean(dependencies.draggedTickets),
      submit: () => {
        void submitNewTicket();
      },
    }),
  );
  lifetime.add(
    wireTicketRowUpNextToggle(document.body, (row) => {
      // The star's row names its ticket by key, so a sibling source's same slug is never toggled (HS2-0SB96H).
      const key = ticketRowKey(row),
        ticket = tickets.value.find((item) => item.qualified_id === key);
      if (ticket) void history().execute(ticket.qualified_id, { up_next: !ticket.up_next });
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
