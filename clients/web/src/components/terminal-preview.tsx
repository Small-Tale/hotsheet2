import '@kerfjs/ui/floating-toolbar.css';
import './terminal-dashboard.css';
import './terminal-preview.css';

/**
 * A live, non-interactive terminal preview that fills its positioned container (HS2-148B5C): a
 * framed 1280×768 scaled viewport over the terminal background, with `fallback` text shown until the
 * live terminal connects. Containers tune it through `--terminal-preview-inset` (frame inset,
 * default `--kui-space-l`) and `--terminal-preview-radius` (frame radius, default
 * `--wa-border-radius-m`); the preview owns the frame, canvas, and fallback toggle. Once its mirrored
 * grid renders, it publishes the grid's own aspect as `--terminal-preview-grid-aspect` on its
 * container (and `data-grid-aspect` on its root), so a container can give the frame that aspect and
 * the grid fills it on both axes (HS2-RBS46R).
 */
export function TerminalPreview({
  projectId,
  terminalId,
  viewportKey,
  fallback = 'Connecting to the live terminal…',
}: {
  projectId: string;
  terminalId: string;
  /** Stable morph key of the live viewport, so a re-render keeps the mounted terminal. */
  viewportKey: string;
  fallback?: string;
}) {
  return (
    <div class="terminal-preview" data-component="terminal-preview">
      <div class="terminal-preview__frame">
        <div
          class="terminal-viewport terminal-viewport--scaled-preview"
          data-key={viewportKey}
          data-morph-skip
          data-component="terminal-viewport"
          data-project-id={projectId}
          data-terminal-id={terminalId}
          data-display-mode="scaled-preview"
          data-geometry-ready="false"
          aria-hidden="true"
        />
      </div>
      <p class="terminal-preview__fallback">{fallback}</p>
    </div>
  );
}
