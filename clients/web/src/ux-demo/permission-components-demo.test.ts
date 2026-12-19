import { beforeEach, describe, expect, it } from 'vitest';

import { defined } from '../test-defined';
import { NotificationCenterDemo } from './notification-center-demo';
import {
  advancePermissionRequestDemoCountdown,
  cancelNotificationCenterDemoRule,
  cancelPermissionRequestDemoRule,
  changePermissionDemoPatternKind,
  editPermissionDemoPattern,
  hidePermissionRequestDemo,
  ignoreNotificationCenterDemo,
  insertPermissionDemoPlaceholder,
  notificationCenterDemo,
  permissionDemoCountdownRemainingMs,
  PermissionRequestDemo,
  permissionRequestDemoState,
  PermissionRequestSettings,
  permissionRequestSettings,
  resetNotificationCenterDemo,
  resetPermissionRequestDemo,
  resolveNotificationCenterDemo,
  resolvePermissionRequestDemo,
  togglePermissionDemoSuggestion,
} from './permission-components-demo';

describe('PermissionRequestCard demo Settings', () => {
  beforeEach(() => {
    resetPermissionRequestDemo();
  });

  it('exposes the important presentation, lifecycle, request, and capability variants', () => {
    const markup = String(PermissionRequestSettings());
    for (const name of ['presentation', 'variant', 'request', 'automation', 'always-supported', 'explanation']) {
      expect(markup).toContain(`name="${name}"`);
    }
    for (const variant of ['pending', 'resolving', 'failed', 'disconnected', 'allowed', 'denied', 'external']) {
      expect(markup).toContain(`value="${variant}"`);
    }
  });

  it('projects pending, failure, and history variants through the real component', () => {
    expect(String(PermissionRequestDemo())).toContain('permission-request-popup');
    permissionRequestSettings.variant.value = 'failed';
    expect(String(PermissionRequestDemo())).toContain('data-state="failed"');
    expect(String(PermissionRequestDemo())).toContain('could not be delivered');
    permissionRequestSettings.variant.value = 'disconnected';
    expect(String(PermissionRequestDemo())).toContain('data-state="disconnected"');
    permissionRequestSettings.variant.value = 'allowed';
    const allowed = String(PermissionRequestDemo());
    expect(allowed).toContain('data-state="allow"');
    expect(allowed).toContain('allowed this kind of request');
    expect(allowed).not.toContain('resolve-permission');
    permissionRequestSettings.variant.value = 'external';
    expect(String(PermissionRequestDemo())).toContain('Decision made outside Hot Sheet');
  });

  it('projects request details, countdown direction, capabilities, and list presentation', () => {
    permissionRequestSettings.presentation.value = 'list';
    permissionRequestSettings.request.value = 'command';
    permissionRequestSettings.automation.value = 'deny';
    let markup = String(PermissionRequestDemo());
    expect(markup).toContain('data-presentation="list"');
    expect(markup).toContain('Wants permission to run a command');
    expect(markup).toContain('Auto-deny in');

    // HS2-K99RB5: Hot Sheet's own ask lists the files, offers Allow and Deny, and runs no countdown.
    permissionRequestSettings.request.value = 'setup-refresh';
    markup = String(PermissionRequestDemo());
    expect(markup).toContain('Hot Sheet: Update 3 generated AI tool files');
    expect(markup).toContain('.claude/skills/hotsheet/SKILL.md');
    expect(markup).not.toContain('Always Allow');
    expect(markup).not.toContain('Allow This AI Session');
    expect(markup).not.toContain('Auto-deny in');

    permissionRequestSettings.request.value = 'tool-without-details';
    permissionRequestSettings.alwaysSupported.value = false;
    permissionRequestSettings.explanation.value = false;
    markup = String(PermissionRequestDemo());
    expect(markup).not.toContain('notification-card__details');
    expect(markup).not.toContain('Always Allow');
    expect(markup).not.toContain('permission-request-card__explanation');
  });

  it('ticks each second, reaches zero, and resets for continued catalog review', () => {
    expect(permissionDemoCountdownRemainingMs()).toBe(13_000);
    advancePermissionRequestDemoCountdown();
    expect(String(PermissionRequestDemo())).toContain('0:12');
    advancePermissionRequestDemoCountdown(11_000);
    expect(String(PermissionRequestDemo())).toContain('0:01');
    advancePermissionRequestDemoCountdown();
    expect(String(PermissionRequestDemo())).toContain('0:00');
    advancePermissionRequestDemoCountdown();
    expect(String(PermissionRequestDemo())).toContain('0:13');
    permissionRequestSettings.automation.value = 'none';
    advancePermissionRequestDemoCountdown();
    expect(permissionDemoCountdownRemainingMs()).toBe(13_000);
  });

  it('resets every setting to the canonical review state', () => {
    permissionRequestSettings.presentation.value = 'list';
    permissionRequestSettings.variant.value = 'denied';
    permissionRequestSettings.request.value = 'read';
    permissionRequestSettings.automation.value = 'none';
    permissionRequestSettings.alwaysSupported.value = false;
    permissionRequestSettings.explanation.value = false;
    resetPermissionRequestDemo();
    expect({
      presentation: permissionRequestSettings.presentation.value,
      variant: permissionRequestSettings.variant.value,
      request: permissionRequestSettings.request.value,
      automation: permissionRequestSettings.automation.value,
      alwaysSupported: permissionRequestSettings.alwaysSupported.value,
      explanation: permissionRequestSettings.explanation.value,
    }).toEqual({
      presentation: 'popup',
      variant: 'pending',
      request: 'edit',
      automation: 'allow',
      alwaysSupported: true,
      explanation: true,
    });
  });
});

