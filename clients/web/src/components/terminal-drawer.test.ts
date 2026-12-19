import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { createSearchFieldModel } from '@kerfjs/ui/search-field-model';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { allFeaturesOn, featureSettings, resetFeatureSettings } from '../feature-areas';
import { defined } from '../test-defined';
import { AIConversation, type AIConversationProps } from './ai-conversation';
import { AIConversationToolbar } from './ai-conversation-toolbar';
import type { TerminalDashboardSession } from './terminal-dashboard';
import { aiShellMenuItem, TerminalDrawer } from './terminal-drawer';

// These tests exercise the features themselves, so every feature area is on (HS2-3GJZGG).
beforeEach(() => {
  featureSettings.value = allFeaturesOn();
});
afterEach(() => {
  resetFeatureSettings();
});

const sessions = [
  {
    id: 'one',
    projectId: 'project',
    projectName: 'Project',
    title: 'Terminal 1',
    alive: true,
    busy: true,
    scrollback: 'one',
  },
  {
    id: 'two',
    projectId: 'project',
    projectName: 'Project',
    title: 'Terminal 2',
    alive: true,
    busy: false,
    scrollback: 'two',
  },
];
const render = (selectedId: string = 'grid') =>
  String(
    TerminalDrawer({
      projectId: 'project',
      projectName: 'Project',
      sessions,
      width: 900,
      height: 320,
      fitAcross: 2,
      fitHigh: 2,
      selectedId,
    }),
  );
