import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

import type { AttrSpec } from 'kerfjs';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';

import { sourceTokens } from './source-format-matchers';
import { defined } from './test-defined';

const groups = [
  ['project-lifecycle', 'wireProjectLifecycleInteractions'],
  ['repository', 'wireRepositoryInteractions'],
  ['navigation-and-tabs', 'wireNavigationAndTabInteractions'],
  ['terminals', 'wireTerminalInteractions'],
  ['ticket-selection', 'wireTicketSelectionInteractions'],
  ['views-and-saved-views', 'wireViewAndSavedViewInteractions'],
  ['commands-and-ai', 'wireCommandAndAiInteractions'],
  ['notifications-and-links', 'wireNotificationAndLinkInteractions'],
  ['search-and-composer', 'wireSearchAndComposerInteractions'],
  ['attachments-and-gallery', 'wireAttachmentAndGalleryInteractions'],
  ['inspector-and-editor', 'wireInspectorAndEditorInteractions'],
  ['shell-and-global', 'wireShellAndGlobalInteractions'],
];
const read = (file: string) => readFileSync(new URL(file, import.meta.url), 'utf8');
const main = read('./main.tsx');
const runtime = read('./app/runtime.tsx');
const interactionBindings = read('./app/interaction-bindings.ts');
const applicationWiring = read('./app/wire-interactions.ts');

it('HS2-E0H7S0 native capture uses explicit local recovery rather than discarded server flush promises', () => {
  const capture = runtime.slice(
    runtime.indexOf('listenForDesktopRecovery(window,'),
    runtime.indexOf(
      "document.addEventListener('visibilitychange'",
      runtime.indexOf('listenForDesktopRecovery(window,'),
    ),
  );
  expect(capture).toContain('captureTicketDraftRecovery()');
  expect(capture).not.toContain('flushTicketDrafts()');
  const attachments = read('./interactions/attachments-and-gallery.ts');
  const attachmentCapture = attachments.slice(
    attachments.indexOf('listenForDesktopRecovery('),
    attachments.indexOf('document.addEventListener(', attachments.indexOf('listenForDesktopRecovery(')),
  );
  expect(attachmentCapture).toContain('labelEditor.captureRecovery()');
  expect(attachmentCapture).toContain('filenameEditor.captureRecovery()');
  expect(attachments).toContain('void filenameEditor.finish()'); // ordinary pagehide remains intact
  expect(read('./features/ticket-workflows.ts')).toContain('previous?.destination === key');
  expect(read('./attachment-label-editing.ts')).toContain('previous?.destination === key');
});
/**
 * Every shared attr-spec table, so a `TABLE.key.selector` argument resolves to the literal
 * selector string it registers and the inventory keeps proving byte-identical selectors.
 */
const attrTables = Object.assign(
  {},
  ...Object.values(
    import.meta.glob<Record<string, Record<string, AttrSpec>>>('./interaction-attrs/*.ts', { eager: true }),
  ),
) as Partial<Record<string, Partial<Record<string, AttrSpec>>>>;
const registrationArgument = (text: string) => {
  const spec = /^(\w+)\.(\w+)\.selector$/.exec(text);
  if (!spec) return text;
  const selector = attrTables[defined(spec[1])]?.[defined(spec[2])]?.selector;
  expect(selector, text).toBeDefined();
  return `'${selector!}'`;
};
const registrations = new Set([
  'delegate',
  'delegateCapture',
  'wireTabBars',
  'wireSearchFields',
  'wireTicketSearchFields',
  'wireRepositoryBrowser',
  'wireAttachmentRepairDialog',
  'wireTicketCollection',
  'wireCommandSettingsEditor',
  'wireKeyboardSettings',
  'wireNotificationSettings',
  'wireRemoteDevicesSettings',
  'wireRegisteredProjectsSettings',
  'wireBulkTicketDialog',
  'wireTicketGroups',
  'wireOrchestrationTimeline',
  'wireAiConversation',
  'wireTicketTitleEditor',
  'wireTicketTagEditor',
  'wireAttachmentContextMenuOpeners',
  'wireKeyboardContextMenu',
  'wireFeedbackChoices',
  'wireBlockedReasonEditor',
  'wireTerminalKeyBar',
  'wireTerminalClipboardActions',
  'wireTerminalClipboardSheets',
  'wireTerminalRenameDialog',
  'wireWorkspaceHeaderActions',
  'wireSearchScopeToolbar',
  'wireMinimizedTicketsControl',
  'wireAttachmentGalleryControls',
  'wireTicketAttachmentActions',
  'wireQuickTicketComposer',
  'wireOrchestrationSettings',
  'wireTrashSettings',
  'wireContextMenuDismissal',
  'wireTicketRowUpNextToggle',
  'wireTerminalDashboardMenu',
  'wireTerminalTextSizeControl',
  'wireMarkdownDetailsEditor',
  'wireNoteComposer',
  'wireNoteEditor',
  'wireTicketNoteWindows',
  'window.addEventListener',
  'document.addEventListener',
]);

