import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

describe('project dialog lifecycle', () => {
  it('synchronizes a Kerf DialogSurface close request back to the open signal (HS2-BH7NZ4)', () => {
    const source = ['./app/runtime.tsx', './features/project-lifecycle.ts', './interactions/project-lifecycle.ts']
      .map((file) => readFileSync(new URL(file, import.meta.url), 'utf8'))
      .join('\n');

    expect(source).toMatchSource(
      /delegate\(document\.body,'kui-request-close','\[data-project-dialog\]',\(\)=>\{unhealthyServerRecovery\.value=undefined;projectDialogOpen\.value=false\}\)/,
    );
    expect(source).not.toMatch(/delegate\(document\.body,'wa-hide','\[data-project-dialog\]'/);
    // Ticket setup waits for the opening dialog's native `close` (after its exit motion), not wa-after-hide.
    expect(source).toContainSource("openingDialog!.addEventListener('close',presentSetup,{once:true})");
  });

  it('clears setup and HS1 prompt state on the Kerf close request so later renders cannot reopen them (HS2-9HDSJB)', () => {
    const source = ['./app/runtime.tsx', './features/project-lifecycle.ts', './interactions/project-lifecycle.ts']
      .map((file) => readFileSync(new URL(file, import.meta.url), 'utf8'))
      .join('\n');

    expect(source).toMatchSource(
      /delegateCapture\(document\.body,'kui-request-close','\[data-ticket-source-setup-dialog\]',\(event,dialog\)=>\{if\(event\.target!==dialog\)return;clearTicketSourceSetup\(\)/,
    );
    expect(source).toMatchSource(
      /delegateCapture\(document\.body,'kui-request-close',PROJECT_LIFECYCLE_TARGETS\.hs1MigrationDialog\.selector,[^\n]*if\(hs1MigrationBusy\.value\)\{event\.preventDefault\(\);return;\}/,
    );
    expect(source).not.toMatch(/'wa-(?:hide|request-close)','\[data-ticket-source-setup-dialog\]'/);
    expect(source).not.toMatch(/'wa-hide',PROJECT_LIFECYCLE_TARGETS\.hs1MigrationDialog/);
  });

  it('routes the project-tab plus through the Local or Remote Project choice on same-device clients and the open-projects list on remote clients or a remote-auth host (HS2-VFNCXG, HS2-3HC9HT, HS2-BT4KN6)', () => {
    const source = ['./app/runtime.tsx', './features/project-lifecycle.ts', './interactions/project-lifecycle.ts']
      .map((file) => readFileSync(new URL(file, import.meta.url), 'utf8'))
      .join('\n');

    expect(source).toMatchSource(
      /delegate\(document\.body,'click',PROJECT_LIFECYCLE_ACTIONS\.chooseProject\.selector,\(\)=>\{openProjectPicker\('native'\)\}\)/,
    );
    expect(source).toMatchSource(
      /function openProjectPicker\(localFlow:'form'\|'native'='form'\)\{[^}]*if\(opensProjectsRemotely\(\)\)void openRemoteProjectDialog\(\);else projectSourceChoiceOpen\.value=true\}/,
    );
    expect(source).toMatchSource(
      /function chooseLocalProject\(\)\{projectSourceChoiceOpen\.value=false;if\(localProjectFlow==='native'\)void chooseAndOpenProject\(\);else projectDialogOpen\.value=true\}/,
    );
    expect(source).toMatchSource(/if\(result\.path\)await openProject\(result\.path\)/);
  });
});