describe('TerminalDrawer', () => {
  it('HS2-JRQG1T keeps a failed AI launch tab and its output viewport inspectable', () => {
    const failed: TerminalDashboardSession = {
      ...defined(sessions[0]),
      id: 'failed-ai',
      kind: 'ai',
      alive: false,
      busy: false,
      exit_code: 17,
      scrollback: 'invalid flag',
    };
    const markup = String(
      TerminalDrawer({
        projectId: 'project',
        projectName: 'Project',
        sessions: [failed],
        width: 390,
        height: 320,
        fitAcross: 1,
        fitHigh: 1,
        selectedId: 'failed-ai',
      }),
    );
    expect(markup).toContain('AI Terminal Exited (Status 17)');
    expect(markup).toContain('Its output remains in this tab briefly');
    expect(markup).toContain('data-terminal-id="failed-ai"');
    expect(markup).toContain('data-component="terminal-viewport"');
  });
  it('HS2-MDJCV9 never ellipsizes a drawer tab: every tab keeps its full name with no label cap', () => {
    const orchestrator = {
      checkout_id: 'c',
      operation_id: 'op',
      project: 'Release train',
      owner: 'orchestrator' as const,
      paused: false,
    };
    const drawer = (live: TerminalDashboardSession[]) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions: live,
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'grid',
        }),
      );
    const tab = (markup: string, id: string) =>
      defined(markup.split(`data-terminal-id="${id}"`)[1]).split('</button>')[1];
    const run = { ...defined(sessions[0]), id: 'run', title: 'Release train: run Q69G5FB0', orchestrator };
    const renamed = { ...run, id: 'renamed', title: 'Build watcher', named: true };
    for (const width of [900, 390]) {
      const markup = String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions: [run, renamed, defined(sessions[1])],
          chatTabs: [
            { id: 'chat:one', name: 'A deliberately long Codex chat name', tool: 'codex', content: '' as never },
          ],
          pendingTabs: [{ id: 'pending:one', kind: 'terminal', name: 'A deliberately long opening terminal' }],
          width,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'grid',
        }),
      );
      const items = markup.match(/<div [^>]*class="kui-tab-bar-item[^"]*"[^>]*>/g) ?? [];
      // Two terminals, the renamed terminal, the chat and the pending tab, at every drawer width.
      expect(items, `drawer at ${width}`).toHaveLength(5);
      for (const item of items) expect(item).toContain('data-name-overflow="visible"');
      // No label cap (the old 112/144 px `labelMaxWidth`) and no truncation policy on any drawer tab.
      for (const item of items) expect(item).not.toContain('style=');
      expect(markup).not.toMatch(/data-name-truncate(-priority)?=/);
      // An orchestrator session's whole name, run suffix included, is one visible name: no middle
      // truncation into a head and a kept tail (retires HS2-8KZF59/HS2-4BY5TT for drawer tabs).
      expect(tab(markup, 'run')).toContain('>Release train: run Q69G5FB0</span>');
      expect(tab(markup, 'run')).not.toContain('kui-tab-bar-item__name-tail');
    }
    expect(drawer([run])).toContain('data-name-overflow="visible"');
  });

  it('HS2-AQ40G7 shows a selected pending tab with a busy placeholder instead of the Project grid', () => {
    const pending = (selectedId: string, resolvedId?: string, live = sessions) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions: live,
          pendingTabs: [{ id: 'pending:1', name: 'Claude', kind: 'terminal', ...(resolvedId ? { resolvedId } : {}) }],
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId,
        }),
      );
    const requested = pending('pending:1');
    expect(requested).toContain('data-mode="pending"');
    expect(requested).toContain('data-pending-tab-id="pending:1"');
    expect(requested).toContain('data-pending="true"');
    expect(requested).toContain('Starting Claude…');
    expect(requested).not.toContain('data-component="terminal-dashboard"');
    // Created but not yet in the snapshot: still the placeholder, never the grid.
    const resolving = pending('three', 'three');
    expect(resolving).toContain('data-mode="pending"');
    expect(resolving).not.toContain('data-component="terminal-dashboard"');
    // Arrived: the live tab replaces the placeholder.
    const arrived = pending('three', 'three', [
      ...sessions,
      { ...defined(sessions[1]), id: 'three', title: 'Claude 1' },
    ]);
    expect(arrived).toContain('data-mode="dedicated"');
    expect(arrived).not.toContain('data-pending-tab-id');
    // An unselected pending tab leaves the current view alone.
    expect(pending('one')).toContain('data-mode="dedicated"');
    expect(pending('one')).toContain('data-pending-tab-id="pending:1"');
  });

  it('HS2-FGE5TH shows a closing terminal tab busy, with close disabled, until it leaves', () => {
    const markup = (closingIds: readonly string[]) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          closingIds,
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'two',
        }),
      );
    const item = (html: string, id: string) =>
      html.match(new RegExp(`<div [^>]*data-terminal-id="${id}"[^>]*>[\\s\\S]*?</div>\\s*</div>`))![0];
    const closing = markup(['one']);
    expect(item(closing, 'one')).toContain('data-closing="true"');
    expect(item(closing, 'one')).toContain('aria-busy="true"');
    expect(item(closing, 'one')).toContain('kui-loading-spinner');
    expect(item(closing, 'two')).not.toContain('data-closing');
    expect(item(closing, 'two')).not.toContain('aria-busy="true"');
    // Settled (or refused): the tab is ordinary again.
    expect(item(markup([]), 'one')).not.toContain('data-closing');
    expect(item(markup([]), 'one')).not.toContain('aria-busy="true"');
  });

  it('HS2-S2T4VJ shows a failed drawer tab with the cause and Retry and Close actions', () => {
    const markup = String(
      TerminalDrawer({
        projectId: 'project',
        projectName: 'Project',
        sessions,
        pendingTabs: [{ id: 'pending:1', name: 'Claude', kind: 'terminal', failure: 'Server unreachable on Project.' }],
        width: 900,
        height: 320,
        fitAcross: 2,
        fitHigh: 2,
        selectedId: 'pending:1',
      }),
    );
    expect(markup).toContain('data-mode="failed"');
    expect(markup).toContain('Claude Could Not Start');
    expect(markup).toContain('Server unreachable on Project.');
    expect(markup).toContain('data-action="retry-failed-drawer-tab"');
    expect(markup).toContain('data-action="close-failed-drawer-tab"');
    expect(markup).not.toContain('Starting Claude…');
    expect(markup).not.toContain('data-component="terminal-dashboard"');
  });

  it('HS2-JVSFES omits the removed message action even on a capable selected terminal', () => {
    expect(render('one')).not.toContain('Message AI Session');
    const markup = String(
      TerminalDrawer({
        projectId: 'project',
        projectName: 'Project',
        sessions: [{ ...defined(sessions[0]), canMessage: true }],
        width: 900,
        height: 320,
        fitAcross: 2,
        fitHigh: 2,
        selectedId: 'one',
      }),
    );
    expect(markup).not.toContain('Message AI Session');
    expect(markup).not.toContain('message-terminal-session');
    expect(markup).toContain('data-terminal-id="one"');
  });
  it('keeps the Project grid control fixed in the leading zone outside the scrolling tabs (HS2-T8SPNP)', () => {
    // Kerf beta.123 removed pinned tabs (KF-K6GKN3); TabBar's leading zone owns the fixed control and the app
    // adds no sticky rule or class (HS2-WF3W6A).
    const css = readFileSync(resolve(import.meta.dirname, 'terminal-drawer.css'), 'utf8');
    expect(css).toContain("@import '@kerfjs/ui/tab-bar.css'");
    expect(css).not.toContain('terminal-drawer__grid-tab');
    const markup = render();
    expect(markup).not.toContain('data-tab-id="grid"');
    expect(markup).not.toContain('data-pinned');
    expect(markup).toMatch(
      /kui-tab-bar__leading[\s\S]*data-button-appearance="push"[\s\S]*data-action="select-drawer-item"[^>]*data-item-id="grid"[^>]*aria-label="Project Grid"[^>]*aria-pressed="true"[\s\S]*data-kui-tab-list/,
    );
    expect(render('one')).toMatch(/data-item-id="grid"[^>]*aria-pressed="false"/);
    expect(markup).not.toContain('terminal-drawer__grid-tab');
  });
  it('keeps the PopupMenu trigger on the compact pill button surface through Kerf props', () => {
    // Kerf beta.59 sizes a compact PopupMenu trigger from the group's size prop; no app ::part rule (HS2-MYVVK3).
    const css = readFileSync(resolve(import.meta.dirname, 'terminal-drawer.css'), 'utf8');
    expect(css).not.toContain('wa-button::part(base)');
    expect(render()).toMatch(
      /kui-toolbar-control-group"[^>]*data-size="compact"[^>]*>\s*<wa-dropdown|data-size="compact"[^>]*data-nested-dropdown/,
    );
    expect(render()).toContain('appearance="plain"');
  });
  it('uses the Kerf spacing scale for the rail, content, and terminal inset', () => {
    const css = readFileSync(resolve(import.meta.dirname, 'terminal-drawer.css'), 'utf8');
    expect(css).not.toContain('--wa-space-');
    // The drawer's TabBar pads by its public gap and strip tokens; the app wrapper adds the remaining
    // inline inset so the tabs keep the xs inset.
    expect(css).toMatch(
      /\.terminal-drawer__views \{[^}]*--kui-toolbar-gap: var\(--kui-space-xs\);[^}]*padding-inline: var\(--kui-space-2xs\)/,
    );
    // The drawer grid's tighter top inset is TerminalDashboard's own `drawer` layout (HS2-DR549A).
    expect(css).not.toContain('.terminal-dashboard__content');
    // The dedicated session's inset belongs to TerminalSession, which TerminalDashboard renders (HS2-YNW0B3).
    expect(css).not.toContain('.terminal-session');
    expect(css).not.toContain('.terminal-viewport');
  });
  it('reserves a complete gutter for focus rings and selected-tab shadows inside the shared scroller', () => {
    const css = readFileSync(resolve(import.meta.dirname, 'terminal-drawer.css'), 'utf8'),
      rule = css.match(/\.terminal-drawer__views \{([^}]+)\}/)?.[1] ?? '';
    expect(css).toContain("@import '@kerfjs/ui/tab-bar.css'");
    expect(rule).toContain('--kui-tab-bar-strip-padding: var(--kui-space-2xs)');
    expect(rule).toContain('--kui-tab-bar-strip-margin-block: calc(var(--kui-space-2xs) * -1)');
    expect(css).not.toContain('.kui-tab-bar__tabs');
  });
  it('sizes terminal names from their content instead of reserving icon-width name space', () => {
    const markup = render();
    expect(markup).toContain('class="kui-tab-bar-item terminal-tab"');
    // HS2-MDJCV9: the name takes the width it needs; no 144px label cap on the tab.
    expect(markup).toMatch(/class="kui-tab-bar-item terminal-tab"[^>]*data-name-overflow="visible"/);
    expect(markup).not.toMatch(/class="kui-tab-bar-item terminal-tab"[^>]*style="[^"]*px"/);
    expect(markup).toContain('data-size="compact"');
  });
  it('renders a manual Kerf tab bar with adjacent creation and a far-edge hide action', () => {
    const markup = render();
    expect(markup).toContain('data-mode="grid"');
    expect(markup).toContain('data-maximized="false"');
    expect(markup).toContain('data-component="tab-bar"');
    expect(markup).toContain('data-tab-bar-id="terminal-drawer"');
    expect(markup).toContain('data-tab-activation="manual"');
    expect(markup).toContain('data-trailing-placement="adjacent"');
    // The strip scrolls freely; whole-tab snapping is off (HS2-6CY096).
    expect(markup).not.toContain('data-snap-tabs');
    expect(markup).toContain('aria-label="Project Grid"');
    expect(markup).toContain('data-lucide="layout-grid"');
    expect(markup).not.toContain('data-lucide="grid-3x3"');
    expect(markup).toMatch(/data-kui-tab-list[\s\S]*Terminal 2[\s\S]*kui-tab-bar__trailing[\s\S]*New Drawer Item/);
    expect(markup).toMatch(/kui-tab-bar__end[\s\S]*terminal-drawer__actions[\s\S]*Hide Terminal Drawer/);
    expect(markup).toContain('data-component="tab-bar-item"');
    expect(markup).toContain('data-tab-kind="terminal"');
    expect(markup).toContain('draggable="true"');
    expect(markup).toContain('tabindex="0"');
    expect(markup).toContain('class="kui-tab-bar-item');
    expect(markup).toContain('data-action="close-terminal-tab"');
    expect(markup.indexOf('Terminal 1')).toBeLessThan(markup.indexOf('aria-label="Busy"'));
    for (const action of ['select-drawer-item', 'toggle-terminal-drawer', 'toggle-terminal-drawer-maximize'])
      expect(markup).toContain(`data-action="${action}"`);
  });
  it('composes the drawer actions with Kerf PopupMenu and an accessible trigger', () => {
    const content = AIConversation({
        open: true,
        presentation: 'embedded',
        tool: 'Codex',
        messages: [],
        draft: '',
        busy: false,
        interruptible: false,
      }),
      chat = String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          chatTabs: [{ id: 'chat:one', name: 'Codex chat', tool: 'Codex', content }],
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'chat:one',
        }),
      );
    expect(chat).toContain('data-mode="ai-chat"');
    expect(chat).toContain('data-component="tab-bar-item"');
    expect(chat).toContain('data-action="close-ai-chat-tab"');
    expect(chat).toContain('data-presentation="embedded"');
    for (const item of ['Terminal', 'AI shell', 'AI Chat', 'Saved Conversation…']) expect(chat).toContain(item);
    expect(chat).toContain('data-action="open-saved-conversation"');
    expect(chat).toContain('data-component="popup-menu"');
    expect(chat).toContain('data-terminal-drawer-create="true"');
    expect(chat).toContain('placement="top-start"');
    expect(chat).toContain('New Drawer Item');
    expect(chat).toContain('data-action="create-terminal-drawer-item"');
    expect(chat).not.toContain('terminal-drawer__create-menu');
    expect(chat).not.toContain('data-component="list-header"');
    expect(chat).not.toContain('data-lucide="chevron-right"');
    expect(chat.match(/class="kui-popup-menu__item"/g)).toHaveLength(4);
  });
  it('HS2-NHB2XF disables starting items and shows why terminals cannot open on a read-only remote tab', () => {
    const notice = {
      title: 'Read-Only Access',
      detail: 'Build host gave this computer read-only access, so terminals there can’t be started or opened.',
    };
    const drawer = (selectedId: string, accessNotice?: typeof notice) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId,
          accessNotice,
        }),
      );
    const item = (markup: string, id: string) =>
      markup.match(new RegExp(`<[^>]*data-item-id="${id}"[^>]*>`))?.[0] ?? `missing ${id}`;
    const disabled = /aria-disabled="true"|\sdisabled[\s>=]/;
    for (const selected of ['grid', 'one']) {
      const markup = drawer(selected, notice);
      for (const id of ['default-shell', 'ai-shell', 'ai-chat']) expect(item(markup, id), id).toMatch(disabled);
      expect(markup).toContain(`title="${notice.detail}"`);
      expect(markup).toContain('data-drawer-access-notice');
      expect(markup).toContain('Read-Only Access');
      // No terminal viewport mounts, so nothing attaches only to be refused.
      expect(markup).not.toContain('data-component="terminal-viewport"');
      // The existing terminals keep their tabs.
      expect(markup).toContain('Terminal 1');
      // HS2-X8E1M2: the server would refuse to end them, so their tabs offer no close (KF-M6YVD5).
      expect(markup).not.toContain('data-action="close-terminal-tab"');
    }
    expect(drawer('one')).toContain('data-action="close-terminal-tab"');
    // Without a notice the same items start terminals and the viewport mounts.
    const open = drawer('one');
    for (const id of ['default-shell', 'ai-shell', 'ai-chat']) expect(item(open, id), id).not.toMatch(disabled);
    expect(open).not.toContain('data-drawer-access-notice');
    expect(open).toContain('data-component="terminal-viewport"');
  });
  it('shows the selected chat toolbar controls in the tab toolbar, not a title bar (HS2-DMH8MX, HS2-59F7WK)', () => {
    const conversation: AIConversationProps = {
        open: true,
        presentation: 'embedded',
        tool: 'Claude',
        messages: [{ id: 'answer', role: 'assistant', content: 'Done.', status: 'completed' }],
        draft: '',
        busy: true,
        interruptible: true,
        model: 'opus',
        effort: 'medium',
        models: [{ id: 'opus', label: 'Opus' }],
        efforts: ['low', 'medium'],
        canChangeModel: true,
        canChangeEffort: true,
      },
      drawer = (selectedId: string) =>
        String(
          TerminalDrawer({
            projectId: 'project',
            projectName: 'Project',
            sessions,
            chatTabs: [
              {
                id: 'chat:one',
                name: 'Claude chat',
                tool: 'Claude',
                content: AIConversation(conversation),
                toolbar: AIConversationToolbar(conversation),
              },
            ],
            width: 900,
            height: 320,
            fitAcross: 2,
            fitHigh: 2,
            selectedId,
          }),
        );
    const chat = drawer('chat:one'),
      end = chat.slice(chat.indexOf('kui-tab-bar__end'), chat.indexOf('class="terminal-drawer__content"')),
      content = chat.slice(chat.indexOf('class="terminal-drawer__content"'));
    // The model selector, Save, and Stop sit in the tab toolbar's end zone, before Hide Terminal Drawer.
    expect(end).toMatch(
      /data-conversation-model-menu[\s\S]*data-component="conversation-model-control"[\s\S]*data-action="save-conversation"[\s\S]*data-action="stop-conversation"[\s\S]*Hide Terminal Drawer/,
    );
    expect(end).toContain('placement="top-end"');
    // The chat body carries no title bar or settings row.
    expect(content).not.toContain('Claude conversation');
    expect(content).not.toContain('data-component="conversation-model-control"');
    expect(content).not.toContain('data-action="save-conversation"');
    // The only Toolbar in the body is the MessageComposer's own action row (Kerf beta.106).
    expect(content.match(/data-component="toolbar"/g)).toHaveLength(1);
    expect(content).toMatch(
      /data-component="message-composer"[^]*?<footer class="kui-toolbar" data-component="toolbar"/,
    );
    // A terminal or the grid shows no chat controls.
    expect(drawer('one')).not.toContain('data-component="conversation-model-control"');
    expect(drawer('grid')).not.toContain('data-action="save-conversation"');
  });
  it('renders the grid tile More actions menu with Open only, and only for its own tiles (HS2-V2CCN6)', () => {
    const withMenu = (key: string) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'grid',
          contextMenu: { key, x: 20, y: 30 },
        }),
      );
    const own = withMenu('project:one');
    expect(own).toContain('data-action="open-terminal-context-menu"');
    expect(own).toContain('data-context-menu="terminal"');
    expect(own.match(/data-context-menu="terminal"/g)).toHaveLength(1);
    expect(own).toContain('data-action="open-terminal-project" data-item-id="project:one"');
    expect(own).not.toContain('data-action="hide-dashboard-terminal"');
    // HS2-H3S7YQ: the drawer grid offers the feedback-primary command too.
    expect(own).toContain('data-action="set-feedback-primary"');
    // A menu opened for a tile in another grid (e.g. the workspace dashboard) is not duplicated here.
    expect(withMenu('elsewhere:one')).not.toContain('data-context-menu="terminal"');
    // The dedicated (non-grid) view has no tiles, so it never renders the menu.
    expect(
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'one',
          contextMenu: { key: 'project:one', x: 20, y: 30 },
        }),
      ),
    ).not.toContain('data-context-menu="terminal"');
  });
  it('renders a remembered mixed-kind order in both tabs and the project grid', () => {
    const content = AIConversation({
        open: true,
        presentation: 'embedded',
        tool: 'Codex',
        messages: [],
        draft: '',
        busy: false,
        interruptible: false,
      }),
      markup = String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          chatTabs: [
            { id: 'chat:one', name: 'Codex chat', tool: 'Codex', content, summary: 'Ready to discuss the project' },
          ],
          tabOrder: ['two', 'chat:one', 'one'],
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'grid',
        }),
      ),
      grid = markup.slice(markup.indexOf('data-component="terminal-grid"'));
    expect(markup.indexOf('Terminal 2')).toBeLessThan(markup.indexOf('Codex chat'));
    expect(markup.indexOf('Codex chat')).toBeLessThan(markup.indexOf('Terminal 1'));
    expect(
      markup.match(/aria-keyshortcuts="Delete Backspace Alt\+Shift\+ArrowLeft Alt\+Shift\+ArrowRight"/g),
    ).toHaveLength(3);
    expect(grid.indexOf('Terminal 2')).toBeLessThan(grid.indexOf('Codex chat'));
    expect(grid.indexOf('Codex chat')).toBeLessThan(grid.indexOf('Terminal 1'));
    expect(grid).toContain('Ready to discuss the project');
    expect(grid).toContain('data-action="open-grid-ai-chat"');
  });
  it('marks failed AI chat tabs with the same accessible halted indicator as terminals (HS2-AZVE3P)', () => {
    const content = AIConversation({
      open: true,
      presentation: 'embedded',
      tool: 'Codex',
      messages: [],
      draft: '',
      busy: false,
      interruptible: false,
    });
    const draw = (error?: string) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions: [],
          chatTabs: [{ id: 'chat:failed', name: 'Codex chat', tool: 'Codex', content, error }],
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'chat:failed',
        }),
      );
    expect(draw('Model at capacity')).toContain('aria-label="Stopped: Model at capacity"');
    expect(draw('Model at capacity')).toContain('data-tab-kind="ai-chat"');
    expect(draw()).not.toContain('Stopped:');
  });

  it('reserves the shared trailing tab slot whether or not a terminal has state', () => {
    const markup = render();
    // Kerf beta.124 wraps the tab name for its shrink-with-ellipsis label (KF-VQ1Z8H, HS2-GAJSX9).
    expect(markup.match(/kui-tab-bar-item__trailing/g)).toHaveLength(2);
    expect(markup).toMatch(
      /Terminal 1<\/span><\/span><span class="kui-tab-bar-item__trailing"><svg[^>]*class="[^"]*terminal-drawer__busy-dot[^"]*"/,
    );
    expect(markup).toMatch(/Terminal 2<\/span><\/span><span class="kui-tab-bar-item__trailing"><\/span>/);
  });
  it('describes the rail double-click state', () => {
    const markup = String(
      TerminalDrawer({
        projectId: 'project',
        projectName: 'Project',
        sessions,
        width: 900,
        height: 700,
        fitAcross: 2,
        fitHigh: 2,
        selectedId: 'grid',
        maximized: true,
      }),
    );
    expect(markup).toContain('data-maximized="true"');
    expect(markup).toContain('Double-click to restore terminal drawer');
  });
  it('renders only the selected dedicated session for keep-alive parking', () => {
    const markup = render('one');
    expect(markup).toContain('data-mode="dedicated"');
    expect(markup).toContain('data-component="terminal-session"');
    expect(markup.match(/data-terminal-id="one"/g)?.length).toBeGreaterThanOrEqual(2);
    expect(markup.match(/data-component="terminal-viewport"/g)).toHaveLength(1);
    expect(markup).not.toMatch(/class="terminal-session"[^>]*hidden/);
    expect(markup).not.toContain('data-component="terminal-tile"');
    expect(markup).not.toContain('Workspace tile zoom');
  });
  it('HS2-TWZSZF places a borderless iconic terminal search before the actions until it opens', () => {
    const drawer = (selectedId: string, open: boolean | undefined) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId,
          ...(open === undefined ? {} : { search: { model: createSearchFieldModel(), open } }),
        }),
      );
    const collapsed = drawer('one', false);
    // Its own single search group, borderless while collapsed (Kerf's iconic expand button only), then
    // Clear and Hide in the actions group.
    expect(collapsed).toMatch(
      /kui-tab-bar__end[\s\S]*data-appearance="borderless"[^>]*data-content="search"[\s\S]*data-search-field-id="terminal-search"[^>]*data-collapsible="true" data-expanded="false"[\s\S]*data-action="expand-search-field" aria-label="Search Terminal"[\s\S]*data-lucide="search"[\s\S]*terminal-drawer__actions[\s\S]*clear-terminal[\s\S]*toggle-terminal-drawer/,
    );
    // Kerf 5.0.0-beta.158 keeps the editor mounted while collapsed; the field's own state says it is closed.
    expect(collapsed).toMatch(/data-search-field-id="terminal-search"[^>]*data-expanded="false"/);
    const open = drawer('one', true);
    expect(open).toMatch(/data-appearance="contained"[^>]*data-expanded="true"[^>]*data-content="search"/);
    expect(open).toContain('data-search-field-editor="terminal-search"');
    expect(open).toContain('Search terminal');
    // Only a selected terminal can be searched; a host without search state renders none.
    expect(drawer('grid', false)).not.toContain('terminal-search');
    expect(drawer('one', undefined)).not.toContain('terminal-search');
  });
  it('HS2-M5QPED shows the match count as a next-match control after the open search, and only then', () => {
    const drawer = (selectedId: string, open: boolean, count?: string, hasMatches = true) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId,
          search: { model: createSearchFieldModel(), open, hasMatches, ...(count === undefined ? {} : { count }) },
        }),
      );
    // Its own borderless text group between the search group and the Clear and Hide actions.
    const counted = drawer('one', true, '3 of 12');
    expect(counted).toMatch(
      /data-content="search"[\s\S]*data-search-field-id="terminal-search"[\s\S]*data-appearance="borderless"[^>]*data-content="text"[^>]*><button type="button" data-action="next-terminal-search-match" data-terminal-search-count="" aria-label="Next Match, 3 of 12" title="Next match">3 of 12<\/button>[\s\S]*terminal-drawer__actions/,
    );
    expect(counted).not.toMatch(/next-terminal-search-match"[^>]*disabled/);
    // No matches: the count says so and there is nothing to step to.
    expect(drawer('one', true, 'No matches', false)).toMatch(
      /data-action="next-terminal-search-match"[^>]*disabled[^>]*>No matches<\/button>/,
    );
    // Nothing searched yet, a closed field, or the grid: no count.
    expect(drawer('one', true)).not.toContain('data-terminal-search-count');
    expect(drawer('one', false, '3 of 12')).not.toContain('data-terminal-search-count');
    expect(drawer('grid', true, '3 of 12')).not.toContain('data-terminal-search-count');
  });
  it('HS2-HPDX81 moves a compact count off the rail into a visually hidden polite status', () => {
    const drawer = (selectedId: string, open: boolean, count?: string) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          width: 390,
          height: 320,
          fitAcross: 1,
          fitHigh: 1,
          selectedId,
          search: {
            model: createSearchFieldModel(),
            open,
            hasMatches: true,
            countCompact: true,
            ...(count === undefined ? {} : { count }),
          },
        }),
      );
    const compact = drawer('one', true, '3 of 12');
    // No count control in the TabBar's end zone; the status sits in the rail header after the TabBar.
    expect(compact).not.toContain('data-terminal-search-count=""');
    expect(compact).toMatch(
      /terminal-drawer__actions[\s\S]*<\/div><span class="wa-visually-hidden" role="status" data-terminal-search-count-status="">3 of 12<\/span><\/header>/,
    );
    // The status stays in place while nothing is counted yet, so the next count is announced.
    expect(drawer('one', true)).toContain('data-terminal-search-count-status=""></span>');
    // A closed field or the grid has no status.
    expect(drawer('one', false, '3 of 12')).not.toContain('data-terminal-search-count-status');
    expect(drawer('grid', true, '3 of 12')).not.toContain('data-terminal-search-count-status');
  });
  it('HS2-N2AG8V offers Clear Terminal before Hide only while a terminal is selected', () => {
    const terminal = render('one');
    // A native button in the existing borderless end group, with a Lucide eraser and an accessible name.
    expect(terminal).toMatch(
      /terminal-drawer__actions[\s\S]*data-action="clear-terminal" data-terminal-id="one" aria-label="Clear Terminal" title="Clear terminal"[^>]*>[\s\S]*data-lucide="eraser"[\s\S]*data-action="toggle-terminal-drawer"/,
    );
    // The grid has no single terminal to clear, and the hide action keeps its single-control group there.
    expect(render('grid')).not.toContain('clear-terminal');
    expect(render('missing')).not.toContain('clear-terminal');
  });
  it('offers rail Copy and Paste for a selected terminal on a touch-first desktop only (HS2-5DHHPV)', () => {
    const drawer = (selectedId: string, touchClipboard: boolean, focusMode = false) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          width: 1180,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId,
          touchClipboard,
          focusMode,
          magnifiedKey: selectedId === 'grid' ? 'project:one' : undefined,
        }),
      );
    const touch = drawer('one', true);
    // Native buttons in the existing end group, before Hide drawer, each with a Lucide icon and a name.
    expect(touch).toMatch(
      /data-action="copy-terminal-text" aria-label="Copy Terminal Text"[^>]*>.*data-lucide="copy".*data-action="paste-terminal-text" aria-label="Paste"[^>]*>.*data-lucide="clipboard-paste".*data-action="toggle-terminal-drawer"/s,
    );
    // A fine pointer, the grid, and phone focus mode (which has its own pill) never show the rail pair.
    expect(drawer('one', false)).not.toContain('copy-terminal-text');
    const grid = drawer('grid', true);
    expect(grid).not.toMatch(/<header class="terminal-drawer__rail"[^]*copy-terminal-text[^]*<\/header>/);
    expect(drawer('one', true, true)).not.toContain('data-action="toggle-terminal-drawer"');
    // A magnified drawer-grid tile on a touch-first desktop carries the toolbar pair.
    expect(grid.match(/class="terminal-tile__clipboard"/g)).toHaveLength(2);
    expect(drawer('grid', false)).not.toContain('terminal-tile__clipboard');
  });
  it('replaces every drawer chrome control with one exit action in mobile terminal focus mode (HS2-GMTQZM)', () => {
    const markup = String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          width: 390,
          height: 492,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'one',
          focusMode: true,
          focusViewport: { left: 4, top: 18, width: 382, height: 492 },
        }),
      ),
      css = readFileSync(resolve(import.meta.dirname, 'terminal-drawer.css'), 'utf8');
    expect(markup).toContain('data-focus-mode="true"');
    // Focus mode configures the dedicated session through its `focus` prop, not drawer CSS (HS2-YNW0B3).
    expect(markup).toMatch(/class="terminal-session"[^>]*data-focus="true"/);
    expect(markup).toContain(
      'style="--terminal-focus-left:4px;--terminal-focus-top:18px;--terminal-focus-width:382px;--terminal-focus-height:492px"',
    );
    expect(markup).toContain('data-action="exit-terminal-focus-mode"');
    expect(markup).toContain('aria-label="Exit terminal focus"');
    expect(markup).not.toContain('class="terminal-drawer__rail"');
    expect(markup).not.toContain('data-action="toggle-terminal-drawer"');
    expect(markup).not.toContain('data-component="tab-bar"');
    expect(css).toMatchSource(
      ".terminal-drawer[data-focus-mode='true'] { position: fixed; z-index: 200; top: calc(var(--terminal-focus-top) + env(safe-area-inset-top)); left: calc(var(--terminal-focus-left) + env(safe-area-inset-left)); width: calc(var(--terminal-focus-width) - env(safe-area-inset-left) - env(safe-area-inset-right)); height: calc(var(--terminal-focus-height) - env(safe-area-inset-top));",
    );
    // The Exit pill floats in a Kerf FloatingToolbar that owns the safe-area inset (HS2-798JS4).
    expect(markup).toContain('aria-label="Terminal Focus Exit"');
    expect(css).not.toContain('__focus-exit');
    // Off phones (no focusTextSize) the drawer focus mode shows only the Exit pill.
    expect(markup).not.toContain('terminal-drawer__focus-controls');
    expect(markup).not.toContain('aria-label="Clipboard"');
  });
  it('exposes the phone text-size control in drawer focus mode without an inline number (HS2-ZSFAHF)', () => {
    const base = {
      projectId: 'project',
      projectName: 'Project',
      sessions,
      width: 390,
      height: 492,
      fitAcross: 2,
      fitHigh: 2,
      selectedId: 'one',
      focusMode: true,
      focusViewport: { left: 4, top: 18, width: 382, height: 492 },
    } as const;
    const markup = String(
        TerminalDrawer({
          ...base,
          focusTextSize: { viewport: base.focusViewport, keyboardVisible: false, columns: 60 },
        }),
      ),
      css = readFileSync(resolve(import.meta.dirname, 'terminal-drawer.css'), 'utf8');
    // Same control contract as the magnified terminal: cycles columns, keeps the accessible name and
    // data-columns, and reports the change with a toast (no inline number, HS2-89JZSN).
    expect(markup).toContain('terminal-drawer__focus-controls');
    expect(markup).toContain('data-action="cycle-mobile-terminal-columns"');
    expect(markup).toContain('data-columns="60"');
    expect(markup).toContain('aria-label="Text Size: 60 Columns. Change Text Size"');
    expect(markup).toContain('data-lucide="a-large-small"');
    expect(markup).not.toContain('aria-hidden="true">60<');
    // HS2-FRB545: the Copy/Paste group sits beside it in the same Kerf FloatingToolbar.
    expect(markup).toContain('aria-label="Clipboard"');
    expect(markup).toContain('data-action="copy-terminal-text"');
    expect(markup).toContain('data-action="paste-terminal-text"');
    expect(markup).toContain('data-lucide="copy"');
    expect(markup).toContain('data-lucide="clipboard-paste"');
    expect(css).not.toContain('__focus-text-size');
    // Hidden while the keyboard is presented: the key bar's Fn row carries the same actions.
    const keyboardUp = String(
      TerminalDrawer({
        ...base,
        focusTextSize: { viewport: base.focusViewport, keyboardVisible: true, columns: 60 },
      }),
    );
    expect(keyboardUp).not.toContain('terminal-drawer__focus-controls');
    expect(keyboardUp).toContain('aria-label="Exit terminal focus"');
  });
  it('HS2-7HPXCY gives a phone rail a Search button that opens the full-screen search bar', () => {
    const drawer = (props: {
      width?: number;
      mobile?: boolean;
      open?: boolean;
      hasQuery?: boolean;
      selectedId?: string;
    }) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          width: props.width ?? 390,
          height: 320,
          fitAcross: 1,
          fitHigh: 1,
          selectedId: props.selectedId ?? 'one',
          mobile: props.mobile ?? true,
          search: {
            model: createSearchFieldModel(),
            open: props.open ?? false,
            count: '3 of 12',
            hasMatches: true,
            countCompact: true,
            hasQuery: props.hasQuery ?? false,
          },
        }),
      );
    const phone = drawer({});
    // A borderless push button with the Search icon, not the collapsible field (HS2-HPDX81's clipping).
    expect(phone).toMatch(
      /data-appearance="borderless"[^>]*data-content="icon"[\s\S]*data-action="open-terminal-focus-search" aria-label="Search Terminal" aria-pressed="false"[\s\S]*data-lucide="search"[\s\S]*terminal-drawer__actions/,
    );
    expect(phone).not.toContain('data-search-field-id="terminal-search"');
    // A search kept after Exit leaves the button pressed, the field still off the rail, and no rail count.
    const kept = drawer({ open: true, hasQuery: true });
    expect(kept).toContain('aria-pressed="true"');
    expect(kept).not.toContain('data-search-field-editor="terminal-search"');
    expect(kept).not.toContain('data-terminal-search-count');
    // Tablets, desktops, and the grid keep their own presentation.
    expect(drawer({ width: 768 })).toContain('data-search-field-id="terminal-search"');
    expect(drawer({ mobile: false })).toContain('data-search-field-id="terminal-search"');
    expect(drawer({ selectedId: 'grid' })).not.toContain('open-terminal-focus-search');
  });
  it('HS2-7HPXCY replaces the full-screen controls with the two-line search bar', () => {
    const viewport = { left: 0, top: 0, width: 390, height: 844 };
    const drawer = (focusSearch: boolean, hasQuery: boolean, hasMatches = true, keyboardVisible = false) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions,
          width: 390,
          height: 844,
          fitAcross: 1,
          fitHigh: 1,
          selectedId: 'one',
          mobile: true,
          focusMode: true,
          focusSearch,
          focusViewport: viewport,
          focusTextSize: {
            viewport,
            keyboardVisible,
            columns: 60,
            keyBar: { modifiers: { ctrl: 'off', alt: 'off', shift: 'off' }, functionRow: false },
          },
          search: {
            model: createSearchFieldModel(),
            open: true,
            count: hasMatches ? '3 of 12' : 'No matches',
            hasMatches,
            hasQuery,
          },
        }),
      );
    // Tap-to-focus full screen: a Search button joins the floating controls (answer 4).
    const plain = drawer(false, false);
    expect(plain).toMatch(
      /terminal-drawer__focus-controls[\s\S]*data-action="open-terminal-focus-search" aria-label="Search Terminal"[\s\S]*aria-label="Clipboard"/,
    );
    expect(plain).not.toContain('data-component="terminal-focus-search"');
    // Search open, nothing typed: line 1 holds a non-collapsible field and Exit; no results line (answer 5).
    const empty = drawer(true, false);
    expect(empty).toMatch(
      /data-component="terminal-focus-search"[\s\S]*aria-label="Terminal Search"[\s\S]*data-content="search"[\s\S]*data-search-field-editor="terminal-search"[\s\S]*data-action="exit-terminal-focus-mode"[\s\S]*data-lucide="minimize-2"[\s\S]*<span>Exit<\/span>/,
    );
    expect(empty).not.toContain('data-collapsible="true"');
    expect(empty).not.toContain('Terminal Search Results');
    expect(empty).toContain('data-terminal-focus-search-status=""></span>');
    // The search bar replaces the floating controls, the Exit pill, and the key bar.
    expect(empty).not.toContain('terminal-drawer__focus-controls');
    expect(empty).not.toContain('Terminal Focus Exit');
    expect(drawer(true, false, true, true)).not.toContain('terminal-key-bar');
    // With a query: the count and Previous and Next (variant A), announced politely.
    const matches = drawer(true, true);
    expect(matches).toMatch(
      /aria-label="Terminal Search Results"[\s\S]*3 of 12[\s\S]*data-action="previous-terminal-search-match"[^>]*aria-label="Previous Match"[\s\S]*data-lucide="chevron-up"[\s\S]*data-action="next-terminal-search-match"[^>]*aria-label="Next Match"[\s\S]*data-lucide="chevron-down"/,
    );
    expect(matches).not.toMatch(/-terminal-search-match"[^>]*disabled/);
    expect(matches).toContain('data-terminal-focus-search-status="">3 of 12</span>');
    // No matches: the steps are disabled.
    const none = drawer(true, true, false);
    expect(none).toContain('No matches');
    expect(none).toMatch(/data-action="previous-terminal-search-match"[^>]*disabled/);
    expect(none).toMatch(/data-action="next-terminal-search-match"[^>]*disabled/);
  });
  it('keeps project-drawer visibility local and offers no grouping controls', () => {
    const markup = render();
    expect(markup).not.toContain('aria-label="Manage workspace visibility"');
    expect(markup).not.toContain('name="terminal-visibility-group"');
    expect(markup).not.toContain('data-visibility-scope');
  });
  it('uses available width for drawer grid levels above fit one', () => {
    const markup = render();
    expect(markup).toContain('--terminal-tile-width:432px');
    expect(markup).toContain('--terminal-tile-height:312px');
  });
  it('uses one horizontal row at fit one and row-major wrapping above it', () => {
    const css = readFileSync(resolve(import.meta.dirname, 'terminal-dashboard.css'), 'utf8');
    expect(css).toMatchSource(/data-basis="high"\] \{[^}]*grid-template-columns: repeat\(auto-fill/);
    expect(css).toMatchSource(/data-basis="high"\]\[data-fit="1"\] \{[^}]*grid-auto-flow: column/);
  });

  it('names the AI shell for a single provider and nests several behind a default (HS2-3HT4PA)', () => {
    const codex = { id: 'codex', name: 'Codex' },
      claude = { id: 'claude', name: 'Claude' },
      drawer = (aiProviders: (typeof codex)[], defaultAiProvider?: string) =>
        String(
          TerminalDrawer({
            projectId: 'project',
            projectName: 'Project',
            sessions,
            width: 900,
            height: 320,
            fitAcross: 2,
            fitHigh: 2,
            selectedId: 'grid',
            aiProviders,
            defaultAiProvider,
          }),
        );
    // No provider discovered yet: the generic entry, launching the project default.
    expect(aiShellMenuItem([])).toMatchObject({ label: 'AI shell', attributes: { 'data-item-id': 'ai-shell' } });
    const single = drawer([claude], 'claude');
    expect(single).toContain('Claude shell');
    expect(single).not.toContain('>AI shell<');
    expect(single).not.toContain('data-provider=');
    expect(aiShellMenuItem([claude])).not.toHaveProperty('submenu');
    // A stale default naming an uninstalled tool still launches the only installed provider.
    expect(aiShellMenuItem([claude], 'codex')).toMatchObject({
      label: 'Claude shell',
      attributes: { 'data-item-id': 'ai-shell', 'data-provider': 'claude' },
    });
    // Several providers: a parent item with Default (<effective provider>), a divider, then each provider.
    const several = aiShellMenuItem([codex, claude], 'claude');
    expect(several).toMatchObject({ label: 'AI shell', attributes: { 'data-item-id': 'ai-shell-providers' } });
    expect(several).not.toHaveProperty('action');
    const submenu = 'submenu' in several ? (several.submenu ?? []) : [];
    expect(
      submenu.map((entry) =>
        entry.kind === 'divider' ? '---' : entry.kind === 'heading' ? entry.label : [entry.label, entry.attributes],
      ),
    ).toEqual([
      ['Default (Claude)', { 'data-item-id': 'ai-shell' }],
      '---',
      ['Codex', { 'data-item-id': 'ai-shell', 'data-provider': 'codex' }],
      ['Claude', { 'data-item-id': 'ai-shell', 'data-provider': 'claude' }],
    ]);
    // An unknown default falls back to the first provider's name; every actionable entry carries an icon.
    const fallback = aiShellMenuItem([codex, claude], 'gone');
    expect('submenu' in fallback && fallback.submenu?.[0]).toMatchObject({ label: 'Default (Codex)' });
    for (const entry of submenu)
      if (entry.kind !== 'divider' && entry.kind !== 'heading') expect(entry.icon).toBeTruthy();
    const markup = drawer([codex, claude], 'codex');
    expect(markup).toContain('Default (Codex)');
    expect(markup).toContain('data-provider="claude"');
  });
});

