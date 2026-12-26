import { batch, effect, type Signal } from 'kerfjs';

import {
  collectMatchingSearchPages,
  filterAdvancedSearchResults,
  matchesHostedWaitingTicket,
  matchesSearchExpression,
  needsLocalSearchEvaluation,
  type SearchMilestoneContext,
  storeSearchText,
  structuredSearchTerms,
  type StructuredTermResolver,
  usesAdvancedSearchExpression,
  usesBooleanSearchExpression,
  usesCreatorSearch,
  usesMilestoneSearchContext,
  usesRepositoryBranchSearch,
} from '../advanced-search';
import {
  Api,
  ApiHttpError,
  type CheckoutTicketPage,
  type CheckoutTicketProjectionQuery,
  type CheckoutTicketQuery,
  type CustomView,
  type TicketRow as WireTicketRow,
} from '../api';
import { DEFAULT_TICKET_CATEGORIES } from '../components/category-presentation';
import {
  effectiveSearch,
  type InlineSearchToken,
  sameInlineSearchState,
  ticketTypeKey,
  tokenQuery,
  WAITING_ON_YOU_SEARCH,
} from '../inline-search';
import { restoreInlineSearchCaret } from '../inline-search-caret';
import type { Project } from '../interactions/types';
import { errorText } from '../json-value';
import { customViewSearch } from '../saved-views';
import {
  createSearchProjection,
  type IssuedSearch,
  issuedSearchCovers,
  searchProjectionSignature,
} from '../search-projection-coalescing';
import { projectTicketGroups, ticketGroupMatchesSearch, ticketGroupSearchNames } from '../ticket-group-state';
import { ticketGroupValue } from '../ticket-groups';
import { createTicketSearchModel, inlineSearchTokens } from '../ticket-search-model';
import {
  ALL_TICKETS_SCOPE,
  canSearchAllTickets,
  customTicketViewKey,
  type TicketScope,
  ticketSearchCountViews,
  ticketSearchScope,
  type TicketView,
  ticketViewQuery,
} from '../ticket-views';
import type { WorkspaceSortPreference } from '../workspace-preferences';

/** Per-view sidebar match counts for the current search-bar query. */
export interface SidebarSearchCounts {
  projectId: string;
  signature: string;
  generation: number;
  values: Partial<Record<string, number>>;
  pending: string[];
}

/** Live application bindings the workspace search reads and writes (HS2-3JGWTV). */
export interface WorkspaceSearchDependencies {
  searchQuery: Signal<string>;
  searchTokens: Signal<InlineSearchToken[]>;
  searchHelpOpen: Signal<boolean>;
  searchMatchKeys: Signal<Set<string> | undefined>;
  sidebarSearchCounts: Signal<SidebarSearchCounts | undefined>;
  selectedView: Signal<TicketView>;
  /** The transient All Tickets search mode; it lasts only while the search bar holds a query (HS2-4J6764). */
  searchAllTickets: Signal<boolean>;
  error: Signal<string>;
  ticketPageQuery: Signal<CheckoutTicketQuery>;
  ticketNextCursor: Signal<string | undefined>;
  tickets: Signal<WireTicketRow[]>;
  ticketRowsByProject: Signal<Record<string, WireTicketRow[]>>;
  project: () => Project | undefined;
  customViewFor: (view: TicketView, projectId?: string) => CustomView | undefined;
  customViewsFor: (projectId?: string) => CustomView[];
  activeWorkspaceSort: () => WorkspaceSortPreference;
  ticketSearchKey: (ticket: Pick<WireTicketRow, 'connection_id' | 'native_id' | 'qualified_id'>) => string;
  mergeTicketLinkRows: (existing: readonly WireTicketRow[], incoming: readonly WireTicketRow[]) => WireTicketRow[];
  refreshProject: (options: { showLoading: boolean }) => Promise<unknown>;
  resetBoardColumnPages: () => void;
  resetProgressiveTicketRendering: () => void;
  scheduleProjectSessionPersistence: () => void;
  /**
   * The Workers view is showing (HS2-N7T4HV): the search bar filters the worker columns' Started
   * tickets across every source, whatever sidebar view or shared view is selected.
   */
  workersSearch?: () => boolean;
}

