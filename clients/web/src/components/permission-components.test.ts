import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { describe, expect, it, vi } from 'vitest';

import {
  type PermissionHistoryItem,
  type PermissionItem,
  type PermissionRule,
  permissionRuleKey,
} from '../permission-notifications';
import { defined } from '../test-defined';
import { TOP_LAYER_DISMISS_ATTRIBUTE, TOP_LAYER_OVERLAY_ATTRIBUTE } from '../top-layer-overlay';
import { NotificationCenter } from './notification-center';
import { NotificationNavigation } from './notification-navigation';
import { NotificationsPausedBanner } from './notifications-paused-banner';
import {
  changeRememberedPermissionPatternKind,
  insertRememberedPermissionPlaceholder,
  PermissionRequestCard,
  rememberedPermissionPreview,
  reviewedPermissionPattern,
  setRememberedPermissionPattern,
  setRememberedPermissionPreview,
  toggleRememberedPermissionSuggestion,
  updatePermissionCountdownText,
} from './permission-request-card';
import { PermissionRequestPopup } from './permission-request-popup';
import { PERMISSION_RULE_BATCH_SIZE, permissionRulesList, PermissionRulesSettings } from './permission-rules-settings';

const pending: PermissionItem = {
  id: 7,
  project: 'checkout:project',
  connection: 'claude-main',
  tool: 'Bash',
  action: 'npm run test\nnpm run lint',
  always_allow_supported: true,
  key: 'project:7',
  projectId: 'project',
  projectName: 'Hot Sheet 2',
  projectRoot: '/projects/hot-sheet-2',
  agent: 'Claude',
  role: 'main worker',
  receivedAt: 10,
  ignored: false,
};
const history: PermissionHistoryItem = { ...pending, decision: 'external', resolvedAt: 20 };

