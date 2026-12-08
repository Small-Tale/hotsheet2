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
