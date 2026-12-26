import { readFileSync } from 'node:fs';

import { effect } from 'kerfjs';
import { describe, expect, it } from 'vitest';

import { SEARCH_LIFECYCLE_ALIASES, SEARCH_LIFECYCLES } from '../inline-search';
import { createTicketSearchModel, replaceTicketSearch } from '../ticket-search-model';
import { TicketSearchDateHelper } from './ticket-search-date-helper';
import { TICKET_SEARCH_ACTIONS, TicketSearchField } from './ticket-search-field';
import { TicketSearchFormField } from './ticket-search-form-field';
import { TicketSearchHelp } from './ticket-search-help';

const tags = ['client', 'Docs', 'needs design', 'server'];

/** A Kerf-managed model: `committed` goes through the app parser, `typing` stays trailing editor text. */
function model(committed = '', typing = '') {
  const result = createTicketSearchModel({ tags: () => tags });
  if (committed) replaceTicketSearch(result, committed);
  if (typing) result.edit({ query: `${result.state.value.query}${typing}`, tokens: result.state.value.tokens });
  return result;
}

describe('TicketSearchField (HS2-N5G6JS, HS2-5JXBQY)', () => {
  it("composes Kerf's grouped token field with generic, id-resolved actions over the managed model", () => {
    const markup = String(
      TicketSearchField({ id: 'demo-search', label: 'Search tickets', model: model('is:open', 'parser') }),
    );
    expect(markup).toContain('class="kui-toolbar-control-group ticket-search-field"');
    expect(markup).toMatch(/ticket-search-field"[^>]*data-expanded="true"/);
    expect(markup).toContain('data-content="search"');
    // The token colors sit on the app-owned hook Kerf renders on its field root (HS2-8FS5BJ).
    expect(markup).toContain('class="kui-search-field ticket-search-field__query"');
    expect(markup).toContain('data-component="search-field" data-search-field-id="demo-search"');
    expect(markup).toContain('role="searchbox" aria-label="Search tickets"');
    expect(markup).toContain('data-token-value="is:open"');
    expect(markup).toContain('>parser</span>');
    expect(markup).toContain(`data-action="${TICKET_SEARCH_ACTIONS.editToken.value}"`);
    expect(markup).toContain(`data-action="${TICKET_SEARCH_ACTIONS.removeToken.value}"`);
    expect(markup).toContain(`data-action="${TICKET_SEARCH_ACTIONS.clear.value}"`);
    expect(markup).toContain('aria-label="Clear search"');
    // The help toggle is Kerf's compact trailing action (KF-R056AJ, HS2-P1689S), not app-styled markup.
    const helpButton = new RegExp(`<button[^>]*data-action="${TICKET_SEARCH_ACTIONS.toggleHelp.value}"[^>]*>`).exec(
      markup,
    )?.[0];
    expect(helpButton).toBeDefined();
    expect(helpButton).toContain('aria-label="Search Syntax Help"');
    expect(helpButton).toContain('aria-expanded="false"');
    expect(helpButton).toContain('aria-haspopup="dialog"');
    expect(helpButton).toContain('data-search-field-keep-open');
    expect(markup).not.toContain('ticket-search-field__help-button');
    expect(markup).toContain('data-lucide="circle-help"');
    expect(markup).toContain('data-collapsible="false" data-expanded="true"');
    expect(markup).not.toContain('kui-search-field__suggestions');
    expect(markup).not.toContain('aria-label="Date and time helper"');
    expect(markup).not.toContain('aria-label="Search syntax"');
    expect(markup).not.toContain('workspace-search');
  });

  it("renders Kerf's in-flow tag suggestions from the project tags and the trailing tag: text", () => {
    const suggest = (committed: string, typing: string) =>
      [
        ...String(TicketSearchField({ id: 'f', label: 'Search', model: model(committed, typing) })).matchAll(
          /data-search-field-suggestion="([^"]+)"/g,
        ),
      ].map((match) => match[1]);
    // Case-insensitive prefix, committed chips excluded, quoted values for spaces.
    // Attribute values arrive HTML-escaped from the string renderer.
    expect(suggest('tag:client', 'parser tag:')).toEqual(['tag:Docs', 'tag:&quot;needs design&quot;', 'tag:server']);
    expect(suggest('tag:client', 'tag:D')).toEqual(['tag:Docs']);
    expect(suggest('tag:client', 'tag:"nee')).toEqual(['tag:&quot;needs design&quot;']);
    expect(suggest('tag:client', 'tag:cl')).toEqual([]);
    expect(suggest('', 'tag:cl')).toEqual(['tag:client']);
    expect(suggest('tag:client', 'tag:client parser')).toEqual([]);
    expect(suggest('', '')).toEqual([]);
    const markup = String(TicketSearchField({ id: 'f', label: 'Search', model: model('', 'tag:n') }));
    expect(markup).toContain('class="kui-search-field__suggestions" data-search-field-keep-open');
    expect(markup).toContain(
      '<button type="button" class="kui-search-field__suggestion" data-search-field-suggestion="tag:&quot;needs design&quot;">tag:&quot;needs design&quot;</button>',
    );
  });

  it('does not re-run the host render while plain text is typed (HS2-X72PD6)', () => {
    const search = model();
    let renders = 0,
      markup = '';
    const dispose = effect(() => {
      renders += 1;
      markup = String(TicketSearchField({ id: 'f', label: 'Search', model: search }));
    });
    const type = (query: string) => {
      search.edit({ query, tokens: search.state.peek().tokens });
    };
    type('u');
    const afterFirst = renders;
    for (const query of ['up', 'upd', 'updated', 'updated-after']) type(query);
    expect(renders).toBe(afterFirst);
    expect(markup).toContain('data-surfaces-open="true"');
    // Committing a chip is structural and still re-renders.
    replaceTicketSearch(search, 'is:open ');
    expect(renders).toBeGreaterThan(afterFirst);
    dispose();
  });

  it('offers the date helper for a trailing lifecycle filter and the syntax help on request', () => {
    // The field renders only the surface state; the wiring opens Kerf anchored surfaces from it (HS2-8TE69P).
    const field = String(TicketSearchField({ id: 'f', label: 'Search', model: model('', 'updated-after:') }));
    expect(field).toContain(
      '<span hidden data-ticket-search-surface-state data-ticket-search-for="f" data-surfaces-open="true" data-date-prefix="updated-after" data-help-open="false">',
    );
    expect(field).not.toContain('aria-label="Date and time helper"');
    const date = String(TicketSearchDateHelper({ id: 'f', prefix: 'updated-after' }));
    expect(date).toContain('role="group" aria-label="Date and time helper" data-ticket-search-for="f"');
    expect(date).toContain(
      '<label class="ticket-search-field__date-field"><span>Date</span><input name="ticket-search-date" type="date"></label>',
    );
    expect(date).toContain('class="kui-button"');
    expect(date).toContain(
      '<label class="ticket-search-field__date-field"><span>Time (Optional)</span><input name="ticket-search-time" type="time"></label>',
    );
    expect(date).not.toContain('<wa-input');
    expect(date).toContain(`data-action="${TICKET_SEARCH_ACTIONS.applyDate.value}"`);
    expect(date).toContain('data-date-prefix="updated-after"');
    const open = String(TicketSearchField({ id: 'f', label: 'Search', model: model(), helpOpen: true }));
    expect(open).toContain('aria-expanded="true"');
    expect(open).toContain('data-date-prefix="" data-help-open="true"');
    const help = String(TicketSearchHelp({ id: 'f' }));
    expect(help).toContain(
      'class="ticket-search-surfaces ticket-search-field__help" data-ticket-search-for="f" data-search-field-keep-open',
    );
    expect(help).toContain('<strong>Tags</strong>');
    expect(help).toContain('<strong>Content</strong>');
    expect(help).toContain('<strong>Workflow</strong>');
    expect(help).toContain('<strong>Dates</strong>');
    // Every example is an activatable Kerf action Chip carrying its token (HS2-FR1Y70).
    expect(help).toMatch(
      new RegExp(
        `<button[^>]*data-action="${TICKET_SEARCH_ACTIONS.insertSyntax.value}"[^>]*data-item-id="is:duplicate"`,
      ),
    );
    expect(help).toContain('aria-label="Add is:duplicate to the search"');
    expect(help).toContain('data-item-id="is:needs-review"');
    expect(help).toContain('data-item-id="is:waiting-on-you"');
    expect(help).toContain('data-item-id="is:blocked"');
    // HS2-2GCMY1: help lists every supported is: value except spelling aliases.
    for (const value of SEARCH_LIFECYCLES)
      expect(help.includes(`data-item-id="is:${value}"`), value).toBe(!SEARCH_LIFECYCLE_ALIASES.has(value));
    expect(help.match(/data-item-id="/g)).toHaveLength(42); // HS2-Q5RDD1 added two Types chips; HS2-SV5CM3 four Milestones chips; HS2-6E0H3X one Git Branches chip; HS2-F3WJ5Z three Creators chips; HS2-QZQQAD three Priorities chips
    expect(help).toContain('data-item-id="created-by:ux-review"');
    expect(help).toContain('data-item-id="priority:default"');
    expect(help).toContain('data-item-id="type:bug"');
    expect(help).toContain('data-item-id="(client OR server) AND NOT is:archived"');
    expect(help).toContain('<strong>Combine filters</strong>');
    expect(help).toContain('updated-after:2026-09-01T11:05');
    expect(help).toContain('local, relative, and ISO 8601 dates work');
    const noHelp = String(TicketSearchField({ id: 'f', label: 'Search', model: model(), helpOpen: true, help: false }));
    expect(noHelp).not.toContain('Search syntax');
    expect(noHelp).toContain('data-help-open="false"');
  });

  it('collapses every helper surface with a closed collapsible field and reopens them with it', () => {
    // Kerf keeps a populated collapsible field open, so the closed state is the empty one.
    const props = { id: 'f', label: 'Search', helpOpen: true, collapsible: true } as const;
    const closed = String(TicketSearchField({ ...props, model: model(), expanded: false }));
    expect(closed).toMatch(/class="kui-toolbar-control-group ticket-search-field"[^>]*data-expanded="false"/);
    expect(closed).toContain('data-collapsible="true" data-expanded="false"');
    expect(closed).toContain('data-action="expand-search-field"');
    expect(closed).not.toContain('kui-search-field__suggestions');
    expect(closed).not.toContain('data-help-open="true"');
    const open = String(TicketSearchField({ ...props, model: model('', 'tag:s'), expanded: true }));
    expect(open).toMatch(/class="kui-toolbar-control-group ticket-search-field"[^>]*data-expanded="true"/);
    expect(open).toContain('data-collapsible="true" data-expanded="true"');
    expect(open).toContain('data-search-field-suggestion="tag:server"');
    expect(open).toContain('data-help-open="true"');
    const reclosed = String(TicketSearchField({ ...props, model: model(), expanded: false }));
    expect(reclosed).toBe(closed);
    // The group's expansion follows the app signal even while the populated field stays open; Kerf's
    // suggestions belong to the field itself, the app's help surface to the group's open state.
    const populatedClosed = String(TicketSearchField({ ...props, model: model('', 'tag:s'), expanded: false }));
    expect(populatedClosed).toMatch(/class="kui-toolbar-control-group ticket-search-field"[^>]*data-expanded="false"/);
    expect(populatedClosed).not.toContain('data-help-open="true"');
  });

  it('passes disabled, autofocus, placeholder, and clear label through with literal root classes', () => {
    const markup = String(
      TicketSearchField({
        id: 'saved-view-query',
        label: 'Search query',
        model: model('', 'parser'),
        placeholder: 'Find tickets',
        disabled: true,
        autofocus: true,
        clearLabel: 'Clear search query',
      }),
    );
    // Only a literal class is classifiable by the Kerf analyzer; consumers pick a `layout`, never a class.
    expect(markup).toContain('class="kui-toolbar-control-group ticket-search-field"');
    expect(markup).toContain('data-search-field-id="saved-view-query" data-disabled="true"');
    expect(markup).toContain('data-placeholder="Find tickets"');
    expect(markup).toContain('aria-label="Clear search query"');
  });

  it('sizes itself in its toolbar through Kerf group props chosen by the layout prop (HS2-8FS5BJ, HS2-DAMHD1)', () => {
    const props = { id: 'f', label: 'Search', model: model(), collapsible: true } as const;
    const group = (markup: string): (string | undefined)[] =>
      /<div class="(kui-toolbar-control-group [^"]*)"([^>]*)>/.exec(markup) ?? [];
    const attrs = (markup: string, ...names: string[]) =>
      Object.fromEntries(
        names.map((name) => [name, new RegExp(` ${name}="([^"]*)"`).exec(group(markup)[2] ?? '')?.[1]]),
      );
    const render = (layout: 'inline' | 'grow' | 'row', expanded: boolean) =>
      String(TicketSearchField({ ...props, layout, expanded }));
    // Transition matrix: every layout closed -> open -> closed again renders Kerf's sizing, visibility,
    // and placement attributes plus the expanded state, and reclosing restores the first render exactly.
    for (const layout of ['inline', 'grow', 'row'] as const) {
      const closed = render(layout, false),
        open = render(layout, true);
      expect(attrs(closed, 'data-expanded')['data-expanded']).toBe('false');
      expect(attrs(open, 'data-expanded')['data-expanded']).toBe('true');
      expect(render(layout, false)).toBe(closed);
    }
    const kerf = (layout: 'inline' | 'grow' | 'row', expanded: boolean) =>
      attrs(render(layout, expanded), 'data-sizing', 'data-visibility', 'data-placement', 'data-expanded-overflow');
    expect(kerf('inline', true)).toEqual(kerf('inline', false));
    expect(kerf('inline', false)).toEqual(expect.objectContaining({ 'data-visibility': 'hide-collapsed-tiny' }));
    expect(kerf('grow', false)).toEqual(
      expect.objectContaining({ 'data-sizing': 'grow', 'data-visibility': 'hide-collapsed-tiny' }),
    );
    expect(kerf('grow', true)).toEqual(kerf('grow', false));
    expect(kerf('row', false)).toEqual(expect.objectContaining({ 'data-sizing': 'fill', 'data-placement': 'end' }));
    expect(kerf('row', true)).toEqual(kerf('row', false));
    // `row` hands the full-row width to Kerf's `fill` on the field too; the other layouts never fill.
    expect(render('row', true)).toContain('data-fill="true"');
    expect(render('grow', true)).toContain('data-fill="false"');
    for (const layout of ['inline', 'grow', 'row'] as const)
      for (const expanded of [false, true])
        expect(group(render(layout, expanded))[1]).toBe('kui-toolbar-control-group ticket-search-field');
    for (const layout of ['inline', 'grow', 'row'] as const)
      for (const expanded of [false, true]) expect(kerf(layout, expanded)['data-expanded-overflow']).toBe('visible');

    const css = readFileSync(new URL('./ticket-search-field.css', import.meta.url), 'utf8');
    expect(css).not.toContain('.ticket-search-field--grow-inline');
    expect(css).not.toContain('min-width: 19rem');
    expect(css).not.toContain('--kui-search-field-expanded-width');
    expect(css).not.toContain('ticket-search-field--row');
    expect(css).not.toContain(':not(.ticket-search-field--open)');
    expect(css).not.toContain('@keyframes');
  });

  it('collapses a disabled collapsible field even when its caller supplies expanded (HS2-6ZK9KF)', () => {
    const searchModel = model('is:open', 'Started');
    const markup = String(
      TicketSearchField({
        id: 'search',
        label: 'Search',
        model: searchModel,
        collapsible: true,
        expanded: true,
        disabled: true,
      }),
    );
    expect(markup).toMatch(/class="kui-toolbar-control-group ticket-search-field"[^>]*data-expanded="false"/);
    expect(markup).toContain('data-collapsible="true" data-expanded="false"');
    expect(markup).not.toContain('>Started</span>');
    expect(searchModel.state.value.query).toContain('Started');
  });

  it("gives the form field the grouped field's chip-color hook on its rendered root (HS2-RXHZVR)", () => {
    const markup = String(TicketSearchFormField({ id: 'form-search', label: 'View query', model: model('is:open') }));
    // Kerf renders `className` on the form-field root (KF-5G8WJ0), the same hook the grouped field uses.
    expect(markup).toContain(
      '<div class="kui-search-field__field ticket-search-field__query" data-search-field-form-field="form-search"',
    );
    expect(markup).toContain('data-token-value="is:open"');
    const grouped = String(TicketSearchField({ id: 'grouped', label: 'Search', model: model('is:open') }));
    expect(grouped).toContain('class="kui-search-field ticket-search-field__query"');
  });

  it('owns the token colors and helper popover styles that every consumer shares', () => {
    const css = readFileSync(new URL('./ticket-search-field.css', import.meta.url), 'utf8');
    expect(css).not.toContain('.ticket-search-field {');
    expect(css).not.toContain(".ticket-search-field[data-content='search']");
    // The chip tint is set on the app's own className hook, never on Kerf's `.kui-search-field`, and
    // the tokens that equal Kerf's defaults are not restated (HS2-8FS5BJ). Kerf's use-site token
    // fallbacks let the bare hook apply, so it needs no grouped-root qualifier and the form field
    // shares it (KF-5G8WJ0, HS2-RXHZVR).
    expect(css).toContainSource(
      '.ticket-search-field__query { --kui-search-field-token-background: var(--wa-color-brand-fill-quiet); }',
    );
    expect(css).not.toContain('.ticket-search-field .ticket-search-field__query');
    expect(css).not.toContain('.kui-');
    // Tag suggestions are Kerf's own in-flow rows now (HS2-5JXBQY); the app styles only its helpers.
    expect(css).not.toContain('__suggestions');
    expect(css).toContainSource('.ticket-search-field__date { display: grid; grid-template-columns: 1fr 1fr auto;');
    // Kerf openAnchoredSurface owns position, stacking, chrome, and dialog hosting (HS2-8TE69P).
    for (const owned of ['position:', 'z-index', 'box-shadow', 'var(--wa-shadow', '.ticket-search-surfaces'])
      expect(css).not.toContain(owned);
    expect(css).toContain('@media (max-width: remify(480px))');
    expect(css).toContainSource('.ticket-search-field__date { grid-template-columns: repeat(2, minmax(0, 1fr)); }');
    // Web Awesome owns the date/time fields and Apply button chrome (HS2-HEXGFB).
    expect(css).not.toContain('.ticket-search-field__date input');
    expect(css).not.toContain('.ticket-search-field__date label');
    expect(css).toContainSource('.ticket-search-field__date-apply { display: grid; grid-column: 1 / -1; }');
    expect(css).not.toContain('wa-button');
    expect(css).toContainSource(
      '.ticket-search-field__help code { max-width: 100%; white-space: normal; overflow-wrap: anywhere; }',
    );
    expect(css).not.toContain('workspace-header');
  });
});