describe('permission presentation components', () => {
  it('renders the complete always-allow decision set and scoped action contract', () => {
    vi.spyOn(Date, 'now').mockReturnValue(10);
    const markup = String(
      PermissionRequestCard({
        item: pending,
        countdown: '0:13',
        explanation: 'The project test suite needs a local process.',
      }),
    );
    expect(markup).toContain('Wants permission to run a command');
    expect(markup).toContain('Hot Sheet 2');
    // The project pill is a truncating Kerf Badge with its name as the tooltip (HS2-B0B28R).
    expect(markup).toMatch(
      /class="notification-card__project"><span[^>]*data-component="badge"[^>]*data-truncate[^>]*title="Hot Sheet 2"|class="notification-card__project"><span[^>]*title="Hot Sheet 2"[^>]*data-truncate/,
    );
    expect(markup).toContain('npm run test\nnpm run lint');
    expect(markup).toContain('Ignore');
    expect(markup).toContain('Deny');
    expect(markup).toContain('Always Allow');
    expect(markup).toContain('Allow Once');
    expect(markup).toContain('aria-label="Allow duration"');
    expect(markup).toContain('data-tone="danger"');
    expect(markup).toContain('permission-request-card__utilities');
    expect(markup).toContain('data-scope="always"');
    expect(markup).toContain('Auto-allow in');
    expect(markup).toContain('aria-label="Stop auto-allow Countdown"');
    expect(markup).toContain('title="Stop auto-allow countdown for this request"');
    expect(markup).toContain('data-lucide="pause"');
    expect(readFileSync(resolve(import.meta.dirname, 'permission-request-card.css'), 'utf8')).toContainSource(
      '.permission-request-card__timer strong { margin-left: .3em; }',
    );
  });

  it('uses only the first action line as an edit target', () => {
    const markup = String(
      PermissionRequestCard({ item: { ...pending, tool: 'Edit', action: '/tmp/file.ts\nA detailed patch summary' } }),
    );
    expect(markup).toContain('Wants permission to edit /tmp/file.ts</strong>');
    expect(markup).not.toContain('edit /tmp/file.ts\nA detailed');
  });

  it('omits the details box when the permission action is empty', () => {
    const markup = String(PermissionRequestCard({ item: { ...pending, tool: 'ToolSearch', action: '  \n ' } }));
    expect(markup).toContain('Wants permission to use ToolSearch');
    expect(markup).not.toContain('notification-card__details');
  });

  it('labels automatic denial explicitly', () => {
    const markup = String(PermissionRequestCard({ item: pending, countdown: '0:13', countdownAction: 'deny' }));
    expect(markup).toContain('Auto-deny in');
    expect(markup).toContain('aria-label="Stop auto-deny Countdown"');
  });

  it('updates only the matching countdown text and skips unchanged or absent output', () => {
    const output = { textContent: '0:13' };
    const matching = { dataset: { permissionCountdownKey: 'project:7' }, querySelector: () => output };
    const other = { dataset: { permissionCountdownKey: 'project:8' }, querySelector: () => ({ textContent: '1:00' }) };
    const root = { querySelectorAll: () => [other, matching] } as unknown as ParentNode;
    expect(updatePermissionCountdownText(root, 'project:7', '0:12')).toBe(true);
    expect(output.textContent).toBe('0:12');
    expect(updatePermissionCountdownText(root, 'project:7', '0:12')).toBe(false);
    expect(updatePermissionCountdownText(root, 'missing', '0:10')).toBe(false);
  });

  it('removes always scope when unsupported and exposes popup semantics', () => {
    const markup = String(PermissionRequestPopup({ item: { ...pending, always_allow_supported: false } }));
    expect(markup).toContain('aria-label="Permission Request"');
    expect(markup).toContain('>Allow</span></button>');
    expect(markup).not.toContain('Always Allow');
  });

  it('lifts only the shell popup into the top layer as a manual popover (HS2-ZESCM2)', () => {
    const inline = String(PermissionRequestPopup({ item: pending })),
      top = String(PermissionRequestPopup({ item: pending, layer: 'top' }));
    expect(inline).toContain('data-layer="inline"');
    expect(inline).not.toContain('popover=');
    expect(inline).not.toContain(TOP_LAYER_OVERLAY_ATTRIBUTE);
    expect(top).toContain('data-layer="top"');
    expect(top).toContain('data-elevation="popup-contained"');
    expect(inline).toContain('data-elevation="popup"');
    expect(top).toContain('popover="manual"');
    // Both attributes the shared watcher (`openTopLayerOverlays`) selects on, so it calls showPopover().
    expect(top).toContain(TOP_LAYER_OVERLAY_ATTRIBUTE);
    expect(top).toContain('Allow Once');
    // A `<dialog>`, so the watcher can lift it with showModal() above an open modal dialog, focusing the
    // popup itself rather than a decision button (HS2-MAE27T); the other layers stay `<aside>`.
    expect(top).toMatch(/^<dialog [^>]*tabindex="-1"/);
    expect(inline).toMatch(/^<aside /);
    // Escape activates the popup's client-only Ignore while it is lifted above a modal (HS2-S8K9BG).
    expect(top).toMatch(new RegExp(`<button [^>]*${TOP_LAYER_DISMISS_ATTRIBUTE}[^>]*>[\\s\\S]*?Ignore`));
    // The in-flow layer is how the AI Conversation's foreground places its copy without restyling it (HS2-M2W2DP).
    const flow = String(PermissionRequestPopup({ item: pending, layer: 'flow' }));
    expect(flow).toContain('data-layer="flow"');
    expect(flow).not.toContain('popover=');
    // The popup's placement rules live in its own stylesheet (HS2-MYCPKZ).
    const css = readFileSync(resolve(import.meta.dirname, 'permission-request-popup.css'), 'utf8');
    expect(css).toMatchSource(
      /\.permission-request-popup\[data-layer='flow'\] \{[^}]*position:relative;[^}]*inset:auto;[^}]*width:min\(remify\(704px\), 100%\);[^}]*pointer-events:auto/,
    );
    // The phone placement is for the corner-anchored layers only, so it never offsets the in-flow copy
    // inside its host (HS2-SH3DR7).
    expect(css).toContain(
      "  .permission-request-popup[data-layer='inline'],\n  .permission-request-popup[data-layer='top'] {",
    );
    expect(css).toContain('@supports (position-anchor: --app-shell-main)');
    expect(css).toMatchSource(
      /\.permission-request-popup\[data-layer='top'\] \{[^}]*max-width:none;[^}]*border-radius:remify\(16px\);[^}]*box-shadow:var\(--wa-shadow-l\);[^}]*transition:none;/,
    );
    expect(readFileSync(resolve(import.meta.dirname, 'notification-card.css'), 'utf8')).toMatchSource(
      /\.notification-card\[data-elevation='popup-contained'\] \{[^}]*border-color:var\(--wa-color-neutral-border-loud\);[^}]*box-shadow:none;/,
    );
    expect(css).toMatchSource(/\.permission-request-popup\[data-layer='top'\]\[open\] \{\s*display:block;/);
    expect(css).toMatchSource(/\.permission-request-popup\[data-layer='top'\]::backdrop \{\s*background:transparent;/);
    expect(css).toContain('position-anchor: --app-shell-main;');
    expect(readFileSync(resolve(import.meta.dirname, 'app-shell.css'), 'utf8')).toContain(
      'anchor-name: --app-shell-main;',
    );
    // Above phone widths it opens 8px below the work area, clear of the strip and page header, and
    // keeps 56px below a main column without one (the UX demo stage) (HS2-P2TP1P).
    expect(css).toContain(
      'top: max(calc(anchor(top, 0px) + remify(56px)), calc(anchor(--app-shell-work-area top, 0px) + remify(8px)));',
    );
    expect(css).toMatchSource(/bottom:calc\(env\(safe-area-inset-bottom\) \+ remify\(8px\)\);[^}]*max-height:stretch;/);
    expect(readFileSync(resolve(import.meta.dirname, 'app-shell.css'), 'utf8')).toMatchSource(
      /\.app-shell__work-area \{[^}]*anchor-name:--app-shell-work-area;/,
    );
  });

  it('restores a failed decision as an actionable popup with its communication error', () => {
    const markup = String(
      PermissionRequestPopup({
        item: pending,
        state: 'failed',
        error: 'Could not send the permission decision. Bridge unavailable.',
      }),
    );
    expect(markup).toContain('data-state="failed"');
    expect(markup).toContain('role="alert"');
    expect(markup).toContain('Could not send the permission decision. Bridge unavailable.');
    expect(markup).not.toContain(
      'data-action="resolve-permission" data-decision="deny" data-scope="once" data-request-key="project:7" disabled',
    );
  });

  it('renders the selected notification slice without hiding external decisions', () => {
    const allowed: PermissionHistoryItem = {
      ...pending,
      key: 'project:8',
      id: 8,
      decision: 'allow',
      scope: 'once',
      resolvedAt: 30,
    };
    const markup = String(
      NotificationCenter({ pending: [pending], history: [allowed, history], countdowns: { 'project:7': '1:00' } }),
    );
    expect(markup).toContain('allowed permission');
    expect(markup).toContain('Decision made outside Hot Sheet');
    expect(markup).toContain('1:00');
  });

  it('marks responded list items for footer-equivalent bottom padding even without details or actions', () => {
    const resolvedWithoutAction: PermissionHistoryItem = { ...history, tool: 'ToolSearch', action: '' };
    const markup = String(PermissionRequestCard({ item: resolvedWithoutAction }));
    const css = readFileSync(resolve(import.meta.dirname, 'notification-card.css'), 'utf8');
    expect(markup).toContain('data-resolved="true"');
    expect(markup).toContain('data-elevation="flat"');
    expect(markup).toContain('ToolSearch: Decision made outside Hot Sheet');
    expect(markup).not.toContain('notification-card__details');
    expect(markup).not.toContain('notification-card__footer');
    // The shared NotificationCard keeps the footer's bottom inset on a card without a footer (HS2-XS71FB).
    expect(css).toMatchSource(
      /\.notification-card > :last-child:not\(\.notification-card__footer\)[^{]*\{[^}]*margin-bottom: remify\(16px\)/,
    );
  });

  it('uses the same canonical card gap within and between pending/history groups (HS2-D38KZF)', () => {
    const markup = String(NotificationCenter({ pending: [pending], history: [history] }));
    // Preserve the established 12px notification rhythm within and between groups.
    expect(markup.match(/data-component="list"/g)).toHaveLength(3);
    expect(markup.indexOf('data-state="pending"')).toBeLessThan(markup.indexOf('data-state="external"'));
  });

  it('renders explicit empty states', () => {
    const markup = String(NotificationCenter({ pending: [], history: [], title: 'Pending' }));
    expect(markup).toContain('No requests need your attention.');
    expect(String(NotificationCenter({ pending: [], history: [], title: 'Last 7 Days' }))).toContain(
      'No notification history in last 7 days.',
    );
  });

  it('pads as a page by default and drops its inset where a host already insets it (HS2-8FS5BJ)', () => {
    expect(String(NotificationCenter({ pending: [], history: [] }))).toContain(
      'class="notification-center" data-component="notification-center" data-inset="page"',
    );
    expect(String(NotificationCenter({ pending: [], history: [], inset: 'flush' }))).toContain(
      'class="notification-center" data-component="notification-center" data-inset="flush"',
    );
    expect(String(NotificationCenter({ pending: [], history: [] }))).toContain('data-control-insets="trbl"');
    expect(String(NotificationCenter({ pending: [], history: [], inset: 'flush' }))).not.toContain(
      'data-control-insets',
    );
    // The ticket rail asks for the flush inset instead of restyling the center from its stylesheet.
    expect(readFileSync(resolve(import.meta.dirname, 'terminal-ticket-rail.css'), 'utf8')).not.toContain(
      'notification-center',
    );
  });

  it('offers the three notification views with counts and current state', () => {
    const markup = String(
      NotificationNavigation({ selected: 'day', counts: { pending: 2, day: 3, week: 5 }, collapseControl: true }),
    );
    expect(markup).toContain('data-component="pane"');
    expect(markup).toContain('class="kui-text" data-component="text"');
    expect(markup).toContain('data-font="default" data-border="none">Notifications</h2>');
    // The Pane's scrolling content is the navigation landmark (HS2-RWGQWN).
    expect(markup).toContain('<nav class="kui-pane__content kui-content" aria-label="Notification views">');
    expect(markup).toContain('data-component="list"');
    expect(markup).not.toContain('divider-sides');
    for (const label of ['Pending', 'Last 24 Hours', 'Last 7 Days']) expect(markup).toContain(label);
    expect(markup.match(/notification-navigation__count/g)).toHaveLength(3);
    // Pending notifications take the danger Badge tone, matching ViewNavigation's attention counts.
    expect(markup).toMatch(/notification-navigation__count" data-component="badge" data-tone="danger"[^>]*>2<\/span>/);
    expect(markup).toContain('data-item-id="day"');
    expect(markup).toContain('aria-current="page"');
    expect(String(NotificationNavigation({ selected: 'pending', counts: { pending: 0, day: 0, week: 0 } }))).toMatch(
      /data-tone="neutral"[^>]*>0<\/span>/,
    );
  });
});

