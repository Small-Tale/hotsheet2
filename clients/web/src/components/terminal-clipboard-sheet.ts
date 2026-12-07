import { remify } from '@kerfjs/ui/css-values';

/** The terminal a clipboard sheet acts on, plus a generation that gives every opening a fresh field. */
export interface TerminalClipboardTarget {
  title: string;
  generation: number;
}

/** Copy and Paste sheets share one phone-friendly preferred width. */
export const SHEET_WIDTH = remify(672);
