import './ticket-search-field.css';
import '@kerfjs/ui/search-field.css';

import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { SearchField } from '@kerfjs/ui/search-field';
import { createSearchFieldModel, type SearchFieldModel } from '@kerfjs/ui/search-field-model';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { action } from 'kerfjs/actions';
import { CircleHelp } from 'lucide';

import { TicketSearchSurfaceState } from './ticket-search-surface-state';

/**
 * Delegated action specs every TicketSearchField renders (markup spreads `.attrs`; handlers
 * register `.selector`; Kerf's SearchField takes the `.value` names). Each action element sits inside
 * the field's `.ticket-search-field` group, so a handler resolves the owning field through
 * `ticketSearchFieldId` instead of a per-consumer action name (HS2-N5G6JS). Chip edit, chip
 * removal, and clear are Kerf's managed model actions (HS2-5JXBQY); the app's handlers for
 * those names only restore focus and close its own helper surfaces.
 */
export const TICKET_SEARCH_ACTIONS = {
  editToken: action('edit-ticket-search-token'),
  removeToken: action('remove-ticket-search-token'),
  clear: action('clear-ticket-search'),
  toggleHelp: action('toggle-ticket-search-help'),
  applyDate: action('apply-ticket-search-date'),
  /** A syntax-help example chip: add its token to the field's search (HS2-FR1Y70). */
  insertSyntax: action('insert-ticket-search-syntax'),
} as const;

// Kerf keeps a collapsible field visually open while its model has content. A disabled
// field shows an empty display model so it can close without clearing the real query.
const disabledCollapsedModel = createSearchFieldModel();

export interface TicketSearchFieldProps {
  /** Kerf token-search editor id; also the identity delegated handlers receive. */
  id: string;
  label: string;
  /**
   * The Kerf-managed search model (`createTicketSearchModel`): it owns the query text, the
   * committed chips, the `tag:` suggestions, and the edit/remove/clear actions; register it under
   * the same id in `wireSearchFields({ models })`.
   */
  model: SearchFieldModel;
  placeholder?: string;
  disabled?: boolean;
  autofocus?: boolean;
  /** Render as Kerf's managed collapsible toolbar field; `expanded` then reports the open state. */
  collapsible?: boolean;
  expanded?: boolean;
  /** Whether the syntax help popover is open. */
  helpOpen?: boolean;
  /** Offer the syntax help button and popover (default true). */
  help?: boolean;
  clearLabel?: string;
  /**
   * How the toolbar group sizes itself in its Toolbar zone (HS2-8FS5BJ), each a Kerf
   * ToolbarControlGroup policy (HS2-DAMHD1). `inline` (default) keeps Kerf's own collapsed and
   * expanded widths and hides its collapsed icon in tiny toolbars. `grow` is the generic toolbar policy (`sizing="grow"`): the expanded field grows
   * into its row's free room from Kerf's 19rem basis floor and takes the whole row on a compact
   * toolbar, and its collapsed icon leaves the tiniest toolbars (`visibility="hide-collapsed-tiny"`).
   * `row` is the narrow-rail policy (`sizing="fill"`, `placement="end"`): the collapsed icon
   * sits at its stacked row's trailing edge and the expanded field takes a full row
   * of its own, entering from the row above.
   */
  layout?: TicketSearchFieldLayout;
}

/** The toolbar sizing policies a TicketSearchField offers (see `TicketSearchFieldProps.layout`). */
export type TicketSearchFieldLayout = 'inline' | 'grow' | 'row';

/** The owning field id for an element rendered inside a TicketSearchField. */
export function ticketSearchFieldId(target: Element): string | undefined {
  return (
    target.closest<HTMLElement>('[data-ticket-search-for]')?.dataset.ticketSearchFor ??
    target.closest<HTMLElement>('.ticket-search-field')?.querySelector<HTMLElement>('[data-search-field-id]')?.dataset
      .searchFieldId
  );
}

/**
 * The syntax-help disclosure as Kerf's compact trailing action (KF-R056AJ, HS2-P1689S): Kerf sizes,
 * shapes, and states it like the clear button; `data-search-field-keep-open` keeps the field's
 * surfaces open while it is pressed.
 */