describe('HS2-K99RB5 setup refresh permission requests', () => {
  const refresh: PermissionItem = {
    ...pending,
    id: 12,
    key: 'app:12',
    project: 'checkout:app',
    connection: 'setup-refresh:app',
    tool: 'Hot Sheet',
    action: 'Update 2 generated AI tool files',
    always_allow_supported: false,
    requester: 'setup_refresh',
    setup_refresh: { checkout_id: 'app', project_label: 'App', files: ['AGENTS.md', 'CLAUDE.md'], fingerprint: 'abc' },
    agent: 'Hot Sheet',
    role: 'AI tool setup',
  };

  it('names Hot Sheet and every file, and offers only Allow and Deny', () => {
    vi.spyOn(Date, 'now').mockReturnValue(10);
    const markup = String(PermissionRequestCard({ item: refresh, presentation: 'popup' }));
    expect(markup).toContain('Hot Sheet: Update 2 generated AI tool files');
    expect(markup).toContain('AI tool setup');
    expect(markup).toContain('AGENTS.md\nCLAUDE.md');
    expect(markup).not.toContain('Allow This AI Session');
    expect(markup).not.toContain('Always Allow');
    expect(markup).not.toContain('data-scope="chat"');
    expect(markup).toContain('data-allow-count="1"');
    expect(markup).toContain('>Allow<');
    expect(markup).toContain('data-decision="deny"');
    expect(markup).not.toContain('Wants permission to use Hot Sheet');
  });

  it('records the answer in history', () => {
    const history: PermissionHistoryItem = { ...refresh, decision: 'deny', scope: 'once', resolvedAt: 20 };
    const markup = String(PermissionRequestCard({ item: history }));
    expect(markup).toContain('Hot Sheet: denied permission');
    expect(markup).not.toContain('data-decision=');
  });
});

describe('orchestrator permission requests (HS2-XHQ1EH)', () => {
  const ask = {
    request_id: '01ARZ3NDEKTSV4RRFFQ69G5FAV',
    owner_checkout_id: 'launch',
    owner_label: 'Launch',
    target_id: '01ARZ3NDEKTSV4RRFFQ69G5FAZ',
    target_label: 'API',
    action: 'session_start',
    tool: 'codex',
    operation_id: 'sched-start-step',
  };
  const orchestrated: PermissionItem = {
    ...pending,
    id: 9,
    key: 'launch:9',
    project: 'checkout:launch',
    connection: 'orchestrator:launch',
    tool: 'Orchestrator',
    action: 'Start a codex session in API',
    requester: 'orchestrator',
    orchestrator: ask,
    agent: 'Orchestrator',
    role: 'Launch orchestration',
  };

  it('heads the card with the orchestrator and target project and offers no AI-session scope', () => {
    vi.spyOn(Date, 'now').mockReturnValue(10);
    const markup = String(PermissionRequestCard({ item: orchestrated, presentation: 'popup' }));
    expect(markup).toContain('Orchestrator: Start a codex session in API');
    expect(markup).toContain('Launch orchestration');
    expect(markup).toContain('Target project: API · Tool: codex');
    expect(markup).not.toContain('Allow This AI Session');
    expect(markup).not.toContain('data-scope="chat"');
    expect(markup).toContain('Always Allow');
    expect(markup).toContain('Allow Once');
    expect(markup).toContain('Deny');
    expect(markup).toContain('data-allow-count="2"');
    expect(markup).not.toContain('Wants permission to use Orchestrator');
  });

  it('HS2-DBQSWB lets only the request Show Request opened take focus in Pending, never as a Tab stop', () => {
    const other: PermissionItem = { ...orchestrated, id: 10, key: 'launch:10' };
    const markup = String(NotificationCenter({ pending: [orchestrated, other], history: [], targeted: 'launch:9' }));
    const cards = markup.split('<article').slice(1);
    expect(cards).toHaveLength(2);
    expect(cards[0]).toContain('data-request-key="launch:9"');
    expect(cards[0]).toContain('data-targeted="true"');
    expect(cards[0]).toContain('tabindex="-1"');
    expect(cards[1]).not.toContain('data-targeted');
    expect(cards[1]).not.toContain('tabindex');
    // Without a target, or with one no longer pending, no card is focusable.
    expect(String(NotificationCenter({ pending: [orchestrated], history: [] }))).not.toContain('tabindex');
    expect(String(NotificationCenter({ pending: [orchestrated], history: [], targeted: 'launch:99' }))).not.toContain(
      'data-targeted',
    );
    // The ring shows only while the card has focus.
    const css = readFileSync(resolve(import.meta.dirname, 'notification-card.css'), 'utf8');
    expect(css).toContain(".notification-card[data-targeted='true']:focus {");
  });

  it('offers only Allow Once for a request asked each time', () => {
    const each = {
      ...orchestrated,
      always_allow_supported: false,
      orchestrator: { ...ask, action: 'deployments_run', tool: undefined, each_time: true },
    };
    const markup = String(PermissionRequestCard({ item: each }));
    expect(markup).not.toContain('Always Allow');
    expect(markup).toContain('data-allow-count="1"');
    expect(markup).toContain('>Allow<');
    expect(markup).toContain('Target project: API');
    expect(markup).not.toContain('Tool:');
  });

  it('reviews the remembered rule by orchestrator, target and lifetime, never a match pattern', () => {
    setRememberedPermissionPreview(orchestrated.key, 'always', orchestrated.action);
    const markup = String(PermissionRequestCard({ item: orchestrated }));
    setRememberedPermissionPreview(orchestrated.key);
    expect(markup).toContain('Review the rule to remember');
    expect(markup).toContain('The orchestrator of Launch, in API');
    expect(markup).toContain('Orchestration project: Launch');
    expect(markup).toContain('Persistent, until revoked');
    expect(markup).toContain('Confirm Always Allow');
    expect(markup).not.toContain('Permission rule type');
    expect(markup).not.toContain('All AI sessions');
    expect(markup).toContain('data-rule-confirmed="true"');
  });

  it('names the target project and the orchestrator in the remembered rule row', () => {
    const rule: PermissionRule = {
      project: 'checkout:launch',
      tool: 'Orchestrator',
      action: 'orchestrator:01ARZ3NDEKTSV4RRFFQ69G5FB0',
      exact_action: 'Start a codex session in API',
      match_type: 'exact',
      description: 'Start a codex session in API',
      decision: 'allow',
      scope: 'always',
      orchestrator: {
        rule_id: '01ARZ3NDEKTSV4RRFFQ69G5FB0',
        owner_checkout_id: 'launch',
        owner_label: 'Launch',
        target_id: ask.target_id,
        target_label: 'API',
        action: 'session_start',
        tool: 'codex',
      },
    };
    const owner = { id: 'launch', name: 'Launch', root: '/code/launch' };
    for (const props of [
      { rules: [rule], owner },
      { rules: [rule], owner, dialog: { query: '', visibleCount: 100 } },
    ]) {
      const markup = String(PermissionRulesSettings(props));
      expect(markup).toContain('Start a codex session in API');
      expect(markup).toContain('Applies to: The orchestrator of Launch');
      expect(markup).toContain('Target project: API');
      expect(markup).not.toContain('All AI sessions');
      expect(markup).not.toContain('Code project: Launch');
      // HS2-7NGC69: a sentence in body type, never code type.
      expect(markup).not.toMatch(/<code class="permission-rules-settings__command">Start a codex session/u);
      // HS2-AY0XPM: the sentence is shown in full, with nothing to expand.
      expect(markup).not.toContain('Expand action');
    }
    expect(permissionRulesList([rule], 'orchestrator of launch', 100, undefined, owner).rows).toEqual([rule]);
    // HS2-7NGC69: a command rule keeps code type.
    const command = String(
      PermissionRulesSettings({
        rules: [
          { project: '/p', tool: 'Bash', action: 'x', exact_action: 'npm test', decision: 'allow', scope: 'always' },
        ],
      }),
    );
    expect(command).toMatch(/<code class="permission-rules-settings__command">npm test/u);
    expect(command).toContain('Expand action');
    // HS2-4K43DK: a locked vault keeps the orchestrator rows listed below the locked notice.
    const locked = String(PermissionRulesSettings({ rules: [rule], owner, locked: true }));
    expect(locked).toContain('Remembered Answers Locked');
    expect(locked).toContain('The orchestrator answers below are stored separately and still apply.');
    expect(locked).toContain('Start a codex session in API');
    // HS2-KEMJYW: the orchestrator rows stay selectable for the selection menu.
    expect(locked).toContain('data-settings-page="permissions"');
    expect(locked).not.toContain('No Remembered Answers');
    const empty = String(PermissionRulesSettings({ rules: [], owner, locked: true }));
    expect(empty).toContain('Remembered Answers Locked');
    expect(empty).not.toContain('still apply');
    expect(empty).not.toContain('No Remembered Answers');
  });
});

