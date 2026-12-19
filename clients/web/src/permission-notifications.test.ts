import { describe, expect, it } from 'vitest';

import {
  allowsImmediately,
  automationDecides,
  formatPermissionCountdown,
  formatPermissionDelay,
  machinePermissionKey,
  parsePermissionAutomation,
  parsePermissionHistory,
  parsePermissionResolution,
  PERMISSION_DELAYS,
  permissionBadgesProjectTab,
  permissionBelongsToProject,
  permissionDelaysFor,
  PermissionInbox,
  permissionMachineCarrier,
  permissionMachineScope,
  permissionOwner,
  permissionRuleKey,
  permissionShownInProject,
  projectPermissionRules,
  THIS_MACHINE_LABEL,
  VisiblePermissionTimer,
} from './permission-notifications';
import { remoteProjectId } from './remote-projects/identity';
import { defined } from './test-defined';

const project = { id: 'p', name: 'Project', root: '/p', apiPath: '/p' };
const request = { id: 1, connection: 'c', tool: 'Bash', action: 'npm test', always_allow_supported: true };
describe('permission notifications', () => {
  it('reconciles pending requests and records an external decision when they disappear', () => {
    const inbox = new PermissionInbox();
    inbox.reconcile(project, [request], [{ id: 'c', tool: 'Claude', project: '/p', role: 'main', busy: true }], 10);
    expect(inbox.visible()?.agent).toBe('Claude');
    inbox.ignore('p:1');
    expect(inbox.visible()).toBeUndefined();
    expect(inbox.pending()).toHaveLength(1);
    inbox.reconcile(project, [], [], 20);
    expect(inbox.history(20)[0]).toMatchObject({ decision: 'external', resolvedAt: 20 });
  });
  it('reports whether reconciliation changed renderable permission state', () => {
    const inbox = new PermissionInbox();
    expect(inbox.reconcile(project, [], [], 10)).toBe(false);
    expect(inbox.reconcile(project, [request], [], 20)).toBe(true);
    expect(inbox.reconcile(project, [request], [], 30)).toBe(false);
    expect(inbox.reconcile(project, [{ ...request, action: 'cargo test' }], [], 40)).toBe(true);
    expect(inbox.reconcile(project, [], [], 50)).toBe(true);
  });
  it('updates the code project path shown during remembered-answer review (HS2-7T5GPN)', () => {
    const inbox = new PermissionInbox();
    const owned = { ...request, project: 'checkout:p' };
    expect(inbox.reconcile(project, [owned], [], 10)).toBe(true);
    expect(inbox.visible()).toMatchObject({ projectName: 'Project', projectRoot: '/p' });
    expect(inbox.reconcile({ ...project, root: '/renamed-code' }, [owned], [], 20)).toBe(true);
    expect(inbox.visible()).toMatchObject({ projectName: 'Project', projectRoot: '/renamed-code' });
  });
  it('hides a disconnected project without inventing a decision, then accepts its live refill', () => {
    const inbox = new PermissionInbox();
    inbox.reconcile(project, [request], [], 10);
    expect(inbox.discardProject('p')).toBe(true);
    expect(inbox.discardProject('p')).toBe(false);
    expect(inbox.visible()).toBeUndefined();
    expect(inbox.history(20)).toEqual([]);
    inbox.reconcile(project, [request], [], 30);
    expect(inbox.visible()).toMatchObject({ key: 'p:1', ignored: false });
  });
  it('uses the asking agent from the hook without inventing a connection role', () => {
    const inbox = new PermissionInbox();
    const codex = { ...request, agent: 'codex', project: '/p' };
    inbox.reconcile(project, [codex], [{ id: 'c', tool: 'codex', project: '/p', role: 'main', busy: true }], 5);
    expect(inbox.visible()).toMatchObject({ agent: 'Codex', role: 'main worker' });
    inbox.reconcile(project, [codex], [], 10);
    expect(inbox.visible()).toMatchObject({ agent: 'Codex', role: '', projectName: 'Project' });
    inbox.reconcile(project, [{ ...codex, agent: 'claude' }], [], 20);
    expect(inbox.visible()).toMatchObject({ agent: 'Claude', role: '' });
    inbox.reconcile(project, [{ ...request, agent: undefined }], [], 30);
    expect(inbox.visible()).toMatchObject({ agent: 'Claude', role: '' });
  });
  it('records known automatic decisions separately from pending state', () => {
    const inbox = new PermissionInbox();
    inbox.reconcile(project, [request], [], 10);
    inbox.resolve('p:1', 'allow', 'always', true, 20);
    expect(inbox.pending()).toHaveLength(0);
    expect(inbox.history(20)[0]).toMatchObject({ decision: 'allow', scope: 'always', automatic: true });
  });
  it('shows the latest recorded resolution first when timestamps tie or advance', () => {
    const inbox = new PermissionInbox();
    inbox.reconcile(project, [request, { ...request, id: 2 }, { ...request, id: 3 }], [], 10);
    inbox.resolve('p:1', 'allow', 'once', false, 20);
    inbox.resolve('p:2', 'allow', 'once', false, 20);
    inbox.resolve('p:3', 'allow', 'once', false, 21);
    expect(inbox.history(21).map((item) => item.id)).toEqual([3, 2, 1]);
  });
  it('applies an authoritative resolution once while a local answer may still be in flight', () => {
    const inbox = new PermissionInbox();
    inbox.reconcile(project, [request], [], 10);
    expect(inbox.resolve('p:1', 'allow', 'once', false, 20)).toBe(true);
    expect(inbox.resolve('p:1', 'allow', 'once', false, 30)).toBe(false);
    expect(inbox.pending()).toEqual([]);
    expect(inbox.history(30)).toEqual([
      expect.objectContaining({ key: 'p:1', decision: 'allow', scope: 'once', resolvedAt: 20 }),
    ]);
  });
  it('removes a disconnected approval without treating it as a human denial', () => {
    const inbox = new PermissionInbox();
    inbox.reconcile(project, [request], [], 10);
    expect(inbox.removeExternal('p:1', 20)).toBe(true);
    expect(inbox.removeExternal('p:1', 30)).toBe(false);
    expect(inbox.visible()).toBeUndefined();
    expect(inbox.history(30)).toEqual([expect.objectContaining({ decision: 'external', resolvedAt: 20 })]);
  });
  it('restores an optimistically resolved request without retaining its presumed history', () => {
    const inbox = new PermissionInbox();
    inbox.reconcile(project, [request], [], 10);
    const item = inbox.visible()!;
    inbox.resolve(item.key, 'allow', 'once', false, 20);
    inbox.restore(item);
    expect(inbox.visible()).toMatchObject({ key: 'p:1', ignored: false });
    expect(inbox.history(30)).toEqual([]);
  });
  it('retains an empty-action tool request when a resolution nudge reconciles it away', () => {
    const inbox = new PermissionInbox();
    const toolSearch = { ...request, id: 81, tool: 'ToolSearch', action: '' };
    inbox.reconcile(project, [toolSearch], [], 10);
    inbox.reconcile(project, [], [], 20);
    expect(inbox.pending()).toEqual([]);
    expect(inbox.history(20)[0]).toMatchObject({
      key: 'p:81',
      tool: 'ToolSearch',
      action: '',
      decision: 'external',
      resolvedAt: 20,
    });
    expect(inbox.resolve('p:81', 'allow', 'once', false, 30)).toBe(true);
    expect(inbox.resolve('p:81', 'allow', 'once', false, 40)).toBe(false);
    expect(inbox.history(40)).toEqual([
      expect.objectContaining({
        key: 'p:81',
        tool: 'ToolSearch',
        action: '',
        decision: 'allow',
        scope: 'once',
        resolvedAt: 30,
      }),
    ]);
  });
  it('counts only visible presentation time and pauses while hidden', () => {
    const timer = new VisiblePermissionTimer();
    expect(timer.tick('p:1', 15_000, 0)).toBe(15_000);
    expect(timer.tick('p:1', 15_000, 5_000)).toBe(10_000);
    timer.hide(5_000);
    expect(timer.tick('p:1', 15_000, 50_000)).toBe(10_000);
    expect(timer.tick('p:1', 15_000, 60_000)).toBe(0);
  });
  it('cancels one request without affecting valid fail-closed Settings', () => {
    const timer = new VisiblePermissionTimer();
    timer.tick('p:1', 15_000, 0);
    timer.cancel('p:1', 1_000);
    expect(timer.tick('p:1', 15_000, 20_000)).toBeUndefined();
    expect(parsePermissionAutomation({ action: 'allow', delayMs: 15_000 })).toEqual({
      action: 'allow',
      delayMs: 15_000,
    });
    expect(parsePermissionAutomation({ action: 'allow', delayMs: 12 })).toEqual({ action: 'allow', delayMs: 60_000 });
    expect(formatPermissionCountdown(61_001)).toBe('1:02');
  });
  it('offers an immediate 0 s delay for Auto-allow only (HS2-EBGCGW)', () => {
    expect(PERMISSION_DELAYS[0]).toBe(0);
    expect(permissionDelaysFor('allow')).toContain(0);
    expect(permissionDelaysFor('off')).toContain(0);
    expect(permissionDelaysFor('deny')).not.toContain(0);
    expect(permissionDelaysFor('deny')).toEqual(PERMISSION_DELAYS.slice(1));
    expect(PERMISSION_DELAYS.map(formatPermissionDelay)).toEqual([
      '0 seconds',
      '5 seconds',
      '15 seconds',
      '1 minute',
      '2 minutes',
      '5 minutes',
      '15 minutes',
      '60 minutes',
    ]);
    expect(formatPermissionDelay(1_000)).toBe('1 second');
    expect(parsePermissionAutomation({ action: 'allow', delayMs: 0 })).toEqual({ action: 'allow', delayMs: 0 });
    expect(parsePermissionAutomation({ action: 'off', delayMs: 0 })).toEqual({ action: 'off', delayMs: 0 });
    // Never deny without showing the request: a stored or switched-to deny + 0 s keeps the established 15-second fallback.
    expect(parsePermissionAutomation({ action: 'deny', delayMs: 0 })).toEqual({ action: 'deny', delayMs: 15_000 });
    expect(allowsImmediately({ action: 'allow', delayMs: 0 })).toBe(true);
    expect(allowsImmediately({ action: 'allow', delayMs: 15_000 })).toBe(false);
    expect(allowsImmediately({ action: 'off', delayMs: 0 })).toBe(false);
    expect(allowsImmediately({ action: 'deny', delayMs: 0 })).toBe(false);
    // HS2-42WS4Z: an orchestrator request is answered by a person only.
    expect(automationDecides({})).toBe(true);
    expect(
      automationDecides({
        orchestrator: {
          request_id: 'r',
          owner_checkout_id: 'o',
          owner_label: 'Launch',
          target_id: 't',
          target_label: 'API',
          action: 'tickets_write',
          operation_id: 'op',
        },
      }),
    ).toBe(false);
    // HS2-K99RB5: neither is a project-open setup refresh.
    expect(
      automationDecides({
        setup_refresh: { checkout_id: 'app', project_label: 'App', files: ['AGENTS.md'], fingerprint: 'f' },
      }),
    ).toBe(false);
    const timer = new VisiblePermissionTimer();
    expect(timer.isCancelled('p:1')).toBe(false);
    timer.cancel('p:1');
    expect(timer.isCancelled('p:1')).toBe(true);
    timer.remove('p:1');
    expect(timer.isCancelled('p:1')).toBe(false);
  });
  it('restores the 5-second choice for either action and counts visible time only (HS2-0XF17D)', () => {
    for (const action of ['off', 'allow', 'deny'] as const) {
      expect(permissionDelaysFor(action)).toContain(5_000);
      expect(parsePermissionAutomation({ action, delayMs: 5_000 })).toEqual({ action, delayMs: 5_000 });
    }
    expect(formatPermissionDelay(5_000)).toBe('5 seconds');
    const timer = new VisiblePermissionTimer();
    expect(timer.tick('five', 5_000, 0)).toBe(5_000);
    timer.hide(2_000);
    expect(timer.tick('five', 5_000, 20_000)).toBe(3_000);
    expect(timer.tick('five', 5_000, 22_999)).toBe(1);
    expect(timer.tick('five', 5_000, 23_000)).toBe(0);
    timer.remove('five');
    expect(timer.tick('five', 5_000, 30_000)).toBe(5_000);
  });
  it('rejects malformed and older-than-seven-days persisted history', () => {
    const week = 7 * 24 * 60 * 60 * 1000,
      now = week + 10;
    expect(parsePermissionHistory({ key: 'not-an-array' }, now)).toEqual([]);
    expect(
      parsePermissionHistory(
        [null, { key: 'valid', resolvedAt: 10 }, { key: 'expired', resolvedAt: 9 }, { key: 3, resolvedAt: 10 }],
        now,
      ),
    ).toEqual([{ key: 'valid', resolvedAt: 10 }]);
  });
  it('parses replayed resolution outcomes and safely degrades session scope', () => {
    expect(parsePermissionResolution('allow:always')).toEqual({ decision: 'allow', scope: 'always' });
    expect(parsePermissionResolution('deny:once')).toEqual({ decision: 'deny', scope: 'once' });
    expect(parsePermissionResolution('allow:session')).toEqual({ decision: 'allow', scope: 'once' });
    expect(parsePermissionResolution()).toBeUndefined();
  });
  it('uses explicit project identity before connection fallback', () => {
    const projects = [
        { ...project, stores: ['/p.hs2'] },
        { id: 'q', name: 'Other', root: '/q', stores: ['/q.hs2'], apiPath: '/q' },
      ],
      connections = [{ id: 'c', tool: 'Claude', project: '/p', role: 'main' as const, busy: true }];
    expect(permissionBelongsToProject({ ...request, project: '/q.hs2' }, connections, projects, 'p')).toBe(false);
    expect(permissionBelongsToProject({ ...request, project: '/p.hs2' }, connections, projects, 'p')).toBe(true);
    expect(permissionBelongsToProject(request, connections, projects, 'p')).toBe(true);
  });
  it('attributes a checkout permission identity to that checkout only (HS2-H8TDMP)', () => {
    const projects = [project, { id: 'q', name: 'Other', root: '/q', apiPath: '/q' }],
      viaConnection = [{ id: 'c', tool: 'Claude', project: 'checkout:q', role: 'main' as const, busy: true }];
    const asked = { ...request, project: 'checkout:p' };
    expect(permissionBelongsToProject(asked, [], projects, 'p')).toBe(true);
    expect(permissionBelongsToProject(asked, [], projects, 'q')).toBe(false);
    expect(permissionBelongsToProject({ ...request, project: undefined }, viaConnection, projects, 'q')).toBe(true);
    expect(permissionBelongsToProject({ ...request, project: undefined }, viaConnection, projects, 'p')).toBe(false);
    // An identity naming no open checkout belongs to no project; it is listed in machine scope (HS2-VA5MGY).
    expect(permissionBelongsToProject({ ...request, project: 'checkout:closed' }, [], projects, 'p')).toBe(false);
    expect(permissionBelongsToProject({ ...request, project: 'checkout:closed' }, [], projects, 'q')).toBe(false);
  });
  it('names the owner of an attributable request and none for an unattributed one (HS2-VA5MGY)', () => {
    const projects = [project, { id: 'q', name: 'Other', root: '/q', stores: ['/q.hs2'], apiPath: '/q' }];
    expect(permissionOwner({ ...request, project: 'checkout:q' }, [], projects)).toBe('q');
    expect(permissionOwner({ ...request, project: '/q.hs2' }, [], projects)).toBe('q');
    expect(permissionOwner({ ...request, project: '/p' }, [], projects)).toBe('p');
    expect(permissionOwner(request, [], projects)).toBeUndefined();
    expect(permissionOwner({ ...request, project: 'unregistered:/Users/synthetic/x' }, [], projects)).toBeUndefined();
    expect(permissionOwner({ ...request, project: 'checkout:closed' }, [], projects)).toBeUndefined();
  });
  it('scopes unattributed requests to their machine and counts them on no tab (HS2-VA5MGY)', () => {
    const binding = '01M5Y379SCRHHP6X4V523FXDJR',
      remote = {
        id: remoteProjectId(binding, 'r'),
        name: 'r',
        root: '',
        apiPath: '/r',
        remoteHost: ' synthetic-host ',
      };
    expect(permissionMachineScope(project)).toEqual({ id: 'machine:local', label: THIS_MACHINE_LABEL });
    expect(permissionMachineScope(remote)).toEqual({ id: `machine:${binding}`, label: 'synthetic-host' });
    expect(permissionMachineScope({ ...remote, remoteHost: undefined }).label).toBe('Remote machine');
    expect(permissionMachineCarrier('machine:local', [remote, project])).toBe(project);
    expect(permissionMachineCarrier(`machine:${binding}`, [project, remote])).toBe(remote);
    expect(permissionMachineCarrier('machine:other', [project])).toBeUndefined();
    expect(machinePermissionKey('machine:local', 4)).toBe('machine:local:4');

    const inbox = new PermissionInbox(),
      machine = permissionMachineScope(project),
      other = { ...project, id: 'q', name: 'Other', root: '/q', apiPath: '/q' };
    inbox.reconcile(project, [{ ...request, id: 1 }], [], 1);
    inbox.reconcile(project, [{ ...request, id: 2, action: 'unattributed' }], [], 2, machine);
    expect(inbox.pending().map((item) => [item.key, item.projectName, item.projectRoot, item.machineScope])).toEqual([
      ['p:1', 'Project', '/p', undefined],
      ['machine:local:2', THIS_MACHINE_LABEL, undefined, 'machine:local'],
    ]);
    const [own, onMachine] = inbox.pending();
    expect([
      permissionBadgesProjectTab(defined(own), 'p'),
      permissionBadgesProjectTab(defined(onMachine), 'p'),
    ]).toEqual([true, false]);
    expect([
      permissionShownInProject(defined(onMachine), 'p'),
      permissionShownInProject(defined(onMachine), 'q'),
    ]).toEqual([true, true]);
    expect([
      permissionShownInProject(defined(own), 'q'),
      automationDecides(defined(onMachine)),
      automationDecides(defined(own)),
    ]).toEqual([false, false, true]);
    // A project's reconcile never retires the machine requests it carries, and vice versa.
    expect(inbox.reconcile(project, [], [], 3)).toBe(true);
    expect(inbox.pending().map((item) => item.key)).toEqual(['machine:local:2']);
    inbox.reconcile(project, [{ ...request, id: 5 }], [], 4);
    expect(inbox.discardProject('p')).toBe(true);
    expect(inbox.pending().map((item) => item.key)).toEqual(['machine:local:2']);
    // A new carrier takes the request over; the same request is never listed twice.
    expect(inbox.reconcile(other, [{ ...request, id: 2, action: 'unattributed' }], [], 5, machine)).toBe(true);
    expect(inbox.pending()).toMatchObject([{ key: 'machine:local:2', projectId: 'q', receivedAt: 2 }]);
    expect(inbox.reconcile(other, [{ ...request, id: 2, action: 'unattributed' }], [], 6, machine)).toBe(false);
    // Identical-request groups never mix a machine request with its carrier's own request.
    inbox.reconcile(other, [{ ...request, id: 6, action: 'unattributed' }], [], 7);
    expect(inbox.identical('machine:local:2').map((item) => item.key)).toEqual(['machine:local:2']);
    expect(inbox.discardMachine('machine:local')).toBe(true);
    expect(inbox.discardMachine('machine:local')).toBe(false);
    expect(inbox.pending().map((item) => item.key)).toEqual(['q:6']);
    // A withdrawn machine request is retired into history as answered elsewhere.
    inbox.reconcile(other, [{ ...request, id: 8 }], [], 8, machine);
    inbox.reconcile(other, [], [], 9, machine);
    expect(inbox.history(9)[0]).toMatchObject({ key: 'machine:local:8', decision: 'external' });
  });
});

