import type { SafeHtml } from 'kerfjs';

/** The color contexts the inherit and inverse tones are designed for (split out by HS2-3QQK5Q). */
export type ToneSurfaceKind = 'muted' | 'accent' | 'heading';

/** A demo-owned container that supplies the color context the inherit/inverse tones are designed for;
 * Kerf's CatalogExample surfaces cover only the default and lowered fills. */
export function ToneSurface({ surface, children }: { surface?: ToneSurfaceKind; children: SafeHtml }) {
  return surface ? (
    <div class="demo-tone-surface" data-surface={surface}>
      {children}
    </div>
  ) : (
    children
  );
}