export function ticketSearchHelpTrailing(help: boolean, open: boolean) {
  return help
    ? {
        trailingAction: {
          icon: <LucideIcon icon={CircleHelp} name="circle-help" />,
          label: 'Search Syntax Help',
          action: TICKET_SEARCH_ACTIONS.toggleHelp.value,
          expanded: open,
          haspopup: 'dialog' as const,
          attributes: { 'data-search-field-keep-open': '' },
        },
      }
    : {};
}

/**
 * The ticket search query editor: Kerf's grouped SearchField driven by a managed
 * `SearchFieldModel` (grammar, chips, in-place tag completion), plus Hot Sheet's lifecycle date
 * helper and syntax help. Every ticket-search surface (workspace header, workspace-grid rail,
 * saved-view dialog) composes this one component so the helpers cannot drift apart or be
 * forgotten (HS2-N5G6JS, HS2-5JXBQY). A consumer chooses how the group sizes in its toolbar through
 * `layout`, never by styling the `ticket-search-field` root from its own stylesheet (HS2-8FS5BJ).
 */
export function TicketSearchField({
  id,
  label,
  model,
  placeholder = 'Search tickets',
  disabled = false,
  autofocus = false,
  collapsible = false,
  expanded = false,
  helpOpen = false,
  help = true,
  clearLabel = 'Clear search',
  layout = 'inline',
}: TicketSearchFieldProps) {
  const open = collapsible ? expanded && !disabled : true,
    // Inferred, not annotated: `Omit` over Kerf's union props (beta.64 `trailing` XOR `trailingAction`)
    // would collapse the branches.
    field = {
      presentation: 'toolbar-group' as const,
      id,
      label,
      model: disabled && collapsible ? disabledCollapsedModel : model,
      placeholder,
      disabled,
      autofocus,
      editAction: TICKET_SEARCH_ACTIONS.editToken.value,
      removeAction: TICKET_SEARCH_ACTIONS.removeToken.value,
      clearAction: TICKET_SEARCH_ACTIONS.clear.value,
      clearLabel,
      ...ticketSearchHelpTrailing(help, helpOpen),
      // The field's token colors are set on this app-owned hook, shared with TicketSearchFormField
      // (HS2-8FS5BJ, HS2-RXHZVR), never by reaching into Kerf's `.kui-search-field`.
      className: 'ticket-search-field__query',
      fill: layout === 'row',
    },
    content = (
      <>
        {collapsible ? <SearchField {...field} collapsible expanded={open} /> : <SearchField {...field} />}
        <TicketSearchSurfaceState id={id} model={model} open={open} helpOpen={help && helpOpen} />
      </>
    );
  // Each layout is a Kerf ToolbarControlGroup policy (HS2-DAMHD1). `grow` (Kerf `sizing="grow"`,
  // HS2-AEK8GK) grows the open field from Kerf's 19rem basis floor, which holds in a content-sized
  // trailing zone since KF-K4VBTS, and drops the collapsed icon from the tiniest toolbars
  // (`visibility="hide-collapsed-tiny"`). `row` fills a wrapping row (with Kerf's stacked-row
  // entrance) and sits at its row's trailing edge while collapsed.
  if (layout === 'grow')
    return (
      <ToolbarControlGroup
        className="ticket-search-field"
        expanded={open}
        expandedOverflow="visible"
        single
        content="search"
        focusRing="halo"
        sizing="grow"
        visibility="hide-collapsed-tiny"
      >
        {content}
      </ToolbarControlGroup>
    );
  if (layout === 'row')
    return (
      <ToolbarControlGroup
        className="ticket-search-field"
        expanded={open}
        expandedOverflow="visible"
        single
        content="search"
        focusRing="halo"
        sizing="fill"
        placement="end"
      >
        {content}
      </ToolbarControlGroup>
    );
  return (
    <ToolbarControlGroup
      className="ticket-search-field"
      expanded={open}
      expandedOverflow="visible"
      single
      content="search"
      focusRing="halo"
      visibility="hide-collapsed-tiny"
    >
      {content}
    </ToolbarControlGroup>
  );
}