describe('chat-scoped answers and identical-request groups (HS2-JNHAYB)', () => {
  it('groups pending requests by project, chat, tool, and action, and shrinks as they resolve', () => {
    const inbox = new PermissionInbox();
    inbox.reconcile(
      project,
      [
        request,
        { ...request, id: 2 },
        { ...request, id: 3, connection: 'other-chat' },
        { ...request, id: 4, action: 'npm run lint' },
      ],
      [],
      10,
    );
    expect(inbox.identical('p:1').map((item) => item.key)).toEqual(['p:1', 'p:2']);
    expect(inbox.identical('p:3').map((item) => item.key)).toEqual(['p:3']);
    expect(inbox.identical('missing')).toEqual([]);
    inbox.resolve('p:1', 'allow', 'chat', false, 20);
    expect(inbox.identical('p:2').map((item) => item.key)).toEqual(['p:2']);
    expect(inbox.history(20)[0]).toMatchObject({ key: 'p:1', scope: 'chat' });
  });
  it('parses a chat resolution and filters remembered rules to the project', () => {
    expect(parsePermissionResolution('allow:chat')).toEqual({ decision: 'allow', scope: 'chat' });
    expect(parsePermissionResolution('deny:session')).toEqual({ decision: 'deny', scope: 'once' });
    const rules = [
      { project: `checkout:${project.id}`, tool: 'Bash', action: 'project', decision: 'allow', scope: 'always' },
      { project: '/p', tool: 'Bash', action: 'ls', decision: 'allow', scope: 'always' },
      { project: '/p/.hs2', connection: 'c', tool: 'Bash', action: 'ls', decision: 'deny', scope: 'chat' },
      { project: '/elsewhere', tool: 'Bash', action: 'ls', decision: 'allow', scope: 'session' },
    ] as const;
    const current = { ...project, stores: ['/p/.hs2'] };
    expect(projectPermissionRules(rules, current)).toEqual(rules.slice(0, 3));
    expect(projectPermissionRules(rules, { id: 'other', root: '/elsewhere', stores: [] })).toEqual([rules[3]]);
    expect(projectPermissionRules(rules, current)).toEqual(rules.slice(0, 3));
    expect(permissionRuleKey(rules[0])).not.toBe(permissionRuleKey(rules[1]));
  });
});

