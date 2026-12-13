import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

describe('dialog lifecycle event contracts', () => {
  const source = [
    './app/runtime.tsx',
    './features/hot-sheet-app.tsx',
    './features/hot-sheet-shell.tsx',
    './interactions/terminals.ts',
    './interactions/ticket-selection.ts',
    './interactions/commands-and-ai.ts',
    './interactions/inspector-and-editor.ts',
    './interactions/search-and-composer.ts',
    './features/saved-views.ts',
    './features/project-teardown.ts',
  ]
    .map((file) => readFileSync(new URL(file, import.meta.url), 'utf8'))
    .join('\n');

  it('closes every component dialog through a Kerf close request, never a Web Awesome hide (HS2-9HDSJB)', () => {
    const terminalWiring = readFileSync(
      new URL('./components/terminal-component-interactions.ts', import.meta.url),
      'utf8',
    );
    for (const text of [source, terminalWiring]) {
      expect(text).not.toContain(`'wa-hide'`);
      expect(text).not.toContain(`'wa-request-close'`);
    }
    expect(terminalWiring).toMatchSource(
      /delegate\(root,'kui-request-close','\[data-terminal-rename-dialog\]',\(event,target\)=>\{if\(event\.target!==target\)return;bindings\.dismiss\('hide'\)/,
    );
    // A Not Working submission in flight refuses the request; otherwise the report closes at once and
    // drops a note still waiting for its typing pause (HS2-VX4PW6).
    expect(source).toMatchSource(
      /delegateCapture\(document\.body,'kui-request-close',TICKET_SELECTION_TARGETS\.notWorkingDialog\.selector,\(event,dialog\)=>\{if\(event\.target!==dialog\)return;if\(notWorkingSubmitting\.value\)\{event\.preventDefault\(\);return;\}notWorkingNoteInput\.cancel\(\);if\(notWorkingTarget\.value\.slug\)closeNotWorking\(\)/,
    );
  });

  it('clears command dialog state on a captured Kerf close request (HS2-Z7C27E, HS2-BH7NZ4)', () => {
    expect(source).toMatchSource(
      /delegateCapture\(document\.body,'kui-request-close','\[data-dialog-component="command-run-dialog"\], \[data-dialog-component="command-cancellation-dialog"\]'/,
    );
    expect(source).not.toMatch(/wa-request-close[^\n]*command-run-dialog/);
    expect(source).not.toContain("'wa-request-close'");
  });

  it('lets Kerf request TicketReader dismissal and completes state changes after native close', () => {
    expect(source).toMatchSource(
      /delegateCapture\(document\.body,'kui-request-close',INSPECTOR_AND_EDITOR_TARGETS\.ticketReaderDialog\.selector/,
    );
    expect(source).toMatchSource(
      /delegateCapture\(document\.body,'close',INSPECTOR_AND_EDITOR_TARGETS\.ticketReaderDialog\.selector/,
    );
    expect(source).toContainSource('mount(appRoot,withControlledOpen(appRoot,HotSheetApp))');
    expect(source).not.toMatch(
      /delegate(?:Capture)?\(document\.body,'keydown',INSPECTOR_AND_EDITOR_TARGETS\.ticketReader\.selector/,
    );
  });

  it('lets the persistent quick-ticket dialog own modality and Escape ordering', () => {
    // HS2-NRW5ZR moved the composer gestures into the shared wireQuickTicketComposer helper.
    const helper = readFileSync(new URL('./components/quick-ticket-composer-interactions.ts', import.meta.url), 'utf8');
    expect(source).toMatchSource(
      /wireQuickTicketComposer\(document\.body,\{expand:openTicketComposer,expanded:\(\)=>composerExpanded\.value,canHide:\(\)=>!composerSubmitting\.value,closeRequested:/,
    );
    expect(source).toMatchSource(/closing:\(\)=>composerClosing\.value,[^\n]*dismissed:resetTicketComposer/);
    expect(helper).toMatchSource(
      /SEARCH_AND_COMPOSER_ACTIONS\.expandTicketComposer\.selector,\(_event,target\)=>\{bindings\.expand\(/,
    );
    // HS2-CR912H: Kerf DialogSurface's close request refuses while submitting and otherwise clears the
    // open state at once; the native close then resets the draft unless the composer reopened.
    // HS2-458QGG: typed text still waiting for its pause lands before the request, and text typed
    // during the exit motion is dropped with the dismissed draft.
    // HS2-9A4ABT: close the destination menu once dismissal is allowed and after the native close.
    expect(helper).toMatchSource(
      /delegateCapture\(root,'kui-request-close',COMPOSER,[^\n]*!bindings\.canHide\(\)\)\{event\.preventDefault\(\);return;\}closeDestinationOptions\(\);flushText\(\);if\(bindings\.expanded\(\)\)bindings\.closeRequested\(\)/,
    );
    expect(helper).toMatchSource(
      /delegateCapture\(root,'close',COMPOSER,[^\n]*event\.target!==target\)return;closeDestinationOptions\(\);if\(!bindings\.closing\(\)\)return;bindings\.closed\(\);if\(bindings\.expanded\(\)\)return;titleInput\.cancel\(\);detailsInput\.cancel\(\);bindings\.dismissed\(\)/,
    );
    expect(helper).not.toMatch(/wa-(?:show|hide|after-hide)/);
    expect(source).not.toMatch(/if\(composerExpanded\.value\)resetTicketComposer\(\).*ticketContextMenu/);
    expect(source).toMatchSource(/function closeProjectIds\([^\n]*resetTicketComposer\(\)/);
    expect(source).toMatchSource(/function activateOpenProject\([^\n]*resetTicketComposer\(false\)/);
  });

  it('synchronously resets the saved-view live name before leaving opening focus to native autofocus', () => {
    const opening = source.slice(
      source.indexOf('function showSavedViewDialog()'),
      source.indexOf('function setSavedViewQuery('),
    );
    expect(opening).toContainSource('savedViewDialogOpen.value=true');
    expect(opening).toContainSource('document.querySelector<Control>(\'[name="saved-view-name"]\')');
    expect(opening).toContainSource('if(name&&name.value!==savedViewName.value)name.value=savedViewName.value');
    expect(opening).not.toMatch(/requestAnimationFrame|setTimeout|\.show\(|\.focus\(/);
    const component = readFileSync(new URL('./components/saved-view-dialog.tsx', import.meta.url), 'utf8');
    expect(component).toMatch(/name="saved-view-name"[\s\S]*?autofocus/);
    // The Kerf DialogSurface opens through the controlled-open pass (`openDialog`), not an `open` attribute.
    expect(component).toContain("'data-controlled-open': String(open)");
    expect(component).not.toContain('open={open');
  });

  it('does not mount a dormant Not Working dialog host without a ticket target', () => {
    expect(source).toContainSource('{target.slug&&<NotWorkingSurface');
  });
});