describe('PermissionRequestCard demo decisions (HS2-RCVZZ9)', () => {
  beforeEach(() => {
    resetPermissionRequestDemo();
  });

  it('answers Deny and Allow Once as history, then a new state choice presents the request afresh', () => {
    resolvePermissionRequestDemo('deny', 'once', false);
    let markup = String(PermissionRequestDemo());
    expect(permissionRequestSettings.variant.value).toBe('denied');
    expect(markup).toContain('data-state="deny"');
    expect(markup).not.toContain('resolve-permission');
    expect(permissionRequestDemoState.event.value).toContain('Denied');

    resetPermissionRequestDemo();
    resolvePermissionRequestDemo('allow', 'once', false);
    markup = String(PermissionRequestDemo());
    expect(permissionRequestSettings.variant.value).toBe('allowed');
    expect(markup).toContain('data-state="allow"');
    expect(markup).not.toContain('allowed this kind of request');
    // The countdown stops once answered.
    advancePermissionRequestDemoCountdown();
    expect(permissionDemoCountdownRemainingMs()).toBe(13_000);
  });

  it('opens the Always Allow confirmation, goes Back, then confirms into remembered history', () => {
    resolvePermissionRequestDemo('allow', 'always', false);
    expect(String(PermissionRequestDemo())).toContain('Confirm Always Allow');
    expect(permissionRequestSettings.variant.value).toBe('pending');
    cancelPermissionRequestDemoRule();
    expect(String(PermissionRequestDemo())).not.toContain('Confirm Always Allow');
    resolvePermissionRequestDemo('allow', 'chat', false);
    expect(String(PermissionRequestDemo())).toContain('Confirm Allow This AI Session');
    resolvePermissionRequestDemo('allow', 'chat', true);
    expect(permissionRequestSettings.variant.value).toBe('allowed');
    expect(permissionRequestDemoState.decidedScope.value).toBe('chat');
    expect(String(PermissionRequestDemo())).not.toContain('Confirm Allow This AI Session');
  });

  it('Ignore closes the popup and pauses its countdown; the list presentation keeps the request; Reset restores', () => {
    hidePermissionRequestDemo('ignored');
    let markup = String(PermissionRequestDemo());
    expect(markup).not.toContain('permission-request-popup');
    expect(markup).toContain('the request waits in Notifications');
    advancePermissionRequestDemoCountdown();
    expect(permissionDemoCountdownRemainingMs()).toBe(13_000);
    permissionRequestSettings.presentation.value = 'list';
    markup = String(PermissionRequestDemo());
    expect(markup).toContain('data-presentation="list"');
    resetPermissionRequestDemo();
    markup = String(PermissionRequestDemo());
    expect(markup).toContain('permission-request-popup');
    expect(permissionRequestDemoState.hidden.value).toBeUndefined();
    expect(permissionRequestDemoState.event.value).toBe('');
    advancePermissionRequestDemoCountdown();
    expect(permissionDemoCountdownRemainingMs()).toBe(12_000);
  });

  it('Pause Notifications closes the popup and reports where requests collect', () => {
    hidePermissionRequestDemo('paused');
    expect(String(PermissionRequestDemo())).not.toContain('permission-request-popup');
    expect(permissionRequestDemoState.event.value).toContain('until Resume');
  });
});