/**
 * Owns the workspace search: Kerf's token search model, the debounced server search, boolean
 * expression paging, the sidebar per-view match counts, and the partial-source warning.
 * Extracted from the application runtime without behavior changes (HS2-3JGWTV).
 */
export function createWorkspaceSearchController(dependencies: WorkspaceSearchDependencies) {
  const {
    searchQuery,
    searchTokens,
    searchHelpOpen,
    searchMatchKeys,
    sidebarSearchCounts,
    selectedView,
    searchAllTickets,
    error,
    ticketPageQuery,
    ticketNextCursor,
    tickets,
    ticketRowsByProject,
    project,
    customViewFor,
    customViewsFor,
    activeWorkspaceSort,
    ticketSearchKey,
    mergeTicketLinkRows,
    refreshProject,
    resetBoardColumnPages,
    resetProgressiveTicketRendering,
    scheduleProjectSessionPersistence,
    workersSearch = () => false,
  } = dependencies;
  /** Whether the search bar itself holds a query. */
  function searchBarActive() {
    return Boolean(searchQuery.value.trim() || searchTokens.value.length);
  }
  /** Whether the visible rows come from a search: a search-bar query or a selected shared view's query. */
  function workspaceSearchActive() {
    // Workers shows no sidebar view, so only the search bar filters it (HS2-N7T4HV).
    if (workersSearch()) return searchBarActive();
    return searchBarActive() || customViewFor(selectedView.value) !== undefined;
  }
  /** The scope the search covers: All Tickets while that mode is on, else the selected view (HS2-4J6764). */
  function searchScope(view = selectedView.value): TicketScope {
    return ticketSearchScope(view, searchAllTickets.value, searchBarActive());
  }
  /** Whether the floating search toolbar offers All Tickets: a bar search outside Trash and Ticket errors. */
  function allTicketsSearchAvailable() {
    return !workersSearch() && searchBarActive() && canSearchAllTickets(selectedView.value);
  }
  /** Switch the active search into All Tickets (`true`) or back to the view it was started from. */
  function setAllTicketsSearch(allTickets: boolean) {
    if (!allTicketsSearchAvailable() || searchAllTickets.value === allTickets) return;
    searchAllTickets.value = allTickets;
    resetProgressiveTicketRendering();
    searchMatchKeys.value = undefined;
    void refreshTicketSearch();
  }
  /** The search that selects the visible rows: the bar query, scoped by the selected shared view's query. */
  function selectedViewSearch(view = selectedView.value) {
    const bar = effectiveSearch(searchQuery.value, searchTokens.value),
      definition = searchScope(view) === ALL_TICKETS_SCOPE ? undefined : customViewFor(view);
    return definition ? combinedCustomViewSearch(definition, bar) : bar;
  }

  let searchTimer: number | undefined,
    searchGeneration = 0,
    issuedSearch: IssuedSearch | undefined,
    searchPartialWarning = '',
    searchReplacedError = '';
  function updateSearchPartialWarning(message: string) {
    if (message) {
      if (error.value && error.value !== searchPartialWarning) searchReplacedError = error.value;
      searchPartialWarning = message;
      error.value = message;
    } else if (error.value === searchPartialWarning) {
      error.value = searchReplacedError;
      searchPartialWarning = '';
      searchReplacedError = '';
    } else {
      searchPartialWarning = '';
      searchReplacedError = '';
    }
  }
  // Kerf's managed SearchFieldModel owns the workspace search text, its chips, and the in-place tag
  // completion (HS2-5JXBQY); `searchQuery`/`searchTokens` are projections of its state for the rest
  // of the app, and every change schedules the debounced ticket search.
  const workspaceSearchModel = createTicketSearchModel({
    tags: () => availableSearchTags(),
    groups: () => availableSearchGroups(),
    types: () => availableSearchTypes(),
    milestones: () => availableSearchMilestones(),
    onClear: () => {
      searchHelpOpen.value = false;
    },
  });
  // Plain typing, including the first character, reaches the projections at a typing pause, then
  // searches at once; chips and clearing publish immediately (HS2-X72PD6, HS2-XQ3FZW).
  const searchProjection = createSearchProjection(
    () => ({ query: searchQuery.peek(), tokens: searchTokens.peek() }),
    ({ query, tokens }, coalesced) => {
      const committed = tokens.length > searchTokens.peek().length,
        hadWorkspaceQuery = searchBarActive() && !workersSearch();
      batch(() => {
        searchQuery.value = query;
        searchTokens.value = [...tokens];
        if (committed) searchHelpOpen.value = false;
      });
      // HS2-BK1A5F: whitespace that leaves the search unchanged keeps the results already asked for.
      if (issuedSearchCovers(issuedSearch, { query, tokens }, searchGeneration, searchTimer !== undefined)) return;
      scheduleTicketSearch(coalesced ? 0 : undefined, hadWorkspaceQuery);
    },
  );
  let searchEditorRevision = workspaceSearchModel.editorRevision.peek();
  effect(() => {
    const state = workspaceSearchModel.state.value,
      tokens = inlineSearchTokens(state),
      // A programmatic replacement (a restored session or saved view) is not typing.
      revision = workspaceSearchModel.editorRevision.value,
      replaced = revision !== searchEditorRevision;
    searchEditorRevision = revision;
    if (sameInlineSearchState(searchQuery.value, searchTokens.value, state.query, tokens)) {
      searchProjection.cancel();
      return;
    }
    searchProjection.update({ query: state.query, tokens }, { immediate: replaced });
    // Typing still waiting for its pause holds off a search armed by an earlier edit, as each
    // keystroke used to by rescheduling it.
    if (searchProjection.pending() && searchTimer !== undefined) {
      window.clearTimeout(searchTimer);
      searchTimer = undefined;
    }
  });
  /** The caret position a workspace chip occupies, for focus restoration around Kerf's chip actions. */
  function workspaceSearchTokenOffset(raw: string) {
    return workspaceSearchModel.state.value.tokens.find((token) => token.value === raw)?.offset;
  }
  type EffectiveTicketSearch = ReturnType<typeof effectiveSearch>;
  const isLoneWaitingSearch = (search: EffectiveTicketSearch) =>
    search.text.trim().toLowerCase() === WAITING_ON_YOU_SEARCH;
  const searchSignature = () => searchProjectionSignature({ query: searchQuery.value, tokens: searchTokens.value });
  const searchScopeQuery = (view: TicketScope) => (customTicketViewKey(view) ? {} : ticketViewQuery(view));
  function sortedTicketQuery(query: CheckoutTicketQuery): CheckoutTicketQuery {
    const active = activeWorkspaceSort();
    return { ...query, sort: active.sort, direction: active.sortDirection };
  }
  /**
   * HS2-SV5CM3: the checkout's milestones and project time zone, read for a search that names a
   * milestone or a due date and kept for `milestone:` completion. An older host without the listing
   * leaves titles unmatched and due dates in UTC, as the server would.
   */
  let searchMilestones: { projectId: string; context: SearchMilestoneContext } | undefined,
    searchMilestonesLoading: string | undefined;
  async function loadSearchMilestones(client: Api, current: Project) {
    try {
      const listing = await client.milestoneSearchListing(current.id);
      searchMilestones = {
        projectId: current.id,
        context: { milestones: listing.milestones, timeZone: listing.time_zone },
      };
    } catch {
      searchMilestones = { projectId: current.id, context: { milestones: [], timeZone: 'UTC' } };
    }
    return searchMilestones.context;
  }
  const milestoneContext = () =>
    searchMilestones && searchMilestones.projectId === project()?.id ? searchMilestones.context : undefined;
  const readsMilestones = (effective: EffectiveTicketSearch) =>
    usesMilestoneSearchContext(effective.text) || effective.tokens.some((token) => token.kind === 'milestone');
  function matchedSearchRows(
    rows: WireTicketRow[],
    effective: EffectiveTicketSearch,
    resolve?: StructuredTermResolver,
  ) {
    // HS2-VGPV7R: a search the index evaluated whole returns only matches; compact rows lack
    // the details and notes the local text evaluator would need.
    const context = milestoneContext(),
      advanced = needsLocalSearchEvaluation(effective.text),
      boolean = usesBooleanSearchExpression(effective.text),
      matched = advanced ? filterAdvancedSearchResults(rows, effective.text, resolve, context) : rows,
      tags = effective.tokens
        .filter((token): token is Extract<InlineSearchToken, { kind: 'tag' }> => token.kind === 'tag')
        .map((token) => token.value.toLowerCase());
    if (boolean) return matched;
    // HS2-44W3TP: group filters also apply locally, so a provider that ignores them cannot widen the result.
    const group = [...effective.tokens].reverse().find((token) => token.kind === 'group')?.value,
      grouped = effective.tokens.some((token) => token.kind === 'has' && token.value === 'group'),
      type = [...effective.tokens].reverse().find((token) => token.kind === 'type')?.value,
      // HS2-QZQQAD: the index reads one `priority=`; every priority chip must hold.
      priorities = effective.tokens.flatMap((token) => (token.kind === 'priority' ? [token.value] : [])),
      milestone = [...effective.tokens].reverse().find((token) => token.kind === 'milestone')?.raw,
      withMilestone = effective.tokens.some((token) => token.kind === 'has' && token.value === 'milestone');
    return matched.filter((ticket) => {
      const name = ticketGroupValue(ticket);
      return (
        (type === undefined || ticketTypeKey(ticket.category ?? '') === type) &&
        priorities.every((priority) => (ticket.priority ?? 'default') === priority) &&
        (milestone === undefined || matchesSearchExpression(ticket, milestone, Date.now(), undefined, context)) &&
        (!withMilestone || Boolean(ticket.milestone)) &&
        tags.every((tag) => ticket.tags.some((value) => value.toLowerCase() === tag)) &&
        (group === undefined || ticketGroupMatchesSearch(name, group)) &&
        (!grouped || name !== undefined)
      );
    });
  }
  async function prepareStructuredMembership(
    client: Api,
    current: Project,
    effective: EffectiveTicketSearch,
    view: TicketScope,
    active: () => boolean,
  ): Promise<StructuredTermResolver | undefined> {
    // The lone positive search already restricts its candidate read to the hosted Git stores.
    if (isLoneWaitingSearch(effective)) return matchesHostedWaitingTicket;
    const boolean = usesBooleanSearchExpression(effective.text);
    const terms = structuredSearchTerms(effective.text).filter((term) => boolean || term.kind === 'is');
    if (!terms.length) return undefined;
    const memberships = new Map<string, Set<string>>();
    for (const term of terms) {
      const needsHostedWaiting = term.kind === 'is',
        scope = searchScopeQuery(view),
        members = new Set<string>(),
        seen = new Set<string>(),
        query: CheckoutTicketProjectionQuery = {
          ...scope,
          ...(needsHostedWaiting
            ? {
                source: 'git',
                status: scope.status ?? 'started',
                needs_review: true,
                fields: 'slug,connection_id,native_id,qualified_id,id,status,feedback_needed',
              }
            : { ...tokenQuery([term]), fields: 'slug,connection_id,native_id,qualified_id,id' }),
        };
      let cursor: string | undefined;
      do {
        if (!active()) return undefined;
        const page = await client.checkoutTicketRowsPage(current.id, 500, cursor, query);
        if (page.source_errors?.length)
          throw new Error(`Structured search unavailable: ${page.source_errors.join(' · ')}`);
        for (const row of page.items) {
          const { connection_id, native_id, qualified_id } = row;
          if (!connection_id || !native_id || !qualified_id)
            throw new Error('Structured search returned a row without a qualified ticket identity.');
          if (!needsHostedWaiting || matchesHostedWaitingTicket(row))
            members.add(ticketSearchKey({ connection_id, native_id, qualified_id }));
        }
        cursor = page.next_cursor;
        if (cursor) {
          if (seen.has(cursor)) throw new Error('Structured search pagination returned a repeated cursor.');
          seen.add(cursor);
        }
      } while (cursor);
      memberships.set(term.raw, members);
    }
    return (row, term) => memberships.get(term.raw)?.has(ticketSearchKey(row)) ?? false;
  }
  /**
   * Read one search page; when the host refuses the Boolean `expr` (a term only the client can
   * evaluate, HS2-27QCGC), read it again without `expr` and report the query that answered.
   */
  async function searchPage(
    client: Api,
    checkout: string,
    pageSize: number,
    cursor: string | undefined,
    query: CheckoutTicketQuery,
  ): Promise<{ page: CheckoutTicketPage; query: CheckoutTicketQuery }> {
    try {
      const page = await client.checkoutTicketPage(checkout, pageSize, cursor, query);
      if (query.expr && usesRepositoryBranchSearch(query.expr) && page.expression_applied !== true)
        throw new Error('Branch filters require a Hot Sheet server that can read the checkout’s Git branches.');
      return { page, query };
    } catch (reason) {
      if (
        !query.expr ||
        usesRepositoryBranchSearch(query.expr) ||
        !(reason instanceof ApiHttpError) ||
        reason.code !== 'search_expression_unsupported'
      )
        throw reason;
      const local: CheckoutTicketQuery = { ...query, expr: undefined };
      return { page: await client.checkoutTicketPage(checkout, pageSize, cursor, local), query: local };
    }
  }
  function searchRequest(effective: EffectiveTicketSearch, view: TicketScope, workers = false): CheckoutTicketQuery {
    // HS2-VGPV7R: without Boolean operators the terms are one conjunction, so every token,
    // including each store-evaluable `is:` state, narrows the server query. A Boolean
    // expression leaves all candidates for the local evaluator.
    const branch = usesRepositoryBranchSearch(effective.text),
      creator = usesCreatorSearch(effective.text),
      advanced = branch || usesAdvancedSearchExpression(effective.text),
      storeText = storeSearchText(effective.text),
      serverTokens = branch || usesBooleanSearchExpression(effective.text) ? [] : effective.tokens,
      tokenFilters = tokenQuery(serverTokens),
      scope = searchScopeQuery(view);
    // HS2-27QCGC: a Boolean expression goes to the server whole; the page reports whether
    // every source evaluated it, and the local walk remains the fallback.
    const boolean = usesBooleanSearchExpression(effective.text);
    return sortedTicketQuery({
      ...scope,
      // HS2-F3WJ5Z: a creator term has no structured filter, so it also sends the whole `expr`.
      ...(boolean || branch || creator ? { expr: effective.text.trim() } : {}),
      text: branch ? undefined : (storeText ?? (advanced ? '' : effective.text)),
      ...tokenFilters,
      ...(isLoneWaitingSearch(effective) ? { source: 'git', status: scope.status ?? 'started' } : {}),
      // Worker columns show only Started tickets, so the Workers search reads only those (HS2-N7T4HV).
      ...(workers && !tokenFilters.status ? { status: 'started' } : {}),
    });
  }
  function activeSidebarSearchCount(state: SidebarSearchCounts) {
    const active = sidebarSearchCounts.value;
    return (
      active?.projectId === state.projectId &&
      active.signature === state.signature &&
      active.generation === state.generation
    );
  }
  function updateSidebarSearchCount(state: SidebarSearchCounts, view: TicketView, count?: number) {
    const active = sidebarSearchCounts.value;
    if (!activeSidebarSearchCount(state) || !active) return;
    const values =
      count === undefined
        ? Object.fromEntries(Object.entries(active.values).filter(([id]) => id !== view))
        : { ...active.values, [view]: count };
    sidebarSearchCounts.value = {
      ...active,
      values,
      pending: active.pending.filter((id) => id !== view),
    };
  }
  async function countSearchView(
    client: Api,
    current: Project,
    view: TicketView,
    effective: EffectiveTicketSearch,
    state: SidebarSearchCounts,
    first?: {
      rows: WireTicketRow[];
      cursor?: string;
      query: CheckoutTicketQuery;
      sourceErrors?: string[];
      applied?: boolean;
    },
  ) {
    let query = first?.query ?? searchRequest(effective, view),
      resolve: StructuredTermResolver | undefined,
      resolved = false;
    const active = () => activeSidebarSearchCount(state),
      sourceErrors = new Set(first?.sourceErrors ?? []);
    // HS2-27QCGC: a page the server filtered by the whole expression counts every row; a page
    // read without `expr` (an older host, or a refused client-only term) is matched locally,
    // with structured memberships read once.
    const counted = async (items: WireTicketRow[], applied: boolean | undefined) => {
      if (applied === true) return items.length;
      if (!resolved) {
        resolve = await prepareStructuredMembership(client, current, effective, view, active);
        resolved = true;
      }
      if (resolve && sourceErrors.size)
        throw new Error(`Structured search unavailable: ${[...sourceErrors].join(' · ')}`);
      return matchedSearchRows(items, effective, resolve).length;
    };
    let count = first ? await counted(first.rows, first.applied) : 0,
      cursor = first?.cursor;
    if (!active()) return;
    do {
      if (!first || cursor) {
        const read = await searchPage(client, current.id, 500, cursor, query);
        query = read.query;
        read.page.source_errors?.forEach((message) => sourceErrors.add(message));
        count += await counted(read.page.items, read.page.expression_applied);
        cursor = read.page.next_cursor;
      } else cursor = undefined;
      first = undefined;
    } while (cursor && activeSidebarSearchCount(state));
    updateSidebarSearchCount(state, view, sourceErrors.size ? undefined : count);
    if (sourceErrors.size && activeSidebarSearchCount(state)) updateSearchPartialWarning([...sourceErrors].join(' · '));
  }
  function combinedCustomViewSearch(view: CustomView, effective: EffectiveTicketSearch) {
    return customViewSearch(view, effective.text, effective.tokens);
  }
  async function refreshSidebarSearchCounts(
    current: Project,
    selected: TicketScope,
    effective: EffectiveTicketSearch,
    state: SidebarSearchCounts,
    first: {
      rows: WireTicketRow[];
      cursor?: string;
      query: CheckoutTicketQuery;
      sourceErrors?: string[];
      applied?: boolean;
    },
    refreshEveryView: boolean,
  ) {
    const client = new Api(current.apiPath);
    // An All Tickets page spans every view, so it seeds no single view's count; each is counted below.
    if (selected !== ALL_TICKETS_SCOPE) {
      const selectedDefinition = customViewFor(selected, current.id),
        selectedSearch = selectedDefinition ? combinedCustomViewSearch(selectedDefinition, effective) : effective;
      try {
        await countSearchView(client, current, selected, selectedSearch, state, first);
      } catch (reason) {
        updateSidebarSearchCount(state, selected);
        if (activeSidebarSearchCount(state)) updateSearchPartialWarning(errorText(reason));
      }
    }
    if (!refreshEveryView || !activeSidebarSearchCount(state)) return;
    const views = ticketSearchCountViews(
      customViewsFor(current.id).map((view) => view.id),
      selected,
    );
    await Promise.all(
      views
        .filter((view) => view !== selected)
        .map(async (view) => {
          const definition = customViewFor(view, current.id),
            viewSearch = definition ? combinedCustomViewSearch(definition, effective) : effective;
          try {
            await countSearchView(client, current, view, viewSearch, state);
          } catch (reason) {
            updateSidebarSearchCount(state, view);
            if (activeSidebarSearchCount(state)) updateSearchPartialWarning(errorText(reason));
          }
        }),
    );
  }
  async function refreshTicketSearch() {
    resetBoardColumnPages();
    const current = project(),
      view = selectedView.value,
      // HS2-N7T4HV: the Workers search covers every collection and ignores a selected shared view.
      workers = workersSearch(),
      scope = workers ? ALL_TICKETS_SCOPE : searchScope(view),
      barEffective = effectiveSearch(searchQuery.value, searchTokens.value),
      effective = workers ? barEffective : selectedViewSearch(view),
      // Its Started-only page cannot stand in for the sidebar's per-view counts.
      countSidebar = !workers && Boolean(barEffective.text || barEffective.tokens.length),
      signature = searchSignature(),
      generation = ++searchGeneration;
    issuedSearch = { signature, generation };
    if (searchTimer !== undefined) {
      window.clearTimeout(searchTimer);
      searchTimer = undefined;
    }
    if (!current || (!effective.text && !effective.tokens.length)) {
      updateSearchPartialWarning('');
      // The search cursor belongs to the search query; drop both together until the base refresh pairs a
      // fresh cursor with its own query (HS2-38MPMC).
      ticketPageQuery.value = {};
      ticketNextCursor.value = undefined;
      searchMatchKeys.value = undefined;
      sidebarSearchCounts.value = undefined;
      if (current) void refreshProject({ showLoading: false });
      return;
    }
    const countViews = ticketSearchCountViews(
        customViewsFor(current.id).map((item) => item.id),
        scope,
      ),
      previous = sidebarSearchCounts.value,
      countsComplete =
        previous?.projectId === current.id &&
        previous.signature === signature &&
        previous.pending.length === 0 &&
        countViews.every((id) => Object.prototype.hasOwnProperty.call(previous.values, id)),
      countState: SidebarSearchCounts = {
        projectId: current.id,
        signature,
        generation,
        values: countsComplete ? { ...previous.values } : {},
        pending: countsComplete ? (scope === ALL_TICKETS_SCOPE ? [] : [view]) : countViews,
      };
    sidebarSearchCounts.value = countSidebar ? countState : undefined;
    try {
      const client = new Api(current.apiPath);
      if (readsMilestones(effective) || readsMilestones(barEffective)) await loadSearchMilestones(client, current);
      const { page, query } = await searchPage(
          client,
          current.id,
          200,
          undefined,
          searchRequest(effective, scope, workers),
        ),
        boolean = usesBooleanSearchExpression(effective.text),
        // HS2-27QCGC: a page every source filtered by the expression needs no local walk.
        serverEvaluated = page.expression_applied === true,
        // A worker ticket past the first page must still match, so Workers reads every Started page.
        collectAll = workers || (!serverEvaluated && (boolean || needsLocalSearchEvaluation(effective.text))),
        active = () =>
          generation === searchGeneration &&
          project()?.id === current.id &&
          selectedView.value === view &&
          workersSearch() === workers &&
          (workers || searchScope() === scope) &&
          searchSignature() === signature,
        sourceErrors = new Set(page.source_errors ?? []);
      const resolve = serverEvaluated
        ? undefined
        : await prepareStructuredMembership(client, current, effective, scope, active);
      if (!active()) return;
      if (resolve && sourceErrors.size)
        throw new Error(`Structured search unavailable: ${[...sourceErrors].join(' · ')}`);
      const allMatches = collectAll
        ? await collectMatchingSearchPages(
            page,
            async (cursor) => {
              const next = await client.checkoutTicketPage(current.id, 500, cursor, query);
              next.source_errors?.forEach((message) => sourceErrors.add(message));
              if (resolve && sourceErrors.size)
                throw new Error(`Structured search unavailable: ${[...sourceErrors].join(' · ')}`);
              return next;
            },
            // A server-evaluated page is already the match set, as on the single-page path.
            (row) => serverEvaluated || matchedSearchRows([row], effective, resolve).length === 1,
            active,
          )
        : undefined;
      if (collectAll && !allMatches) return;
      const rows = collectAll ? allMatches! : page.items,
        matched = collectAll || serverEvaluated ? rows : matchedSearchRows(rows, effective, resolve);
      if (!active()) return;
      ticketPageQuery.value = query;
      ticketNextCursor.value = collectAll ? undefined : page.next_cursor;
      tickets.value = mergeTicketLinkRows(tickets.value, rows);
      ticketRowsByProject.value = { ...ticketRowsByProject.value, [current.id]: tickets.value };
      searchMatchKeys.value = new Set(matched.map(ticketSearchKey));
      updateSearchPartialWarning([...sourceErrors].join(' · '));
      // Sidebar counts report the search-bar query per view, so a shared view alone shows ordinary counts.
      if (countSidebar)
        void refreshSidebarSearchCounts(
          current,
          scope,
          barEffective,
          countState,
          {
            rows,
            cursor: collectAll ? undefined : page.next_cursor,
            query,
            sourceErrors: [...sourceErrors],
            applied: serverEvaluated,
          },
          !countsComplete,
        );
    } catch (reason) {
      if (generation === searchGeneration) {
        searchMatchKeys.value = new Set();
        sidebarSearchCounts.value = undefined;
        error.value = errorText(reason);
      }
    }
  }
  // Every TicketSearchField derives its own `tag:` suggestions from this sorted, canonical-case
  // tag list; it is recomputed only when the ticket collection changes (HS2-N5G6JS).
  let availableSearchTagsSource: WireTicketRow[] | undefined,
    availableSearchTagsValue: string[] = [];
  function availableSearchTags() {
    if (availableSearchTagsSource !== tickets.value) {
      availableSearchTagsSource = tickets.value;
      availableSearchTagsValue = [...new Set(tickets.value.flatMap((ticket) => ticket.tags))].sort((a, b) =>
        a.localeCompare(b),
      );
    }
    return availableSearchTagsValue;
  }
  /** Group display names for `group:` completion, recomputed with the tickets and registry (HS2-44W3TP, HS2-9KZSD4). */
  let availableSearchGroupsSource: WireTicketRow[] | undefined,
    availableSearchGroupsRegistry: unknown,
    availableSearchGroupsValue: string[] = [];
  function availableSearchGroups() {
    if (availableSearchGroupsSource !== tickets.value || availableSearchGroupsRegistry !== projectTicketGroups.value) {
      availableSearchGroupsSource = tickets.value;
      availableSearchGroupsRegistry = projectTicketGroups.value;
      availableSearchGroupsValue = ticketGroupSearchNames(tickets.value);
    }
    return availableSearchGroupsValue;
  }
  /** `type:` completion: the built-in categories plus any custom category on a loaded ticket (HS2-Q5RDD1). */
  function availableSearchTypes() {
    const types = new Set(DEFAULT_TICKET_CATEGORIES.map((category) => category.value));
    for (const ticket of tickets.value) if (ticket.category) types.add(ticketTypeKey(ticket.category));
    return [...types].sort();
  }
  /**
   * `milestone:` completion: the checkout's named milestone titles (HS2-SV5CM3). The first `milestone:`
   * keystroke starts the listing read; the titles complete from the next keystroke on.
   */
  function availableSearchMilestones() {
    const current = project();
    if (!current) return [];
    const context = milestoneContext();
    if (!context && searchMilestonesLoading !== current.id) {
      searchMilestonesLoading = current.id;
      void loadSearchMilestones(new Api(current.apiPath), current).finally(() => {
        searchMilestonesLoading = undefined;
      });
    }
    return [
      ...new Set((context?.milestones ?? []).filter((milestone) => milestone.named).map((each) => each.title)),
    ].sort((a, b) => a.localeCompare(b));
  }
  function focusWorkspaceSearch(offset?: number) {
    restoreInlineSearchCaret(document, '[data-search-field-editor="workspace-search"]', offset);
  }
  /** Publish typed search text still waiting for a typing pause, before reading the projections. */
  function flushWorkspaceSearch() {
    searchProjection.flush();
  }
  function scheduleTicketSearch(delay = 150, restoreBase = false) {
    resetProgressiveTicketRendering();
    scheduleProjectSessionPersistence();
    searchGeneration += 1;
    sidebarSearchCounts.value = undefined;
    // All Tickets lasts only while the search does (HS2-4J6764).
    if (!searchBarActive() && searchAllTickets.peek()) searchAllTickets.value = false;
    if (searchTimer !== undefined) window.clearTimeout(searchTimer);
    if (!workspaceSearchActive()) {
      searchTimer = undefined;
      // The base page may have finished while searching and skipped publication (HS2-0QEXGN).
      if (restoreBase) void refreshTicketSearch();
      else searchMatchKeys.value = undefined;
      return;
    }
    searchMatchKeys.value = undefined;
    searchTimer = window.setTimeout(() => {
      searchTimer = undefined;
      void refreshTicketSearch();
    }, delay);
  }
  return {
    searchBarActive,
    workspaceSearchActive,
    searchScope,
    allTicketsSearchAvailable,
    setAllTicketsSearch,
    selectedViewSearch,
    workspaceSearchModel,
    workspaceSearchTokenOffset,
    searchSignature,
    sortedTicketQuery,
    refreshTicketSearch,
    availableSearchTags,
    availableSearchGroups,
    focusWorkspaceSearch,
    scheduleTicketSearch,
    flushWorkspaceSearch,
  };
}