describe('feature-owned interaction wiring (HS2-YWF98M)', () => {
  it('invokes each side-effect-free group once in the original registration order', () => {
    const orderedRegistrations = [
      'projectLifecycle',
      'repository',
      'navigationAndTabs',
      'terminals',
      'ticketSelection',
      'viewsAndSavedViews',
      'commandsAndAi',
      'notificationsAndLinks',
      'searchAndComposer',
      'attachmentsAndGallery',
      'inspectorAndEditor',
      'shellAndGlobal',
    ];
    expect([...applicationWiring.matchAll(/registrations\.(\w+)\(\)/g)].map((match) => match[1])).toEqual(
      orderedRegistrations,
    );
    expect(runtime.match(/wireHotSheetInteractions\(/g)).toHaveLength(1);
    expect(runtime).not.toMatch(/const register\w+Interactions/);
    expect(interactionBindings.match(/wire\w+Interactions\(dependencies\)/g)).toHaveLength(groups.length);
    for (const [, group] of groups) expect(interactionBindings).toContain(`${group}(dependencies)`);
    for (const [file, group] of groups) {
      const source = read(`./interactions/${file}.ts`);
      const module = ts.createSourceFile(defined(file), source, ts.ScriptTarget.Latest, true);
      expect(module.statements.some(ts.isExpressionStatement), file).toBe(false);
      expect(source, file).toContain(`export function ${group}(`);
      expect(source, file).not.toMatch(/from ['"].*main/);
      expect(source, file).not.toMatch(/\b(?:any|signal)\s*[<(]/);
    }
  });

  it('preserves every ordered event/root/selector and capture registration from the pre-extraction baseline', () => {
    const actual: string[] = [];
    for (const [file, group] of groups) {
      const tree = ts.createSourceFile(defined(file), read(`./interactions/${file}.ts`), ts.ScriptTarget.Latest, true);
      const declaration = tree.statements.find(
        (node): node is ts.FunctionDeclaration => ts.isFunctionDeclaration(node) && node.name?.text === group,
      )!;
      const visit = (node: ts.Node) => {
        if (ts.isCallExpression(node)) {
          const call = node.expression.getText(tree);
          if (registrations.has(call))
            actual.push(
              [
                file,
                call,
                ...node.arguments
                  .slice(0, call.startsWith('delegate') ? 3 : 1)
                  .map((argument) => sourceTokens(registrationArgument(argument.getText(tree)))),
              ].join('\t'),
            );
        }
        ts.forEachChild(node, visit);
      };
      visit(declaration.body!);
    }
    const baseline = read('./interactions/registration-inventory.txt')
      .trimEnd()
      .split('\n')
      .map((line) =>
        line
          .split('\t')
          .map((part, index) => (index > 1 ? sourceTokens(part) : part))
          .join('\t'),
      );
    expect(actual).toEqual(baseline);
    // HS2-53Q87P added the provider queue source picker and manual refresh delegates.
    // HS2-69SMPD records the four body delegates retired by the component-owned backup-provider controls.
    // HS2-XQB5KA records the linked-ticket mouse-down delegate added by HS2-SWSSGB.
    // HS2-XJC62Z adds the bounded sync repair banner action.
    // HS2-VYPTN0 adds the attachment repair banner action. The modal owns its controls.
    // HS2-KM14VB retires the interim SearchField paste capture delegate.
    // HS2-W3SJDZ adds five prompt controls and dismiss delegates.
    expect(actual.filter((line) => /\tdelegate(?:Capture)?\t/.test(line))).toHaveLength(536); // HS2-KEMJYW retired the remembered answers' own row click, right-click and Copy Exact Action (3) for the shared settings selection; HS2-PWVG2Q added the Ticket sources row double-click; HS2-15VJSS added the Workers Release Train Depart Now; HS2-F27PB6 added the Worker Git Status open, Refresh and close (3); HS2-K99RB5 added the Update AI Tool Files on Open select; HS2-CPBSG9 added the Workers past-workers toggle; HS2-0CE1A1 added the bundled guidance section checkbox (1); HS2-NJZ495 added the integration policy rows' Allow, Make Default and Withdraw, and its Allow dialog's fields, Cancel, Save and close (7); HS2-XKRY3K added the custom strategy dialog's Edit, Cancel and close (3); HS2-39CT3J added the corrupt-ticket attachment-name repair; HS2-CATASJ added the MCP launch notice Dismiss; HS2-QYXMM7 added the phase report range change; HS2-RDF0YF added the mobile drawer chat composer's focusin, click and input (3); HS2-YP9WXV added the note repair Discuss delegate; HS2-XT3BA1 moved the tab, permission rule and note card Shift+F10 delegates into wireKeyboardContextMenu (3); HS2-60YA8A moved the five Keyboard shortcut-editor delegates into wireKeyboardSettings; HS2-VX4PW6 added the note metadata and desktop remote draft focusout flushes (2); HS2-6CJJDB removed the interim project and drawer tab press replay (3, Kerf beta.158 ships KF-YNJ6WK and KF-A0JF2K); HS2-AS98S9 retired the Live CI run chip action (a native link now); HS2-MC83G8 keeps focus on a conflict card press; HS2-5P2WK0 added the loading reader cancel; HS2-Y1MACR added the permission Minimize; HS2-QEWM8K added the tab context-menu key; HS2-D1QK9S retired the Live section toggle; HS2-RNW1YT added the grid sidebar Minimized Projects toggle; HS2-XQPB6Q added the Codex instruction budget Dismiss; HS2-4AYKJK added the board group drag; HS2-P46CQ5 added the Live CI run chip; HS2-15TCAN added the Live Needs-you chip action; HS2-1CW64N accepts the Not Working and project-tab file drops on dragenter (2); HS2-XDEJ8N added the note metadata text draft inputs; HS2-P8N4H0 added bundle selection, clearing, and draft edits; HS2-SSD28G accepts ticket drops on dragenter (2); HS2-DR0ZSQ added the Systems machine rows; HS2-K7CZR2 moved the advisory and note-delivery actions out of a raw body listener (7); HS2-W1XEH7 added Show minimized; HS2-HC67SP added the project heading toggle; HS2-EEBM4W added the HS1 job details close; HS2-S2T4VJ added drawer Retry and Close; HS2-4Q9DVS added minimize and restore; HS2-RWA8V6 added backup controls; HS2-7VB81E added the existing-repository choice, HS2-RJRRSF added selected terminal right-click, HS2-4B0KSD added Renew, Dismiss and Pair Again (3), HS2-WNK73S added Retry now, HS2-3GJZGG feature checkboxes and Restore Defaults, HS2-Q8WF64 added Minimize (2), HS2-7HPXCY added phone search (3), HS2-FN018Q auto-group toggle, HS2-MN0MXT removed the preview action; HS2-CHH28E, HS2-6T8C1D, HS2-J4G9GB, HS2-MCGCPQ, HS2-BT4KN6, HS2-KBVZV1, HS2-NHK8V8, HS2-EFTHS6, HS2-9AN4DN, HS2-JJ9RYN, HS2-TWZSZF, HS2-N2AG8V, HS2-PRXD39, HS2-EQVZTZ, HS2-F788GW, HS2-B8M0QB, HS2-63D6F9, HS2-1YXCCW, HS2-RFJ1GN, HS2-2Z11A5, HS2-PWNPM2, HS2-9YVX6Q, HS2-ZP869N, HS2-KPJWBK, HS2-C7GMQN, HS2-8QJ6W3, HS2-5E8Y9R, HS2-Q0GWXT, HS2-NBDXPW, HS2-M5QPED
    expect(
      actual
        .filter((line) => /\tdelegate(?:Capture)?\t/.test(line))
        .every((line) => line.split('\t')[2] === 'document.body'),
    ).toBe(true);
    expect(main).not.toMatch(/delegate(?:Capture)?\(document\.body/);
    expect(runtime).not.toMatch(/delegate(?:Capture)?\(document\.body/);
  });

  it('resolves every interaction-attrs table key through its spec rather than a literal selector', () => {
    expect(Object.keys(attrTables).length).toBeGreaterThanOrEqual(12);
    for (const [file] of groups)
      expect(read(`./interactions/${file}.ts`), file).not.toMatch(
        /delegate(?:Capture)?\(\s*document\.body,\s*'[^']+',\s*'\[[\w-]+="[^"]*"\]'/,
      );
  });

  it('retains shared Kerf tab and search-field adapters in their owning modules', () => {
    const search = read('./interactions/search-and-composer.ts'),
      navigation = read('./interactions/navigation-and-tabs.ts');
    // Workspace, saved-view, guidance, and terminal fields are Kerf model-managed (HS2-5JXBQY, HS2-6ZA2RN, HS2-TWZSZF).
    expect(search).toContainSource(
      "models:{'workspace-search':workspaceSearchModel,'saved-view-query':savedViewSearchModel,'guidance-search':guidanceSearchModel,[TERMINAL_SEARCH_FIELD_ID]:terminalSearchModel}",
    );
    expect(search).not.toContain('onEdit:');
    expect(search).not.toContain("delegate(document.body,'input','[data-search-field-editor=\"workspace-search\"]'");
    expect(navigation).toContainSource('if(barId===PROJECT_TAB_BAR_ID)');
    expect(navigation).toContainSource('if(barId!==TERMINAL_DRAWER_TAB_BAR_ID)return;');
    expect(navigation).not.toContain('DRAWER_APP_TAB_SELECTOR');
  });

  it('keeps main.tsx as a bounded side-effect bootstrap', () => {
    // HS2-2055AY/HS2-7DBJMS: Kerf overlay wiring and remote approval remain in the bounded browser entry.
    // HS2-EF4BGZ selects the `/ux-demo` branch by pathname ahead of the app boot.
    // HS2-KQ8NEP: register the enrollment QR element only at the browser entry.
    expect(main).toContain("import '@awesome.me/webawesome/dist/components/qr-code/qr-code.js';");
    expect(main.split('\n')).toHaveLength(86);
    // HS2-C10P75: the entry takes over from index.html's inline boot guard before the launch screen's server
    // phases, and a failed start shows the boot failure screen instead of leaving the window blank.
    const watch = 'void watchServerStartPhases(document, { signal: launchWatch.signal });';
    expect(main.indexOf('const bootFailures = captureBootFailures(window);')).toBeGreaterThan(-1);
    expect(main.indexOf('const bootFailures = captureBootFailures(window);')).toBeLessThan(main.indexOf(watch));
    expect(main).toContain('bootFailures.fail(error);');
    expect(main.indexOf('bootFailures.dispose();')).toBeGreaterThan(main.indexOf('await startHotSheetWebClient('));
    // HS2-EXADES, HS2-BMZV1D: the launch screen follows the server's start phases before the session check
    // can wait on the host, and the watch ends (its long poll aborted) however the start settles.
    expect(main.indexOf(watch)).toBeGreaterThan(-1);
    expect(main.indexOf(watch)).toBeLessThan(main.indexOf('await ensureRemoteBrowserSession()'));
    expect(main).toMatch(/} finally {\n\s+launchWatch\.abort\(\);\n\s+}/);
    // The catalog boot is not awaited: its chunk imports this entry chunk, and awaiting it from the
    // entry's top-level await deadlocks both modules (HS2-ZF70Y9).
    expect(main).toContain('if (isUxDemoPath(window.location.pathname)) void bootUxDemo(document);');
    expect(main).not.toContain('await bootUxDemo(');
    // Kerf DialogSurface's register touches the document, so only the browser entry loads it (HS2-BH7NZ4).
    expect(main).toContain("import '@kerfjs/ui/surface-scaffold/register';");
    // Page-lifetime iOS keyboard root-scroll restore (HS2-BCA512).
    expect(main).toContain('installDocumentScrollRestore(window);');
    expect(main).toContain('const { appRoot } = await startHotSheetWebClient({ desktopStorage });');
    // HS2-RKZKX7: hydrate desktop state before application defaults inspect localStorage.
    expect(main).toContain("'__HOTSHEET_DESKTOP_STORAGE__' in window ? await initializeDesktopStorage() : undefined");
    // HS2-E0H7S0: native close callback becomes ready only after the real parent's recovery listeners.
    expect(main.indexOf('installDesktopClose(desktopStorage)')).toBeGreaterThan(
      main.indexOf('await startHotSheetWebClient('),
    );
    expect(main.indexOf('await initializeDesktopStorage()')).toBeLessThan(
      main.indexOf('await startHotSheetWebClient('),
    );
    // The single page-lifetime scroll-divider instance lives at the entry (HS2-TF76Z2).
    expect(main).toContain('void wireScrollDividers(appRoot, { targets: [TERMINAL_VISIBILITY_SCROLL_TARGET] });');
    expect(runtime).not.toContain('wireScrollDividers(');
    // HS2-FQCK92: Kerf, wired once at the browser root, owns the timeline's scroll placement.
    expect(main.match(/wireColumnTracks\(appRoot\)/g)).toHaveLength(1);
    expect(runtime).not.toContain('wireColumnTracks(');
    // SplitView's page-lifetime resize wiring contract lives beside it (HS2-3B8345) and routes standalone
    // region commits to their owners (HS2-BS0XFK).
    expect(main).toContain('void wireResizableRegions(appRoot, { onCommit: regionCommitRoutes.commit });');
    expect(runtime).not.toContain('wireResizableRegions(');
    // ChoiceChips' documented wiring contract (Kerf beta.106, HS2-BH7NZ4).
    expect(main).toContain('void wireChoiceChips(appRoot);');
    expect(main).toContain('void wireTextFields(appRoot);');
    // Kerf Form's required page-lifetime wiring (beta.124, KF-JPE38T, HS2-GAJSX9).
    expect(main).toContain('void wireForms(appRoot);');
    expect(main).toContain('void wireOverlaySheets(appRoot);');
    expect(main).toContain('void wirePinnablePopover(surface);');
    expect(main).not.toMatch(/\b(?:signal|mount|effect|wire\w+Interactions)\s*\(/);
    expect(runtime).not.toMatch(/from ['"][^'"]*\/main['"]/);
  });

  it('preserves mutable interaction accessors when registrations share one live port', () => {
    const port = runtime.slice(
      runtime.indexOf('const interactionBindingsPort:'),
      runtime.indexOf('wireHotSheetInteractions(createHotSheetInteractionBindings'),
    );
    const getters = [...port.matchAll(/\bget (\w+)\(\)/g)].map((match) => match[1]);
    expect(getters.length).toBeGreaterThan(20);
    for (const name of getters) expect(port).toContain(`set ${name}(value)`);
  });
});

describe('hs2_k7czr2 page listeners are owned by a lifetime', () => {
  const srcRoot = fileURLToPath(new URL('.', import.meta.url));
  const sources = (directory: string): string[] =>
    readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) return sources(path);
      return /\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name) ? [path] : [];
    });
  const files = sources(srcRoot).map((path) => [relative(srcRoot, path), readFileSync(path, 'utf8')] as const);

  it('hs2_k7czr2_no_raw_body_listeners keeps document.body listeners in sanctioned modules', () => {
    // Each sanctioned module removes its listener through its own lifetime; everything else
    // registers through Kerf `delegate()` in an interaction group's scope.
    const sanctioned: Record<string, string> = {
      'features/halted-sessions.tsx': 'document.body.removeEventListener(TOP_LAYER_PRESENTED_EVENT, acknowledge)',
    };
    const offenders = files
      .filter(([, source]) => /document\.body\.addEventListener\(/.test(source))
      .map(([path]) => path.split('\\').join('/'));
    expect(offenders.sort()).toEqual(Object.keys(sanctioned).sort());
    for (const [path, removal] of Object.entries(sanctioned))
      expect(files.find(([file]) => file.split('\\').join('/') === path)![1]).toContain(removal);
  });

  it('hs2_k7czr2_overlay_disposer_retained keeps every wireTopLayerOverlays disposer', () => {
    // Call sites, not comments that name the helper.
    const calls = files.flatMap(([path, source]) =>
      path.startsWith('top-layer-overlay')
        ? []
        : source
            .split('\n')
            .map((line) => line.trim())
            .filter((line) => line.includes('wireTopLayerOverlays(') && !/^(?:\/\/|\*|\/\*)/.test(line))
            .map((line) => [path.split('\\').join('/'), line] as const),
    );
    expect(calls.map(([path]) => path).sort()).toEqual(['interactions/terminals.ts', 'ux-demo/main.tsx']);
    // A bare statement discards the disposer; the group or demo scope must own it.
    for (const [, line] of calls) expect(line).toMatch(/^(?:lifetime|demoListeners)\.add\(wireTopLayerOverlays\(/);
  });
});

describe('workspace pagination reset owners (HS2-1ETZ3R, HS2-K40115)', () => {
  const tree = ts.createSourceFile('runtime.tsx', runtime, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  function functionBody(statements: readonly ts.Statement[], name: string): ts.Block {
    const declaration = statements.filter(ts.isFunctionDeclaration).find((node) => node.name?.text === name);
    if (!declaration?.body) throw new Error(`Missing runtime function ${name}`);
    return declaration.body;
  }

  function directExpressions(block: ts.Block): ts.Expression[] {
    return block.statements.flatMap((statement) => {
      if (ts.isExpressionStatement(statement)) return [statement.expression];
      if (ts.isVariableStatement(statement))
        return statement.declarationList.declarations.flatMap(({ initializer }) => (initializer ? [initializer] : []));
      return [];
    });
  }

  function batchBody(block: ts.Block): { call: ts.CallExpression; body: ts.Block } {
    const call = directExpressions(block)
      .filter(ts.isCallExpression)
      .find(({ expression }) => ts.isIdentifier(expression) && expression.text === 'batch');
    const callback = call?.arguments[0];
    if (!call || !callback || !ts.isArrowFunction(callback) || !ts.isBlock(callback.body))
      throw new Error('Missing direct runtime batch');
    return { call, body: callback.body };
  }

  const expressionText = (node: ts.Expression) => sourceTokens(node.getText(tree));

  function expectResetsBefore(block: ts.Block, publish: ts.Expression) {
    const expressions = directExpressions(block);
    const boundary = expressions.indexOf(publish);
    expect(boundary).toBeGreaterThanOrEqual(0);
    const before = expressions.slice(0, boundary).map(expressionText);
    expect(before).toContain('resetBoardColumnPages()');
    expect(before).toContain('resetProgressiveTicketRendering()');
  }

  const boot = functionBody(tree.statements, 'startHotSheetWebClient');
  const bodyOf = (name: string) => functionBody(boot.statements, name);

  it('resets the active page and loading maps and the progressive render limit', () => {
    const boardResets = directExpressions(bodyOf('resetBoardColumnPages')).map(expressionText);
    expect(boardResets).toContain('boardColumnPages.value={}');
    expect(boardResets).toContain('boardColumnLoading.value={}');
    expect(directExpressions(bodyOf('resetProgressiveTicketRendering')).map(expressionText)).toContain(
      'renderedTicketLimit.value=INITIAL_TICKET_RENDER_COUNT',
    );
  });

  it('resets both owners before selecting a new ticket view', () => {
    const { body } = batchBody(bodyOf('selectTicketView'));
    const publish = directExpressions(body).find((node) => expressionText(node) === 'selectedView.value=next');
    if (!publish) throw new Error('Missing selected ticket view publication');
    expectResetsBefore(body, publish);
  });

  it('resets both owners before project activation publishes or restores state', () => {
    for (const name of ['selectProjectTab', 'selectTerminalRailProject'])
      expect(directExpressions(bodyOf(name)).map(expressionText)).toContain('activateOpenProject(next)');
    const { body } = batchBody(bodyOf('activateOpenProject'));
    const publish = batchBody(body);
    expect(directExpressions(publish.body).map(expressionText)).toContain(
      'selectedProjectId.value=drawerActivation.projectId',
    );
    expectResetsBefore(body, publish.call);
  });

  const residentProjections = [
    'ticketRowsByProject',
    'ticketCursorsByProject',
    'boardPagesByProject',
    'projectProjectionById',
  ];

  function initializer(block: ts.Block, name: string): ts.Expression {
    const declaration = block.statements
      .filter(ts.isVariableStatement)
      .flatMap(({ declarationList }) => [...declarationList.declarations])
      .find((node) => ts.isIdentifier(node.name) && node.name.text === name);
    if (!declaration?.initializer) throw new Error(`Missing project reset owner ${name}`);
    return declaration.initializer;
  }

  it('HS2-HZ8RV3 resets the Automation Rules controller when the app is disposed', () => {
    const creation = initializer(boot, 'automationRules');
    if (!ts.isCallExpression(creation)) throw new Error('Missing Automation Rules controller construction');
    expect(expressionText(creation.expression)).toBe('createAutomationRulesSettings');

    const returned = boot.statements.find(ts.isReturnStatement)?.expression;
    if (!returned || !ts.isObjectLiteralExpression(returned)) throw new Error('Missing runtime return value');
    const dispose = returned.properties
      .filter(ts.isPropertyAssignment)
      .find(({ name }) => ts.isIdentifier(name) && name.text === 'disposeInteractions')?.initializer;
    if (!dispose || !ts.isArrowFunction(dispose) || !ts.isBlock(dispose.body))
      throw new Error('Missing runtime interactions disposer');
    expect(directExpressions(dispose.body).map(expressionText)).toContain('automationRules.reset()');

    const settings = ts.createSourceFile(
      'automation-rules-settings.ts',
      read('./features/automation-rules-settings.ts'),
      ts.ScriptTarget.Latest,
      true,
    );
    const factory = functionBody(settings.statements, 'createAutomationRulesSettings');
    const signals = factory.statements
      .filter(ts.isVariableStatement)
      .flatMap(({ declarationList }) => [...declarationList.declarations])
      .filter(
        ({ initializer }) =>
          initializer && ts.isCallExpression(initializer) && initializer.expression.getText(settings) === 'signal',
      )
      .map(({ name }) => name.getText(settings));
    expect(signals.sort()).toEqual(['dialog', 'views']);
    const reset = functionBody(factory.statements, 'reset');
    const resets = directExpressions(reset).map((node) => sourceTokens(node.getText(settings)));
    expect(resets).toContain('views.value={}');
    expect(resets).toContain('dialog.value=undefined');
  });

  it('HS2-7WVGTF evicts all resident projections outside the active project', () => {
    const { body: activation } = batchBody(bodyOf('activateOpenProject'));
    expect(directExpressions(activation).map(expressionText)).toContain('markProjectWarm(next)');

    const eviction = bodyOf('markProjectWarm');
    expect(expressionText(initializer(eviction, 'evicted'))).toBe(
      'warmProjects.touch(id).filter(item=>item!==selectedProjectId.value)',
    );
    expect(expressionText(initializer(eviction, 'drop'))).toBe('newSet(evicted)');
    const keep = initializer(eviction, 'keep');
    if (!ts.isArrowFunction(keep) || ts.isBlock(keep.body)) throw new Error('Missing resident-project filter');
    expect(expressionText(keep.body)).toBe(
      'Object.fromEntries(Object.entries(record).filter(([key])=>!drop.has(key)))',
    );
    const { body } = batchBody(eviction);
    const writes = directExpressions(body).map(expressionText);
    for (const name of residentProjections)
      expect(writes, `${name} eviction reset`).toContain(`${name}.value=keep(${name}.value)`);
  });

  it('HS2-7WVGTF prunes the same projections for closed project IDs', () => {
    const closeOwner = bodyOf('closeProjectIds');
    const delegate = closeOwner.statements.filter(ts.isIfStatement).find((statement) => {
      const action = statement.thenStatement;
      return (
        expressionText(statement.expression) === 'projectIds.length' &&
        ts.isExpressionStatement(action) &&
        expressionText(action.expression) === 'projectTeardown.closeProjectIds(projectIds)'
      );
    });
    expect(delegate, 'runtime close delegates to the teardown owner').toBeDefined();

    const creation = initializer(boot, 'projectTeardown');
    if (!ts.isCallExpression(creation) || expressionText(creation.expression) !== 'createProjectTeardown')
      throw new Error('Missing project teardown construction');
    const options = creation.arguments.at(0);
    if (!options || !ts.isObjectLiteralExpression(options)) throw new Error('Missing project teardown options');
    const projectRecords = options.properties
      .filter(ts.isPropertyAssignment)
      .find(({ name }) => ts.isIdentifier(name) && name.text === 'projectRecords')?.initializer;
    if (!projectRecords || !ts.isArrayLiteralExpression(projectRecords))
      throw new Error('Missing project teardown records');
    const registrations = projectRecords.elements.map(expressionText);
    for (const name of residentProjections) expect(registrations, `${name} close reset`).toContain(name);

    const teardown = ts.createSourceFile(
      'project-teardown.ts',
      read('./features/project-teardown.ts'),
      ts.ScriptTarget.Latest,
      true,
    );
    const factory = functionBody(teardown.statements, 'createProjectTeardown');
    const close = functionBody(factory.statements, 'closeProjectIds');
    expect(sourceTokens(initializer(close, 'closing').getText(teardown))).toBe('newSet(ids)');
    expect(directExpressions(close).map((node) => sourceTokens(node.getText(teardown)))).toContain(
      'pruneProjectRecords(projectRecords,closing)',
    );
    const prune = functionBody(teardown.statements, 'pruneProjectRecords');
    const each = prune.statements.find(ts.isForOfStatement);
    if (!each || !ts.isExpressionStatement(each.statement)) throw new Error('Missing close record filter');
    expect(sourceTokens(each.expression.getText(teardown))).toBe('records');
    expect(sourceTokens(each.statement.expression.getText(teardown))).toBe(
      'record.value=Object.fromEntries(Object.entries(record.value).filter(([id])=>!closing.has(id)))',
    );
  });
});
