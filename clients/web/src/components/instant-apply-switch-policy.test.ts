import { readdirSync, readFileSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import { defined } from '../test-defined';
import { hostHealthDisksFixture } from '../ux-demo/host-health-fixtures';
import { FeatureSettings } from './feature-settings';
import { HostDiskSettings } from './host-disk-settings';
import { STANDBY_SETTING_FIELDS, StandbySettings } from './standby-settings';

/**
 * HS2-1MSTXP policy (maintainer decision: "Switch everywhere"; Kerf `checkbox.md` "Not when": a
 * setting that applies the moment it changes uses Switch). A settings toggle that saves on change
 * renders Kerf `Switch`; `Checkbox` stays for an option a form submits later (Save, Apply Limits,
 * Apply Selected Guidance, a dialog's submit button).
 */
const SRC = resolve(__dirname, '..');

/** Every shipped `.tsx` module; demos and tests mirror production and are not policed here. */
function sources(dir: string = SRC): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === 'ux-demo' ? [] : sources(path);
    return entry.name.endsWith('.tsx') && !entry.name.includes('.test.') ? [path] : [];
  });
}

/** The JSX tag name of the element whose attributes contain `index`. */
function owningTag(source: string, index: number): string | undefined {
  const open = source.lastIndexOf('<', index);
  return /^<([A-Za-z][\w.]*)/u.exec(source.slice(open))?.[1];
}

/**
 * Checkbox `action`s that only stage a choice; a separate control applies it. Each entry names
 * where the staged choice is applied.
 */
const STAGED_CHECKBOX_ACTIONS: Record<string, string> = {
  // Selection is saved, but rules install only through Apply Selected Guidance.
  'COMMANDS_AND_AI_ACTIONS.toggleGuidanceRule': 'Apply Selected Guidance',
  'COMMANDS_AND_AI_ACTIONS.toggleGuidanceSkill': 'Apply Selected Guidance',
  // HS2-7GEQ1E: a bundled section's turned-off choice is saved; Apply Selected Guidance writes it (HS2-0CE1A1).
  'COMMANDS_AND_AI_ACTIONS.toggleGuidanceSection': 'Apply Selected Guidance',
};

/**
 * Instant-apply Checkboxes the maintainer chose over Kerf's Switch. Each names the ticket and its
 * entry in `docs/ui-design-philosophy.md`; the list only shrinks.
 */
const MAINTAINER_CHECKBOX_EXCEPTIONS: Record<string, string> = {
  // "Show minimized" sits beside Hide Listed / Show Listed as the maintainer requested.
  'TERMINALS_ACTIONS.toggleTerminalVisibilityShowMinimized': 'HS2-W1XEH7',
};

/** The instant-apply settings toggles, by source file and the expression that wires them. */
const INSTANT_APPLY_TOGGLES: readonly (readonly [file: string, anchor: string])[] = [
  ['components/settings-workspace.tsx', 'COMMANDS_AND_AI_ACTIONS.toggleLoadingActivity'],
  ['components/settings-workspace.tsx', 'COMMANDS_AND_AI_ACTIONS.toggleGlobalShellHistory'],
  // HS2-Q60S9A: the built-in Group new tickets rule and each automation rule's switch.
  ['components/automation-settings.tsx', 'NOTIFICATIONS_AND_LINKS_ACTIONS.toggleAutoGroupNewTickets'],
  ['components/automation-settings.tsx', 'AUTOMATION_ACTIONS.toggleAutomationRule'],
  ['components/settings-workspace.tsx', 'NOTIFICATIONS_AND_LINKS_ACTIONS.toggleVerifiedColumn'],
  ['components/standby-settings.tsx', 'STANDBY_SETTING_FIELDS.enabled'],
  ['components/host-disk-settings.tsx', 'SHELL_AND_GLOBAL_ACTIONS.toggleHostDisk'],
  ['components/feature-settings.tsx', 'SHELL_AND_GLOBAL_ACTIONS.setFeature'],
];

