import { describe, expect, it } from 'vitest';

import type { PermissionRule } from '../permission-notifications';
import { permissionRuleKey } from '../permission-notifications';
import {
  PERMISSION_RULES_DIALOG_PAGE,
  PERMISSION_RULES_SETTINGS_PAGE,
  PermissionRulesMenu,
  permissionRulesPage,
  permissionRulesSurfaceOf,
} from './permission-rules-menu';

/** HS2-KEMJYW: the remembered answers selection menu keeps the surfaces' existing bulk verbs. */
const rule = (exact: string, extra: Partial<PermissionRule> = {}): PermissionRule => ({
  project: '/p',
  tool: 'Bash',
  action: `fingerprint-${exact}`,
  exact_action: exact,
  decision: 'allow',
  scope: 'always',
  ...extra,
});
const item = (markup: string, label: string) =>
  markup.match(new RegExp(`<[^>]*data-action="[^"]*"[^>]*>(?:(?!</button>|</div>)[^])*?${label}`, 'u'))?.[0] ?? '';

describe('PermissionRulesMenu (HS2-KEMJYW)', () => {
  it('names each surface by its selection page and maps pages back', () => {
    expect(permissionRulesPage('preview')).toBe(PERMISSION_RULES_SETTINGS_PAGE);
    expect(permissionRulesPage('dialog')).toBe(PERMISSION_RULES_DIALOG_PAGE);
    expect(permissionRulesSurfaceOf('permissions')).toBe('preview');
    expect(permissionRulesSurfaceOf('permission-answers')).toBe('dialog');
    expect(permissionRulesSurfaceOf('groups')).toBeUndefined();
  });

  it('offers every bulk verb for one answer, with Edit Match for its key', () => {
    const one = rule('npm test'),
      markup = String(PermissionRulesMenu({ x: 4, y: 8, selected: [one], surface: 'preview' }));
    expect(markup).toContain('data-context-menu="settings-selection"');
    expect(markup).toContain('data-permission-selection-surface="preview"');
    expect(markup).toContain('Actions for Bash');
    for (const label of [
      'Copy Selected Actions',
      'Edit Match',
      'Allow Selected',
      'Deny Selected',
      'Remember Until Hot Sheet Restarts',
      'Set Selected to Persistent',
      'Delete Selected',
    ])
      expect(markup).toContain(label);
    expect(item(markup, 'Edit Match')).toContain(`data-rule-key="${permissionRuleKey(one).replaceAll('"', '&quot;')}"`);
    expect(markup).not.toMatch(/disabled[^>]*>[^<]*Allow Selected/u);
    expect(markup).not.toContain('Copy Exact Action');
  });

  it('disables Edit Match for several answers and every change for an orchestrator answer', () => {
    const several = String(PermissionRulesMenu({ x: 0, y: 0, selected: [rule('a'), rule('b')], surface: 'dialog' }));
    expect(several).toContain('Actions for 2 Selected Answers');
    expect(several).toContain('data-permission-selection-surface="dialog"');
    expect(item(several, 'Edit Match')).toMatch(/disabled|aria-disabled="true"/u);
    const orchestrator = rule('Start a session', {
      orchestrator: {
        rule_id: 'r',
        owner_checkout_id: 'o',
        owner_label: 'Studio',
        target_id: 't',
        target_label: 'API',
        action: 'start',
      },
    });
    const fixed = String(PermissionRulesMenu({ x: 0, y: 0, selected: [orchestrator], surface: 'preview' }));
    for (const label of ['Edit Match', 'Allow Selected', 'Deny Selected', 'Set Selected to Persistent'])
      expect(item(fixed, label)).toMatch(/disabled|aria-disabled="true"/u);
    expect(item(fixed, 'Delete Selected')).not.toMatch(/disabled|aria-disabled="true"/u);
    const unavailable = String(
      PermissionRulesMenu({
        x: 0,
        y: 0,
        selected: [rule('x', { exact_action: undefined })],
        surface: 'preview',
      }),
    );
    expect(item(unavailable, 'Copy Selected Actions')).toMatch(/disabled|aria-disabled="true"/u);
  });
});