describe('minimized permission requests (HS2-Y1MACR)', () => {
  it('minimizes an identical group, shows the next request, and restores the group', () => {
    const inbox = new PermissionInbox();
    inbox.reconcile(project, [request, { ...request, id: 2 }, { ...request, id: 3, action: 'npm run lint' }], [], 1);
    expect(inbox.visible()?.key).toBe('p:1');
    expect(inbox.minimize('p:1', 20)).toBe(true);
    expect(inbox.minimize('p:missing')).toBe(false);
    expect(inbox.visible()?.key).toBe('p:3');
    expect(inbox.minimized().map((item) => [item.key, item.minimizedAt])).toEqual([['p:1', 20]]);
    // Still pending, so Notifications keeps listing the group.
    expect(inbox.pending()).toHaveLength(3);
    expect(inbox.restoreMinimized('p:2')).toBe(true);
    expect(inbox.restoreMinimized('p:2')).toBe(false);
    expect(inbox.minimized()).toEqual([]);
    expect(inbox.visible()?.key).toBe('p:1');
  });

  it('leaves the list when the request is answered elsewhere', () => {
    const inbox = new PermissionInbox();
    inbox.reconcile(project, [request], [], 1);
    inbox.minimize('p:1');
    inbox.reconcile(project, [], [], 2);
    expect(inbox.minimized()).toEqual([]);
  });
});