describe('HS2-1MSTXP instant-apply settings toggles use Kerf Switch', () => {
  it('renders each listed instant-apply settings toggle as a Switch', () => {
    for (const [file, anchor] of INSTANT_APPLY_TOGGLES) {
      const source = readFileSync(join(SRC, file), 'utf8'),
        index = source.indexOf(anchor);
      expect(index, `${anchor} is wired in ${file}`).toBeGreaterThan(-1);
      expect(owningTag(source, index), `${anchor} in ${file}`).toBe('Switch');
    }
  });

  it('gives a Checkbox a change action only when that action stages a choice applied elsewhere', () => {
    const offenders: string[] = [];
    for (const path of sources()) {
      const source = readFileSync(path, 'utf8');
      for (const match of source.matchAll(/<Checkbox\b[^>]*?\baction=\{([\w.]+?)(?:\.value)?\}/gsu)) {
        const [, action] = match;
        if (!(defined(action) in STAGED_CHECKBOX_ACTIONS) && !(defined(action) in MAINTAINER_CHECKBOX_EXCEPTIONS)) {
          const line = source.slice(0, match.index).split('\n').length;
          offenders.push(`${relative(SRC, path)}:${line} ${action}`);
        }
      }
    }
    // A Checkbox whose change saves at once is an instant-apply setting: render Switch instead,
    // or list the action above with the control that applies it, or (only on the maintainer's
    // explicit request) record it in MAINTAINER_CHECKBOX_EXCEPTIONS and docs/ui-design-philosophy.md.
    expect(offenders).toEqual([]);
  });

  it('keeps the staged-checkbox allowance current', () => {
    const all = sources()
      .map((path) => readFileSync(path, 'utf8'))
      .join('\n');
    for (const action of [...Object.keys(STAGED_CHECKBOX_ACTIONS), ...Object.keys(MAINTAINER_CHECKBOX_EXCEPTIONS)])
      expect(all, `${action} is still a Checkbox action`).toMatch(
        new RegExp(`<Checkbox\\b[^>]*?\\baction=\\{${action.replace('.', '\\.')}\\.value\\}`, 'su'),
      );
  });

  it('records each maintainer checkbox exception in the UI decisions (HS2-W1XEH7)', () => {
    const decisions = readFileSync(resolve(SRC, '../../../docs/ui-design-philosophy.md'), 'utf8');
    for (const ticket of Object.values(MAINTAINER_CHECKBOX_EXCEPTIONS)) expect(decisions).toContain(`(${ticket})`);
    expect(Object.keys(MAINTAINER_CHECKBOX_EXCEPTIONS)).toHaveLength(1);
  });

  it('exposes the General and Features toggles to assistive technology as switches', () => {
    const standby = String(StandbySettings({})),
      disks = String(HostDiskSettings({ disks: hostHealthDisksFixture(), hostName: 'studio' })),
      features = String(FeatureSettings({}));
    expect(standby).toContain(`type="checkbox" role="switch" name="${STANDBY_SETTING_FIELDS.enabled}"`);
    expect(standby).not.toContain('data-component="checkbox"');
    expect(disks.match(/role="switch"/gu)?.length).toBe(hostHealthDisksFixture().length);
    expect(disks).not.toContain('data-component="checkbox"');
    expect(features).toContain('role="switch"');
    expect(features).not.toContain('data-component="checkbox"');
  });
});

/**
 * HS2-MPWBX4 policy (reviewer: "switches should really be on the right sides of rows"; Kerf
 * `switch.md` Geometry: a settings row uses `labelPlacement="start"`). Every shipped Switch is a
 * settings row, so each one trails its label: `start`, or `hidden` as the trailing control of a static
 * `ListItem` in a grouped List whose label names it (KF-CQYM8J, HS2-5F2DF7). `ux-demo/` is outside `sources()`: its harness toggles
 * are not settings rows.
 */
describe('HS2-MPWBX4 settings switches trail their labels', () => {
  it('gives every shipped Switch labelPlacement="start", or "hidden" inside a row that names it', () => {
    const leading = sources().flatMap((file) => {
      const source = readFileSync(file, 'utf8');
      return [...source.matchAll(/<Switch\b/gu)].flatMap((match) => {
        const attributes = source.slice(match.index, source.indexOf('/>', match.index));
        return attributes.includes('labelPlacement="start"') || attributes.includes('labelPlacement="hidden"')
          ? []
          : [`${relative(SRC, file)}:${String(source.slice(0, match.index).split('\n').length)}`];
      });
    });
    expect(leading).toEqual([]);
    expect(sources().some((file) => readFileSync(file, 'utf8').includes('<Switch'))).toBe(true);
  });

  it('renders the trailing placement and records the rule in the UI decisions', () => {
    expect(String(FeatureSettings({}))).toContain('data-label-placement="start"');
    const decisions = readFileSync(resolve(SRC, '../../../docs/ui-design-philosophy.md'), 'utf8');
    expect(decisions).toContain('(HS2-MPWBX4)');
  });
});
