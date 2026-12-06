import { type ReadonlySignal, signal } from 'kerfjs';

/** The rails' Workbench `collapseMotion` while the app crosses its own phone breakpoint, or otherwise. */
export type RailMotion = 'slide' | 'none';

export interface BreakpointRailMotion {
  /** The `collapseMotion` every app rail renders with. */
  readonly motion: ReadonlySignal<RailMotion>;
  /** A breakpoint crossing starts: the rails' next presentation and collapse changes apply instantly. */
  begin(): void;
  /**
   * The crossing's last rail change has been written. Motion returns once two frames have passed, so
   * the instant change has been styled before the slide transition comes back; a later `begin` keeps
   * motion off until its own `settle`.
   */
  settle(): void;
}

/**
 * Rail motion across the app-owned 1024px phone breakpoint (HS2-WKFVZ7, HS2-HA9RRG). Hot Sheet applies
 * its breakpoint itself (each rail's `presentation` and `collapsed`, with Kerf's `responsiveOverlayAt`
 * off), so without this a viewport resize played the collapse slide as if the person had opened or
 * closed the panels: the sidebar slid out over the phone column, and on the way back both rails slid
 * in for a fifth of a second with their content displaced. Kerf's own responsive overlays skip the
 * collapse motion for these presentation changes (`docs/workbench.md`, Transient overlays); this gives
 * the app's breakpoint the same contract through the public `collapseMotion: 'none'` prop. A person's
 * own show or hide keeps the slide.
 */
export function createBreakpointRailMotion(requestFrame: (callback: () => void) => unknown): BreakpointRailMotion {
  const motion = signal<RailMotion>('slide');
  let generation = 0;
  return {
    motion,
    begin() {
      generation += 1;
      motion.value = 'none';
    },
    settle() {
      const current = generation;
      requestFrame(() => {
        requestFrame(() => {
          if (current === generation) motion.value = 'slide';
        });
      });
    },
  };
}
