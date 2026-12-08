import '@awesome.me/webawesome/dist/styles/utilities/visually-hidden.css';
import '@kerfjs/ui/tab-bar.css';
import './ticket-inspector.css';

import { pct, rem } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Skeleton } from '@kerfjs/ui/skeleton';
import { TabBar } from '@kerfjs/ui/tab-bar';
import { TabBarItem } from '@kerfjs/ui/tab-bar-item';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { ToolbarText } from '@kerfjs/ui/toolbar-text';
import { BookOpen, X } from 'lucide';

import { inspectorToggle, SidebarPane, type SidebarPanelParts } from './sidebar-panel';
import { TicketInfoPanel } from './ticket-info-panel';
import { allTabs, inspectorTabShown } from './ticket-inspector';

/**
 * The inspector's loading placeholder parts (HS2-REG3A2): the real inspector chrome (toolbar, header,
 * Kerf tab bar, and the {@link TicketInfoPanel} `placeholder` variant) with the unknown ticket values as
 * unanimated Skeleton blocks. It lives with the inspector so only the inspector renders its own class
 * contract, and the info panel and notes render their own placeholder variants (HS2-XBHADT). The tabs
 * use the loaded sidebar inspector's icon-only TabBar presentation so they fit any rail width
 * (HS2-MYS1MR). Like the inspector it exposes Workbench panel parts (HS2-QQW6CT).
 *
 * The `reader` presentation is the loading ticket reader (HS2-5P2WK0): the reader's own toolbar, with
 * a live Close that cancels the open, and its segmented tab names instead of the rail's icon-only tabs.
 */
export function ticketInspectorSkeletonPanel({
  slug,
  presentation = 'sidebar',
}: { slug?: string; presentation?: 'sidebar' | 'reader' } = {}): SidebarPanelParts {
  const reader = presentation === 'reader';
  return {
    label: 'Loading ticket',
    toolbar: {
      label: 'Ticket Inspector Toolbar',
      dividerSides: '',
      center: slug ? <ToolbarText text={slug} size="small" /> : <ToolbarText text="" size="small" placeholder />,
      trailing: reader ? (
        <ToolbarControlGroup appearance="borderless" label="Reader Window">
          <button type="button" data-dialog-close="" aria-label="Close Ticket Reader">
            <LucideIcon icon={X} name="x" />
          </button>
        </ToolbarControlGroup>
      ) : (
        <ToolbarControlGroup appearance="borderless" label="Ticket Actions">
          <button type="button" aria-label="Open Ticket Reader" title="Open ticket reader" tabIndex={-1}>
            <LucideIcon icon={BookOpen} name="book-open" />
          </button>
        </ToolbarControlGroup>
      ),
    },
    toggle: inspectorToggle(),
    header: (
      // The chrome is shown for continuity only; `inert` keeps all of it non-interactive while loading.
      <div class="ticket-inspector__header" data-component="ticket-inspector-header" aria-hidden="true" inert>
        <div class="ticket-inspector__title-placeholder">
          <Skeleton height={rem(1.25)} />
          <Skeleton width={pct(62)} height={rem(1.25)} />
        </div>
        <div class="ticket-inspector__tabs-frame">
          <TabBar
            id={`ticket-inspector-loading-${presentation}`}
            label="Ticket Inspector Sections"
            className="ticket-inspector__tabs"
            allocation="fill"
            presentation="inspector"
            iconOnlyAt={reader ? 'wide' : undefined}
          >
            {allTabs
              .filter((tab) => inspectorTabShown(tab.id))
              .map((tab) => (
                <TabBarItem
                  id={tab.id}
                  name={tab.label}
                  selected={tab.id === 'info'}
                  closable={false}
                  placeholder
                  presentation={reader ? 'segmented' : 'icon-only'}
                  size="compact"
                  leading={<LucideIcon icon={tab.icon} name={tab.iconName} size={14.4} />}
                />
              ))}
          </TabBar>
        </div>
      </div>
    ),
    content: (
      <div class="ticket-inspector__body" data-component="ticket-inspector-skeleton-body" aria-busy="true">
        <TicketInfoPanel placeholder readerPresentation={reader} />
      </div>
    ),
    pane: {},
  };
}

/** The skeleton rendered standalone (the terminal rail's pushed detail and the UX catalog). */
export function TicketInspectorSkeleton({
  slug,
  collapseControl = false,
  presentation = 'sidebar',
}: { slug?: string; collapseControl?: boolean; presentation?: 'sidebar' | 'reader' } = {}) {
  return (
    <aside
      class={
        presentation === 'reader'
          ? 'ticket-inspector ticket-inspector--reader ticket-inspector--placeholder'
          : 'ticket-inspector ticket-inspector--placeholder'
      }
      data-component="ticket-inspector-skeleton"
      data-presentation={presentation}
      aria-busy="true"
      aria-label="Loading Ticket"
    >
      <SidebarPane
        parts={ticketInspectorSkeletonPanel({ slug, presentation })}
        element="div"
        side="right"
        collapseControl={presentation !== 'reader' && collapseControl}
      />
    </aside>
  );
}