describe('permission demo pattern editor (HS2-9TA5HH)', () => {
  beforeEach(() => {
    resetPermissionRequestDemo();
    resetNotificationCenterDemo();
  });

  it('uses and removes secret spans, changes the rule type, and confirms the reviewed pattern', () => {
    permissionRequestSettings.request.value = 'secret-command';
    resolvePermissionRequestDemo('allow', 'always', false);
    let markup = String(PermissionRequestDemo());
    expect(markup).toContain('Possible secret spans');
    expect(markup).toContain('<mark class="kui-text__mark">demo0token0001</mark>');
    const key = 'hotsheet2:42';
    togglePermissionDemoSuggestion('request', key, 0);
    markup = String(PermissionRequestDemo());
    expect(markup).toContain('Bearer {{token}}');
    expect(markup).toContain('aria-pressed="true">Remove');
    togglePermissionDemoSuggestion('request', key, 1);
    expect(String(PermissionRequestDemo())).toContain('--token={{token}}');
    togglePermissionDemoSuggestion('request', key, 0);
    togglePermissionDemoSuggestion('request', key, 1);
    expect(String(PermissionRequestDemo())).not.toContain('Reviewed pattern');
    // Out-of-range indexes and other keys change nothing.
    togglePermissionDemoSuggestion('request', key, 9);
    togglePermissionDemoSuggestion('request', 'missing', 0);
    expect(String(PermissionRequestDemo())).not.toContain('Reviewed pattern');

    changePermissionDemoPatternKind('request', key, 'regex');
    expect(String(PermissionRequestDemo())).toContain('Constrained regex');
    expect(String(PermissionRequestDemo())).toContain('^curl -H');
    changePermissionDemoPatternKind('request', key, 'template');
    expect(insertPermissionDemoPlaceholder(key, 'curl secret', 5, 11)).toBe('curl {{token}}');
    editPermissionDemoPattern(key, 'curl {{token}} https://api.example.test');
    resolvePermissionRequestDemo('allow', 'always', true);
    expect(permissionRequestSettings.variant.value).toBe('allowed');
    expect(permissionRequestDemoState.event.value).toContain(
      'Remembered pattern: curl {{token}} https://api.example.test',
    );
  });

  it('wires the same editor in the queue and resets it with the entry', () => {
    const key = defined(notificationCenterDemo.pending.value[0]).key;
    changePermissionDemoPatternKind('center', key, 'template');
    expect(String(NotificationCenterDemo())).not.toContain('Reviewed pattern');
    resolveNotificationCenterDemo(key, 'allow', 'chat', false);
    changePermissionDemoPatternKind('center', key, 'template');
    expect(String(NotificationCenterDemo())).toContain('Reviewed pattern');
    resetNotificationCenterDemo();
    expect(String(NotificationCenterDemo())).not.toContain('Reviewed pattern');
    resolveNotificationCenterDemo(key, 'allow', 'chat', false);
    expect(String(NotificationCenterDemo())).not.toContain('Reviewed pattern');
    changePermissionDemoPatternKind('center', key, 'regex');
    resolveNotificationCenterDemo(key, 'allow', 'chat', true);
    expect(notificationCenterDemo.event.value).toContain('Remembered pattern: ^~/Documents');
  });
});

describe('NotificationCenter demo decisions (HS2-RCVZZ9)', () => {
  beforeEach(() => {
    resetNotificationCenterDemo();
  });

  it('moves an answered request to the top of history and resets to the fixture', () => {
    const key = defined(notificationCenterDemo.pending.value[0]).key;
    expect(notificationCenterDemo.history.value).toHaveLength(2);
    resolveNotificationCenterDemo(key, 'deny', 'once', false);
    expect(notificationCenterDemo.pending.value).toEqual([]);
    expect(notificationCenterDemo.history.value[0]).toMatchObject({ key, decision: 'deny', scope: 'once' });
    expect(String(NotificationCenterDemo())).not.toContain('resolve-permission');
    resetNotificationCenterDemo();
    expect(notificationCenterDemo.pending.value).toHaveLength(1);
    expect(notificationCenterDemo.history.value).toHaveLength(2);
    expect(String(NotificationCenterDemo())).toContain('resolve-permission');
  });

  it('confirms Always Allow before answering, and Back keeps the request pending', () => {
    const key = defined(notificationCenterDemo.pending.value[0]).key;
    resolveNotificationCenterDemo(key, 'allow', 'always', false);
    expect(String(NotificationCenterDemo())).toContain('Confirm Always Allow');
    cancelNotificationCenterDemoRule(key);
    expect(String(NotificationCenterDemo())).not.toContain('Confirm Always Allow');
    resolveNotificationCenterDemo(key, 'allow', 'always', false);
    resolveNotificationCenterDemo(key, 'allow', 'always', true);
    expect(notificationCenterDemo.history.value[0]).toMatchObject({ key, decision: 'allow', scope: 'always' });
    expect(notificationCenterDemo.pending.value).toEqual([]);
  });

  it('Ignore keeps the request listed, marked ignored, and ignores unknown keys', () => {
    const key = defined(notificationCenterDemo.pending.value[0]).key;
    ignoreNotificationCenterDemo(key);
    expect(notificationCenterDemo.pending.value[0]?.ignored).toBe(true);
    expect(notificationCenterDemo.event.value).toContain('stays here until answered');
    resolveNotificationCenterDemo('missing', 'allow', 'once', false);
    expect(notificationCenterDemo.pending.value).toHaveLength(1);
  });
});