describe('recent remembered answers (HS2-16XPHH)', () => {
  const rules: PermissionRule[] = Array.from({ length: 12 }, (_, index) => ({
    project: '/p',
    tool: index % 2 ? 'WebFetch' : 'Bash',
    action: `hmac-sha256:v2:${'a'.repeat(16)}:${'0'.repeat(56)}${index.toString().padStart(8, '0')}`,
    exact_action: `command-${index.toString().padStart(8, '0')}`,
    decision: index % 2 ? 'deny' : 'allow',
    scope: index % 2 ? 'session' : 'always',
  }));

  it('offers a list-only Retry beside the status after a failed refresh, never while locked (HS2-9YVX6Q)', () => {
    const message = 'The list could not be refreshed. status 500';
    const retry = /<button class="kui-button"[^>]*data-action="retry-permission-rules"[^>]*>[^]*?<\/button>/u;
    const preview = String(PermissionRulesSettings({ rules, message, refreshFailed: true }));
    expect(preview).toContain(message);
    expect(preview.match(retry)?.[0]).toMatch(/data-lucide="refresh-cw"[^]*Retry/u);
    expect(preview).toContain('command-00000011');
    expect(String(PermissionRulesSettings({ rules, message }))).not.toMatch(retry);
    expect(String(PermissionRulesSettings({ rules: [], message, refreshFailed: true, locked: true }))).not.toMatch(
      retry,
    );
    const dialog = String(
      PermissionRulesSettings({ rules, message, refreshFailed: true, dialog: { query: '', visibleCount: 100 } }),
    );
    expect(dialog.match(new RegExp(retry.source, 'gu'))).toHaveLength(2);
    const busy = String(
      PermissionRulesSettings({
        rules,
        message,
        refreshFailed: true,
        dialog: { query: '', visibleCount: 100, busy: true },
      }),
    );
    expect(busy).toContain('Updating selected answers…');
  });

  it('shows an empty state only after a successful read (HS2-7PW7R2)', () => {
    const loading = String(PermissionRulesSettings({ rules: [], loading: true }));
    expect(loading).toContain('Loading remembered answers…');
    expect(loading).not.toContain('No Remembered Answers');
    const failed = String(
      PermissionRulesSettings({
        rules: [],
        message: 'Could not load remembered answers.',
        refreshFailed: true,
      }),
    );
    expect(failed).toContain('Could not load remembered answers.');
    expect(failed).toContain('data-action="retry-permission-rules"');
    expect(failed).not.toContain('No Remembered Answers');
    const empty = String(PermissionRulesSettings({ rules: [] }));
    expect(empty).toContain('No Remembered Answers');
    expect(empty).not.toContain('data-action="retry-permission-rules"');
  });

  it('shows the newest three and a route to all answers', () => {
    const markup = String(PermissionRulesSettings({ rules }));
    expect(markup).toMatch(/data-component="list-header"[^]*<h3[^>]*>[^]*Remembered Answers/u);
    expect(markup.match(/data-permission-rule-scope=/g)).toHaveLength(3);
    // HS2-KEMJYW: the shared selectable settings rows, with no per-row menu and no in-page "…": the
    // workspace toolbar's "…" acts on the preview's selection.
    expect(markup.match(/data-action="select-settings-item"/g)).toHaveLength(3);
    expect(markup.match(/data-settings-page="permissions"/g)).toHaveLength(3);
    expect(markup).not.toContain('data-permission-rule-menu');
    expect(markup).not.toContain('data-permission-rules-menu');
    expect(markup).toContain('data-permission-selection-surface="preview"');
    expect(markup).not.toContain('data-component="toolbar-control-group"');
    expect(markup).not.toContain('Clear</');
    expect(markup).not.toContain('aria-label="Revoke');
    expect(markup).toContain('command-00000011');
    expect(markup).toContain('Show all 12 answers');
    const disclosure = markup.match(
      /<button class="kui-button"[^>]*data-action="open-permission-rules"[^>]*>[^]*?<\/button>/u,
    )?.[0];
    expect(disclosure).toContain('data-emphasis="secondary"');
    expect(disclosure).toContain('data-shape="pill"');
    expect(disclosure).toContain('Show all 12 answers');
    expect(markup).not.toContain('data-lucide="chevron-right"');
    expect(markup).not.toContain('command-00000008');
  });

  it('omits the redundant Allowed text while keeping its shield and accessible decision (HS2-0HKES8)', () => {
    for (const dialog of [undefined, { query: '', visibleCount: 100 }]) {
      const markup = String(PermissionRulesSettings({ rules: [defined(rules[0])], dialog }));
      expect(markup).toContain('data-lucide="shield-check"');
      expect(markup).toContain('; allowed"');
      expect(markup).not.toContain('>Allowed<');
      expect(markup).not.toContain('>Denied<');
    }
  });

  it('omits exact-match row metadata and preserves reviewed pattern labels and editor options (HS2-2TNY72)', () => {
    for (const dialog of [undefined, { query: '', visibleCount: 100 }]) {
      for (const match_type of [undefined, 'exact', 'template', 'regex', 'tool'] as const) {
        const pattern =
          match_type === 'template' || match_type === 'regex'
            ? {
                version: 1 as const,
                kind: match_type,
                expression: match_type === 'template' ? 'command-{{token}}' : '^command-[0-9]{8,8}$',
              }
            : undefined;
        const rule = { ...defined(rules[0]), match_type, pattern },
          key = permissionRuleKey(rule),
          // HS2-KEMJYW: the selected answer's open selection menu offers Edit Match.
          open = { selected: [key], menu: { x: 0, y: 0 } },
          markup = String(
            PermissionRulesSettings({
              rules: [rule],
              dialog: dialog && { ...dialog, ...open },
              preview: dialog ? undefined : open,
            }),
          );
        expect(markup).not.toContain('Exact match');
        expect(markup).not.toContain('Persistent · </span>');
        expect(markup).toContain('data-action="open-permission-rule-editor"');
        if (match_type === 'template') expect(markup).toContain('>Placeholder match<');
        if (match_type === 'regex') expect(markup).toContain('>Regex match<');
        // HS2-MYDER8: a tool-wide MCP session answer shows its reach and not the first call's arguments.
        if (match_type === 'tool') {
          expect(markup).toContain('>Any arguments<');
          expect(markup).not.toContain('data-action="toggle-permission-rule-action"');
        } else expect(markup).not.toContain('>Any arguments<');
      }
    }
  });

  it('renders tool and every lifetime as flowing noninteractive badges in both surfaces (HS2-R3R7JE)', () => {
    for (const scope of ['chat', 'session', 'always'] as const) {
      for (const dialog of [
        undefined,
        { query: '', visibleCount: 100, lifetime: scope === 'always' ? ('permanent' as const) : ('session' as const) },
      ]) {
        const tool = 'VeryLongToolName'.repeat(10);
        const markup = String(PermissionRulesSettings({ rules: [{ ...defined(rules[0]), tool, scope }], dialog }));
        expect(markup).toContain('data-permission-rule-badges');
        expect(markup).toContain('data-wrap="true"');
        expect(markup).toContain('data-rule-tool-badge');
        expect(markup).toContain('data-rule-lifetime-badge');
        expect(markup).toContain(`title="${tool}"`);
        expect(markup).toContain(`Select ${tool}`);
        expect(markup).toContain('data-size="compact"');
      }
    }
  });

  it('uses the action as a plain monospace two-line title with controlled expansion (HS2-Y8FYVY)', () => {
    const rule = defined(rules[0]),
      key = permissionRuleKey(rule);
    for (const surface of ['preview', 'dialog'] as const) {
      for (const expanded of [false, true, false]) {
        const options = { expandedActions: expanded ? [key] : [] };
        const rendered = String(
          PermissionRulesSettings({
            rules: [rule],
            ...(surface === 'preview'
              ? { preview: options }
              : { dialog: { query: '', visibleCount: 100, ...options } }),
          }),
        );
        const markup =
          surface === 'dialog'
            ? rendered.slice(rendered.indexOf('data-dialog-component="permission-rules-dialog"'))
            : rendered;
        const title = markup.match(
          /<span(?=[^>]*data-font="monospace")(?=[^>]*data-exact-action)[^>]*>[^]*?<\/span>/,
        )?.[0];
        expect(title).toBeDefined();
        expect(title).toContain(rule.exact_action);
        if (expanded) expect(title).not.toContain('data-max-lines');
        else expect(title).toContain('data-max-lines="2"');
        expect(markup).toContain(expanded ? 'Collapse action' : 'Expand action');
        expect(markup.indexOf('data-exact-action')).toBeLessThan(markup.indexOf('data-permission-rule-badges'));
        expect(markup).not.toContain('<code data-exact-action');
      }
    }
  });

  it('separates AI-session reach from restart lifetime without origin inference (HS2-AT46VG)', () => {
    for (const scope of ['chat', 'session', 'always'] as const) {
      const rule = {
        ...defined(rules[0]),
        scope,
        connection: scope === 'chat' ? 'opaque-terminal-or-chat-id' : undefined,
      };
      const markup = String(PermissionRulesSettings({ rules: [rule] }));
      expect(markup).toContain(scope === 'chat' ? 'Applies to: This AI session only' : 'Applies to: All AI sessions');
      expect(markup).toContain('Legacy ticket-source answer: /p');
      expect(markup).toContain(
        scope === 'chat'
          ? 'Until this AI session ends'
          : scope === 'session'
            ? 'Until Hot Sheet restarts'
            : 'Persistent',
      );
      expect(markup).not.toContain('All chats');
      expect(markup).not.toContain('Session (until restart)');
      expect(
        permissionRulesList([rule], scope === 'chat' ? 'This AI session only' : 'All AI sessions', 100).matches,
      ).toEqual([rule]);
    }
  });

  it('names the code project in preview, full dialog, and editor without assigning legacy rules to it (HS2-7T5GPN)', () => {
    const owner = { id: 'one', name: 'Shared Name', root: '/code/one' };
    const current: PermissionRule = { ...defined(rules[0]), project: 'checkout:one' };
    const legacy: PermissionRule = { ...defined(rules[1]), project: '/shared/ticket-store' };
    const other: PermissionRule = { ...defined(rules[2]), project: 'checkout:two' };
    const items = [current, legacy, other];
    for (const props of [
      { rules: items, owner },
      { rules: items, owner, dialog: { query: '', visibleCount: 100 } },
      {
        rules: items,
        owner,
        editor: { ruleKey: permissionRuleKey(current), kind: 'exact' as const, expression: '', busy: false },
      },
    ]) {
      const markup = String(PermissionRulesSettings(props));
      expect(markup).toContain('Code project: Shared Name · /code/one');
      expect(markup).toContain('Legacy ticket-source answer: /shared/ticket-store');
      expect(markup).toContain('Code project identity unavailable (checkout:two)');
      expect(markup).not.toContain('Code project: Shared Name · /shared/ticket-store');
    }
    expect(permissionRulesList(items, '/code/one', 100, undefined, owner).rows).toEqual([current]);
    expect(permissionRulesList(items, 'ticket-store', 100, undefined, owner).rows).toEqual([legacy]);
  });

  it('names the owning remote project without displaying its composite identity (HS2-35G9QN)', () => {
    const id = 'remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:one';
    const owner = { id, name: 'Studio · Workspace', root: id };
    const rule: PermissionRule = { ...defined(rules[0]), project: 'checkout:one' };
    const markup = String(PermissionRulesSettings({ rules: [rule], owner }));
    expect(markup).toContain('Code project: Studio · Workspace');
    expect(markup).not.toContain(id);
    expect(markup).not.toContain('Code project identity unavailable');
  });

  it('renders one dedicated controlled match editor with every mode, busy state, and validation (HS2-400WZZ)', () => {
    const rule = defined(rules[0]),
      ruleKey = permissionRuleKey(rule);
    for (const kind of ['exact', 'template', 'regex'] as const) {
      for (const busy of [false, true]) {
        const rendered = String(
          PermissionRulesSettings({
            rules: [rule],
            editor: { ruleKey, kind, expression: 'command-{{token}}', busy, error: 'Review this invalid pattern.' },
          }),
        );
        const dialog = rendered.slice(rendered.indexOf('data-dialog-component="permission-rule-editor"'));
        expect(dialog).toContain('Edit Remembered Answer');
        expect(dialog).toContain('Save Reviewed Match');
        expect(dialog).toContain('data-action="close-permission-rule-editor"');
        expect(dialog).toContain('Review this invalid pattern.');
        expect(dialog).toContain(`data-segment-value="${kind}"`);
        if (kind === 'exact') expect(dialog).not.toContain('name="permission-rule-editor-pattern"');
        else expect(dialog).toContain('name="permission-rule-editor-pattern"');
        if (busy) expect(dialog).toContain('aria-busy="true"');
        expect(rendered).not.toContain('data-permission-pattern-editor');
      }
    }
    expect(
      String(
        PermissionRulesSettings({
          rules: [rule],
          editor: { ruleKey: 'missing', kind: 'exact', expression: '', busy: false },
        }),
      ),
    ).not.toContain('data-dialog-component="permission-rule-editor"');
  });

  it('uses singular and plural answer counts in the disclosure (HS2-9QK0V7)', () => {
    expect(String(PermissionRulesSettings({ rules: rules.slice(0, 1) }))).toContain('Show all 1 answer<');
    expect(String(PermissionRulesSettings({ rules: rules.slice(0, 2) }))).toContain('Show all 2 answers<');
  });

  it('marks denied, selected, and busy answers in both row compositions', () => {
    const selectedKey = permissionRuleKey(defined(rules[11]));
    const preview = String(PermissionRulesSettings({ rules }));
    expect(preview).toContain('data-permission-rule-decision="deny"');
    const dialog = String(
      PermissionRulesSettings({
        rules,
        dialog: {
          query: '',
          visibleCount: PERMISSION_RULE_BATCH_SIZE,
          lifetime: 'session',
          decision: 'deny',
          selected: [selectedKey],
          busy: true,
        },
      }),
    );
    // HS2-KEMJYW: Kerf paints the pressed row; a busy row is disabled and leaves the selectable rows.
    const selectedRow = dialog
      .match(/<button[^>]*data-settings-page="permission-answers"[^>]*>/gu)
      ?.find((button) => button.includes(`data-rule-key="${selectedKey.replaceAll('"', '&quot;')}"`));
    expect(selectedRow).toContain('aria-pressed="true"');
    expect(selectedRow).toContain('data-settings-page="permission-answers"');
    expect(dialog).toContain('data-kui-disabled');
    expect(selectedRow).not.toContain('data-settings-selectable');
    expect(selectedRow).toContain('disabled');
    expect(dialog).not.toContain('data-rule-selected');
  });

  it('uses the same ListItem and leading shield slot in preview and dialog (HS2-1Q8EF7)', () => {
    const preview = String(PermissionRulesSettings({ rules })),
      dialog = String(PermissionRulesSettings({ rules, dialog: { query: '', visibleCount: 100 } }));
    const row = /data-permission-selection-surface="(?:preview|dialog)"><button[^>]*class="kui-list-item"/g;
    expect(preview.match(row)).toHaveLength(3);
    expect(dialog.match(row)).toHaveLength(9);
    expect(preview).toMatch(/class="kui-list-item__icon"><svg data-lucide="shield-/u);
    expect(dialog).toMatch(
      /data-action="select-settings-item"[^]*class="kui-list-item__icon"><svg data-lucide="shield-/u,
    );
    expect(dialog).not.toContain('type="checkbox"');
    expect(dialog).not.toContain('Select Shown');
  });

  it('filters safe labels and moves through 100-row batches across shrink and refill', () => {
    const many = Array.from({ length: 205 }, (_, index) => ({
      ...defined(rules[index % rules.length]),
      action: `hmac-sha256:v2:${'a'.repeat(16)}:${'0'.repeat(56)}${index.toString().padStart(8, '0')}`,
      exact_action: `command-${index.toString().padStart(8, '0')}`,
    }));
    const first = permissionRulesList(many, '', 100);
    expect(first.rows).toHaveLength(100);
    expect(first.remainingCount).toBe(105);
    expect(permissionRulesList(many, '', 200).rows).toHaveLength(200);
    expect(permissionRulesList(many, '', 300).rows).toHaveLength(205);
    expect(permissionRulesList(many.slice(0, 60), '', 300).visibleCount).toBe(100);
    expect(permissionRulesList([], 'Bash', 300).rows).toEqual([]);
    expect(permissionRulesList(many, '', 100).rows).toHaveLength(100);
    expect(permissionRulesList(rules, '00000010', 100).rows).toHaveLength(1);
    expect(
      permissionRulesList(
        [{ ...defined(rules[0]), action: 'opaque-key', exact_action: 'secret-shell-command' }],
        'secret',
        100,
      ).rows,
    ).toHaveLength(1);
  });

  it('combines lifetime, decision, and search before batching (HS2-7Z3VWR)', () => {
    const chatRule = { ...defined(rules[0]), connection: 'chat-a', scope: 'chat' as const };
    const listRules = [...rules, chatRule];
    expect(permissionRulesList(listRules, '', 100, { lifetime: 'permanent', decision: 'allow' }).matches).toHaveLength(
      6,
    );
    expect(permissionRulesList(listRules, '', 100, { lifetime: 'session', decision: 'deny' }).matches).toHaveLength(6);
    expect(permissionRulesList(listRules, '', 100, { lifetime: 'session', decision: 'allow' }).matches).toEqual([
      chatRule,
    ]);
    expect(
      permissionRulesList(listRules, '00000010', 100, { lifetime: 'permanent', decision: 'allow' }).matches,
    ).toHaveLength(1);
    expect(
      permissionRulesList(listRules, '00000010', 100, { lifetime: 'session', decision: 'allow' }).matches,
    ).toHaveLength(0);
    const one = String(
      PermissionRulesSettings({
        rules: listRules,
        dialog: { query: '00000010', visibleCount: 100, lifetime: 'permanent', decision: 'allow' },
      }),
    );
    expect(one).not.toMatch(/>1 answers?</u);
    expect(
      permissionRulesList(listRules, 'persistent', 100, { lifetime: 'permanent', decision: 'allow' }).matches,
    ).toHaveLength(6);
  });

  it('places equal filters after search and omits selected filter values from dialog rows (HS2-ZQZ3V2)', () => {
    const markup = String(PermissionRulesSettings({ rules, dialog: { query: '', visibleCount: 100 } }));
    const dialog = markup.slice(markup.indexOf('data-dialog-component="permission-rules-dialog"'));
    expect(dialog.indexOf('aria-label="Search Remembered Answers"')).toBeLessThan(
      dialog.indexOf('permission-rules-settings__filters'),
    );
    expect(dialog.match(/class="kui-segmented-control"[^>]*data-layout="equal"/g)).toHaveLength(2);
    expect(dialog).toContain('>Persistent<');
    expect(dialog).not.toContain('>Until Hot Sheet restarts<');
    expect(markup).toContain('>Persistent<');
  });

  it('shows a scrollable list and accessible placeholder search (HS2-988X4X, HS2-4HTTMK)', () => {
    const markup = String(
      PermissionRulesSettings({
        rules,
        dialog: { query: 'WebFetch', visibleCount: 100, lifetime: 'session', decision: 'deny' },
      }),
    );
    expect(markup).toContain('permission-rules-settings__all');
    expect(markup).not.toContain('Previous');
    expect(markup).not.toContain('Next');
    expect(markup).not.toContain('matching answers · newest first');
    expect(markup).toContain('All Remembered Answers');
    expect(markup).toContain('aria-label="Search Remembered Answers"');
    expect(markup).toContain('placeholder="Filter"');
    expect(markup).not.toContain('kui-text-field__label');
  });
});

describe('notification pause controls (HS2-QYA9SC)', () => {
  it('offers Pause notifications in the popup only, beside Ignore', () => {
    vi.spyOn(Date, 'now').mockReturnValue(10);
    const popup = String(PermissionRequestPopup({ item: pending, layer: 'top' }));
    expect(popup).toContain('data-action="pause-notifications"');
    expect(popup.indexOf('data-action="ignore-permission"')).toBeLessThan(
      popup.indexOf('data-action="pause-notifications"'),
    );
    const listed = String(PermissionRequestCard({ item: pending, presentation: 'list' }));
    expect(listed).toContain('data-action="ignore-permission"');
    expect(listed).not.toContain('pause-notifications');
  });

  it('toggles the sidebar footer between Pause and Resume', () => {
    const counts = { pending: 2, day: 1, week: 4 };
    const active = String(NotificationNavigation({ selected: 'pending', counts }));
    expect(active).toContain('data-action="pause-notifications"');
    expect(active).toContain('Pause Notifications');
    expect(active).toContain('data-lucide="bell-off"');
    const paused = String(NotificationNavigation({ selected: 'pending', counts, paused: true }));
    expect(paused).toContain('data-action="resume-notifications"');
    expect(paused).toContain('Resume Notifications');
    expect(paused).not.toContain('pause-notifications');
  });

  it('banners the pause with the waiting count and a Resume action', () => {
    const banner = String(NotificationsPausedBanner({ waiting: 2 }));
    expect(banner).toContain('Notifications paused');
    expect(banner).toContain('2 permission requests waiting.');
    expect(banner).toContain('data-action="resume-notifications"');
    expect(banner).toContain('class="shell-banner" data-component="notifications-paused-banner" data-tone="info"');
    expect(banner).toContain('data-lucide="bell-off"');
  });
});

describe('chat-scoped permission answers (HS2-JNHAYB)', () => {
  it('identifies the actual rule owner in confirmation cards (HS2-7T5GPN)', () => {
    setRememberedPermissionPreview(pending.key, 'always');
    expect(String(PermissionRequestCard({ item: pending }))).toContain(
      'Rule owner</dt><dd>Code project: Hot Sheet 2 · /projects/hot-sheet-2',
    );
    expect(String(PermissionRequestCard({ item: { ...pending, project: '/shared/store' } }))).toContain(
      'Rule owner</dt><dd>Legacy ticket-source request: /shared/store',
    );
    expect(String(PermissionRequestCard({ item: { ...pending, project: undefined } }))).toContain(
      'Rule owner</dt><dd>Project identity unavailable (Hot Sheet 2)',
    );
    // HS2-VA5MGY: a machine-scope request names its identity, not the carrier tab's project.
    const machine = { ...pending, machineScope: 'machine:local', projectName: 'This machine' };
    expect(String(PermissionRequestCard({ item: { ...machine, project: 'checkout:closed' } }))).toContain(
      'Rule owner</dt><dd>Not in an open project: checkout:closed',
    );
    expect(String(PermissionRequestCard({ item: { ...machine, project: undefined } }))).toContain(
      'Rule owner</dt><dd>Not in an open project: no project identity',
    );
    setRememberedPermissionPreview(pending.key);
  });

  it('keeps a remembered-rule preview on its request and clears it after use', () => {
    const other = { ...pending, key: `${pending.key}-other` };
    setRememberedPermissionPreview(pending.key, 'always');
    expect(rememberedPermissionPreview(pending.key)?.scope).toBe('always');
    const markup = String(PermissionRequestCard({ item: pending }));
    expect(markup).toContain('Review the rule to remember');
    expect(markup).toContain('npm run test');
    expect(markup).toContain('Exact action only');
    expect(markup).toContain('All AI sessions');
    expect(markup).toContain('Persistent, until revoked');
    expect(markup).toContain('data-rule-confirmed="true"');
    expect(String(PermissionRequestCard({ item: other }))).not.toContain('Review the rule to remember');
    setRememberedPermissionPreview(pending.key);
    expect(rememberedPermissionPreview(pending.key)).toBeUndefined();
  });
  it('shows the reviewed template and warning before a remembered answer', () => {
    setRememberedPermissionPreview(pending.key, 'chat', pending.action);
    setRememberedPermissionPattern(pending.key, 'template', 'npm run {{token}}');
    const markup = String(PermissionRequestCard({ item: pending }));
    expect(markup).toContain('npm run {{token}}');
    expect(markup).toContain('future matching actions without asking');
    expect(markup).toContain('This AI session only');
    setRememberedPermissionPreview(pending.key);
  });
  it('keeps suggestions review-only until a person selects and can remove them', () => {
    const item = {
      ...pending,
      key: 'suggested',
      action: 'API_TOKEN=abc123 npm test',
      suggestions: [{ start: 10, end: 16, label: 'Secret assignment', placeholder: 'token' as const }],
    };
    setRememberedPermissionPreview(item.key, 'chat', item.action);
    expect(reviewedPermissionPattern(item.key)).toBeUndefined();
    const initial = String(PermissionRequestCard({ item }));
    expect(initial).toContain('Possible secret spans');
    // HS2-GPAHY2: Kerf Mark paints the span inside an app label that wraps long tokens.
    expect(initial).toContain(
      '<span class="permission-request-card__suggestion">Secret assignment: <mark class="kui-text__mark">abc123</mark>',
    );
    expect(initial).not.toContain('aria-current');
    // HS2-JP6SE3: the toggle states its pressed value explicitly rather than as an empty attribute.
    expect(initial).toContain('aria-pressed="false">Use');
    toggleRememberedPermissionSuggestion(item, 0);
    expect(reviewedPermissionPattern(item.key)?.expression).toBe('API_TOKEN={{token}} npm test');
    expect(String(PermissionRequestCard({ item }))).toContain('aria-pressed="true">Remove');
    toggleRememberedPermissionSuggestion(item, 0);
    expect(reviewedPermissionPattern(item.key)).toBeUndefined();
    expect(String(PermissionRequestCard({ item }))).toContain('aria-pressed="false">Use');
    setRememberedPermissionPreview(item.key);
  });
  it('changes the rule type from the action and replaces a selection with {{token}} (HS2-9TA5HH)', () => {
    const key = 'kind-change',
      action = 'curl https://site.test/a?b=1';
    expect(changeRememberedPermissionPatternKind(key, 'regex', action)).toBe(false);
    expect(insertRememberedPermissionPlaceholder(key, action, 0, 4)).toBeUndefined();
    setRememberedPermissionPreview(key, 'always', action);
    expect(changeRememberedPermissionPatternKind(key, 'regex', action)).toBe(true);
    expect(reviewedPermissionPattern(key)).toEqual({
      version: 1,
      kind: 'regex',
      expression: '^curl https://site\\.test/a\\?b=1$',
    });
    changeRememberedPermissionPatternKind(key, 'template', action);
    expect(reviewedPermissionPattern(key)?.expression).toBe(action);
    // An empty selection changes nothing; a selection becomes the placeholder and the rule a template.
    expect(insertRememberedPermissionPlaceholder(key, action, 5, 5)).toBeUndefined();
    expect(insertRememberedPermissionPlaceholder(key, action, 27, 28)).toBe('curl https://site.test/a?b={{token}}');
    expect(reviewedPermissionPattern(key)).toMatchObject({
      kind: 'template',
      expression: 'curl https://site.test/a?b={{token}}',
    });
    changeRememberedPermissionPatternKind(key, 'exact', action);
    expect(reviewedPermissionPattern(key)).toBeUndefined();
    setRememberedPermissionPreview(key);
  });
  it('offers Allow This AI Session and announces a group of identical requests', () => {
    const single = String(PermissionRequestCard({ item: pending, presentation: 'popup' }));
    expect(single).toMatch(/data-scope="chat"[^>]*>[^]*Allow This AI Session/);
    expect(single).not.toContain('Remembered Bash answer name');
    expect(single).not.toContain('data-permission-group-count');
    const grouped = String(PermissionRequestCard({ item: pending, presentation: 'popup', groupCount: 3 }));
    expect(grouped).toContain('data-permission-group-count="3"');
    expect(grouped).toContain('3 identical requests are waiting');
    const remembered = String(
      PermissionRequestCard({ item: { ...pending, decision: 'allow', scope: 'chat', resolvedAt: 20 } }),
    );
    expect(remembered).toContain('allowed for this AI session');
    expect(remembered).not.toContain('Allow This AI Session');
    expect(remembered).not.toContain('Review the rule to remember');
  });
  it('lists remembered rules with their scope and row actions, or an empty state', () => {
    const empty = String(PermissionRulesSettings({ rules: [] }));
    expect(empty).toContain('No Remembered Answers');
    const first = `hmac-sha256:v2:${'a'.repeat(16)}:${'a'.repeat(56)}12345678`,
      second = `hmac-sha256:v2:${'b'.repeat(16)}:${'b'.repeat(56)}87654321`;
    const markup = String(
      PermissionRulesSettings({
        rules: [
          {
            project: '/p',
            connection: 'chat-a',
            tool: 'Bash',
            action: first,
            exact_action: 'npm test',
            decision: 'allow',
            scope: 'chat',
          },
          {
            project: '/p',
            tool: 'Bash',
            action: second,
            exact_action: 'rm -rf build',
            decision: 'deny',
            scope: 'always',
          },
        ],
        revoking: [JSON.stringify(['/p', '', 'Bash', second])],
        message: 'Could not revoke the rule.',
      }),
    );
    expect(markup).toContain('npm test');
    expect(markup).toContain('Until this AI session ends');
    expect(markup).toContain('>Persistent<');
    expect(markup).not.toContain('Details hidden');
    expect(markup).not.toContain('This project, always');
    expect(markup).toContain('rm -rf build');
    expect(markup.match(/data-action="select-settings-item"/g)).toHaveLength(2);
    expect(markup).not.toContain('data-permission-rule-menu');
    expect(markup).not.toContain('Copy Exact Action');
    expect(markup).toContain('Could not revoke the rule.');
  });
  it('shows the exact action in preview and dialog without showing the fingerprint', () => {
    const rule: PermissionRule = {
      project: '/p',
      tool: 'Bash',
      action: `hmac-sha256:v2:${'a'.repeat(16)}:${'b'.repeat(56)}12345678`,
      description: 'Run npm unit tests',
      exact_action: 'npm run test',
      decision: 'allow',
      scope: 'always',
    };
    for (const dialog of [undefined, { query: '', visibleCount: 100 }]) {
      const markup = String(PermissionRulesSettings({ rules: [rule], dialog }));
      expect(markup).toContain('npm run test');
      expect(markup).not.toContain('data-action="copy-permission-rule-action"');
    }
    expect(permissionRulesList([rule], 'npm run test', 100).rows).toEqual([rule]);
  });
  it('shows a locked fallback for an older rule without decryptable action', () => {
    const action = `hmac-sha256:v2:${'a'.repeat(16)}:${'b'.repeat(56)}12345678`;
    const known: PermissionRule = {
      project: '/p',
      tool: 'WebFetch',
      action,
      description: 'Fetch web page',
      exact_action: 'https://private.example',
      decision: 'allow',
      scope: 'always',
    };
    const legacy: PermissionRule = {
      ...known,
      action: `${action.slice(0, -8)}87654321`,
      exact_action: undefined,
      description: undefined,
    };
    const markup = String(PermissionRulesSettings({ rules: [known, legacy] }));
    expect(markup).toContain('https://private.example');
    expect(markup).toContain('Action unavailable — revoke and review again');
  });
});

describe('the permission popup Minimize (HS2-Y1MACR)', () => {
  it('offers Minimize only on a pending popup request', () => {
    const popup = String(PermissionRequestCard({ item: pending, presentation: 'popup' }));
    expect(popup).toContain('aria-label="Minimize Permission Request"');
    expect(popup).toContain('data-action="minimize-permission"');
    expect(popup).toContain(`data-request-key="${pending.key}"`);
    expect(popup.indexOf('data-prompt-minimize')).toBeLessThan(popup.indexOf('</header>'));
    for (const markup of [
      PermissionRequestCard({ item: pending }),
      PermissionRequestCard({ item: history, presentation: 'popup' }),
      PermissionRequestCard({ item: pending, presentation: 'popup', reviewAlreadyAllowed: true }),
      PermissionRequestCard({ item: pending, presentation: 'popup', state: 'resolving' }),
    ])
      expect(String(markup)).not.toContain('data-prompt-minimize');
  });
});
