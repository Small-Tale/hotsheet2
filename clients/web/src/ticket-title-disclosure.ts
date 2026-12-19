type Presentation = 'sidebar' | 'reader';

// A disclosure can survive the inspector and reader being rebuilt as ticket data changes.
// Keep only expanded titles; collapsed is the default for every ticket and presentation. A ticket is
// named by its source-qualified id, so two linked sources sharing a slug never share a state (HS2-XQH0MD).
const expandedTitles = new Set<string>();

function key(ticketKey: string, presentation: Presentation): string {
  return `${presentation}:${ticketKey}`;
}

export function isTicketTitleExpanded(ticketKey: string, presentation: Presentation): boolean {
  return expandedTitles.has(key(ticketKey, presentation));
}

export function toggleTicketTitleExpanded(ticketKey: string, presentation: Presentation): boolean {
  const id = key(ticketKey, presentation);
  if (expandedTitles.has(id)) {
    expandedTitles.delete(id);
    return false;
  }
  expandedTitles.add(id);
  return true;
}

// HS2-9NPDMF: the clip measurement the title-clip wiring last published for each ticket and
// presentation. The disclosure template emits it, so a render pass keeps `data-title-clipped`
// instead of the morph dropping it and the wiring republishing it in a later frame (work outside
// any render pass). An unmeasured title emits no flag until the wiring measures it.
const clippedTitles = new Map<string, boolean>();

export function isTitlePresentation(value: string | undefined): value is Presentation {
  return value === 'sidebar' || value === 'reader';
}

export function recordedTicketTitleClip(ticketKey: string, presentation: Presentation): boolean | undefined {
  return clippedTitles.get(key(ticketKey, presentation));
}

export function recordTicketTitleClip(ticketKey: string, presentation: Presentation, clipped: boolean): void {
  clippedTitles.set(key(ticketKey, presentation), clipped);
}