describe('halted AI sessions (HS2-HJ4D1H)', () => {
  const halt = {
    error_type: 'overloaded',
    message: 'Selected model is at capacity. Please try a different model.',
    agent: 'claude',
    at: '2026-10-05T08:00:00Z',
  };
  it('marks a halted terminal tab with the error, outranking busy, and clears with the halt', () => {
    const markup = (busy: boolean, withHalt: boolean) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions: [{ ...defined(sessions[0]), busy, ...(withHalt ? { halt } : {}) }],
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'grid',
        }),
      );
    const halted = markup(true, true);
    expect(halted).toContain('class="terminal-drawer__halt"');
    expect(halted).toContain(`<title>Stopped: ${halt.message}</title>`);
    expect(halted).toContain('data-lucide="triangle-alert"');
    expect(halted).not.toContain('terminal-drawer__busy-dot');
    const resumed = markup(true, false);
    expect(resumed).not.toContain('terminal-drawer__halt');
    expect(resumed).toContain('terminal-drawer__busy-dot');
  });
});

describe('an orchestrator session waiting on its tool (HS2-G2X7RT)', () => {
  const orchestrator = {
    checkout_id: 'checkout',
    operation_id: 'op-1',
    project: 'Release train',
    owner: 'orchestrator' as const,
    paused: false,
  };
  const markup = (session: Partial<TerminalDashboardSession>) =>
    String(
      TerminalDrawer({
        projectId: 'project',
        projectName: 'Project',
        sessions: [{ ...defined(sessions[0]), kind: 'ai', busy: false, orchestrator, ...session }],
        width: 900,
        height: 320,
        fitAcross: 2,
        fitHigh: 2,
        selectedId: 'grid',
      }),
    );
  it('marks the tab while its tool has not reported its start, and clears once it has', () => {
    const waiting = markup({ tool_ready: false });
    expect(waiting).toContain('class="terminal-drawer__tool-waiting"');
    expect(waiting).toContain('data-lucide="hand"');
    expect(waiting).toContain('<title>Waiting for an answer in this terminal</title>');
    for (const ready of [markup({ tool_ready: true }), markup({}), markup({ tool_ready: false, alive: false })]) {
      expect(ready).not.toContain('terminal-drawer__tool-waiting');
    }
  });
  it('yields to a halt, which also waits on the person', () => {
    const halted = markup({
      tool_ready: false,
      halt: { error_type: 'overloaded', message: 'Synthetic halt', agent: 'claude', at: '2026-11-24T00:00:00Z' },
    });
    expect(halted).toContain('terminal-drawer__halt');
    expect(halted).not.toContain('terminal-drawer__tool-waiting');
  });
});

describe('AI connection to Hot Sheet (HS2-EV1XK3)', () => {
  const markup = (session: Partial<TerminalDashboardSession>) =>
    String(
      TerminalDrawer({
        projectId: 'project',
        projectName: 'Project',
        sessions: [{ ...defined(sessions[0]), ...session }],
        width: 900,
        height: 320,
        fitAcross: 2,
        fitHigh: 2,
        selectedId: 'grid',
      }),
    );
  it('marks connected and unconnected AI tabs beside busy, and nothing for an unknown state', () => {
    const connected = markup({
      busy: true,
      tool: 'codex',
      aiConnection: 'connected',
      ai_connection: { agent: 'codex', at: '2026-10-05T08:00:00Z' },
    });
    expect(connected).toContain('data-ai-connection="connected"');
    expect(connected).toContain('data-lucide="plug"');
    expect(connected).toContain('Codex is connected to Hot Sheet');
    expect(connected).toContain('terminal-drawer__busy-dot');
    const missing = markup({ busy: false, kind: 'ai', tool: 'codex', aiConnection: 'missing' });
    expect(missing).toContain('data-ai-connection="missing"');
    expect(missing).toContain('data-lucide="unplug"');
    expect(missing).toContain('Run /hooks in Codex');
    expect(missing).not.toContain('terminal-drawer__busy-dot');
    // HS2-670ADP: hooks without hotsheet-mcp are not fully connected; HS2-YHQM67: their permission
    // prompts still reach Hot Sheet, so the tab keeps a connected plug in the warning tone.
    const mcpMissing = markup({
      busy: false,
      tool: 'claude',
      aiConnection: 'mcp_missing',
      ai_connection: { agent: 'claude', at: '2026-10-05T08:00:00Z' },
      mcp_connected: false,
    });
    expect(mcpMissing).toContain('data-ai-connection="mcp_missing"');
    expect(mcpMissing).toContain('data-lucide="plug"');
    expect(mcpMissing).not.toContain('data-lucide="unplug"');
    expect(mcpMissing).toContain('Claude is not fully connected to Hot Sheet: MCP not connected.');
    const plain = markup({ busy: false });
    expect(plain).not.toContain('terminal-drawer__status');
    expect(plain).not.toContain('data-ai-connection');
  });
  it('marks only the primary session with the energised plug and names its role (HS2-YHQM67)', () => {
    const tabs = (primary: boolean[]) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions: primary.map((feedback_primary, index) => ({
            ...defined(sessions[0]),
            id: `claude-${index + 1}`,
            title: `Claude ${index + 1}`,
            tool: 'claude',
            busy: false,
            aiConnection: 'connected' as const,
            ai_connection: { agent: 'claude', at: '2026-10-05T08:00:00Z' },
            feedback_primary,
          })),
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'grid',
        }),
      );
    // Two connected terminals: both connected, only the first is primary. Each terminal renders as
    // a drawer tab and as a grid tile, so every mark appears twice per terminal.
    const both = tabs([true, false]);
    const count = (pattern: RegExp) => both.match(pattern)?.length ?? 0;
    expect(count(/data-ai-connection="connected"/g)).toBe(4);
    expect(count(/data-ai-primary="true"/g)).toBe(2);
    // HS2-1WFGX1: every connected session shows the plug; the primary adds a heart beside it.
    expect(count(/data-lucide="heart"/g)).toBe(2);
    expect(count(/data-lucide="plug"/g)).toBe(4);
    expect(both).not.toContain('data-lucide="unplug"');
    expect(both).toContain('Primary session: feedback notifications for this project are sent here.');
    // The primary closed and the server promoted the remaining terminal.
    const promoted = tabs([true]);
    expect(promoted).toContain('data-ai-primary="true"');
    expect(promoted).toContain('data-lucide="heart"');
    // No primary (for example no push-capable session): every connected tab is a plain plug.
    const none = tabs([false, false]);
    expect(none).not.toContain('data-ai-primary');
    expect(none).not.toContain('data-lucide="heart"');
    expect(none).not.toContain('Primary session');
  });
  it('lets a halt outrank the connection state', () => {
    const halted = markup({
      aiConnection: 'connected',
      halt: { error_type: 'overloaded', message: 'At capacity', at: '2026-10-05T08:00:00Z' },
    });
    expect(halted).toContain('terminal-drawer__halt');
    expect(halted).not.toContain('data-ai-connection');
  });
});

describe('TerminalDrawer chat permission indicator (HS2-NHRDMW)', () => {
  it('shows the active permission mode on the chat tab, as a warning for a risky mode', () => {
    const draw = (permissionMode?: { label: string; warning?: string }, error?: string) =>
      String(
        TerminalDrawer({
          projectId: 'project',
          projectName: 'Project',
          sessions: [],
          chatTabs: [
            { id: 'chat:one', name: 'Claude chat', tool: 'Claude', content: '' as never, permissionMode, error },
          ],
          width: 900,
          height: 320,
          fitAcross: 2,
          fitHigh: 2,
          selectedId: 'chat:one',
        }),
      );
    const safe = draw({ label: 'Accept edits' });
    expect(safe).toContain('aria-label="Permissions: Accept edits"');
    expect(safe).toContain('data-permission-warning="false"');
    const risky = draw({ label: 'Bypass permissions', warning: 'Runs everything.' });
    expect(risky).toContain('data-permission-warning="true"');
    expect(risky).toContain('<title>Permissions: Bypass permissions. Runs everything.</title>');
    // A stopped chat's error takes the trailing slot; no mode means no indicator.
    expect(draw({ label: 'Accept edits' }, 'Model at capacity')).not.toContain('Permissions:');
    expect(draw()).not.toContain('terminal-drawer__permission-mode');
  });
});

describe('HS2-P14MCB phone focus mode stays out of the status bar', () => {
  it('starts the focused drawer below and inside the top and side safe areas', () => {
    const css = readFileSync(new URL('./terminal-drawer.css', import.meta.url), 'utf8');
    const rule = /\.terminal-drawer\[data-focus-mode='true'\] \{([^}]*)\}/u.exec(css)?.[1] ?? '';
    expect(rule).toContain('top: calc(var(--terminal-focus-top) + env(safe-area-inset-top));');
    expect(rule).toContain('left: calc(var(--terminal-focus-left) + env(safe-area-inset-left));');
    expect(rule).toContain(
      'width: calc(var(--terminal-focus-width) - env(safe-area-inset-left) - env(safe-area-inset-right));',
    );
    expect(rule).toContain('height: calc(var(--terminal-focus-height) - env(safe-area-inset-top));');
    // No padding on the root: the rail already pads its own content (Kerf analyzer KUI-L004).
    expect(rule).not.toContain('padding');
  });
});
