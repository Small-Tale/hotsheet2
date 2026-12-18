import { parseRemoteProjectId } from './remote-projects/identity';

export type PermissionDecision = 'allow' | 'deny';
/** `chat` remembers the answer for the asking chat only, in memory (HS2-JNHAYB). */
export type PermissionScope = 'once' | 'chat' | 'always';
export type PermissionHistoryDecision = PermissionDecision | 'external';
export type PermissionAutomationAction = 'off' | 'allow' | 'deny';
export interface PermissionSecretSuggestion {
  start: number;
  end: number;
  label: string;
  placeholder: 'token' | 'quoted';
}

/**
 * HS2-XHQ1EH: what an orchestrator permission request concerns. The orchestration runtime
 * owns its state and remembered rules; `action` on the request is its one-sentence summary.
 */
export interface OrchestratorAsk {
  request_id: string;
  owner_checkout_id: string;
  owner_label: string;
  target_id: string;
  target_label: string;
  action: string;
  tool?: string;
  model?: string;
  operation_id: string;
  each_time?: boolean;
}
/**
 * HS2-K99RB5: what an "ask first" project-open refresh of generated AI tool files would change. Allow applies
 * exactly that update; the server asks again when the project changed meanwhile.
 */
export interface SetupRefreshAsk {
  checkout_id: string;
  project_label: string;
  files: string[];
  fingerprint: string;
}
/** HS2-XHQ1EH: a remembered orchestrator rule's key, as Settings → Permissions lists it. */
export interface OrchestratorRule {
  rule_id: string;
  owner_checkout_id: string;
  owner_label: string;
  target_id: string;
  target_label: string;
  action: string;
  tool?: string;
}

export interface WirePermissionRequest {
  id: number;
  project?: string;
  connection: string;
  tool: string;
  action: string;
  agent?: string;
  always_allow_supported?: boolean;
  suggestions?: PermissionSecretSuggestion[];
  /** HS2-XHQ1EH: `orchestrator` for an orchestration project's request; HS2-K99RB5: `setup_refresh`. */
  requester?: 'orchestrator' | 'setup_refresh';
  orchestrator?: OrchestratorAsk;
  setup_refresh?: SetupRefreshAsk;
}

/** HS2-XHQ1EH: who asks, for a card's identity line: the orchestrator and its project. */
export function orchestratorIdentity(orchestrator: OrchestratorAsk): { agent: string; role: string } {
  return { agent: 'Orchestrator', role: `${orchestrator.owner_label} orchestration` };
}

/** HS2-K99RB5: Hot Sheet itself asks before updating a project's generated AI tool files. */
export function setupRefreshIdentity(): { agent: string; role: string } {
  return { agent: 'Hot Sheet', role: 'AI tool setup' };
}

/** HS2-K99RB5: the card's detail line, naming each file the update writes or removes. */
export function setupRefreshDetails(ask: SetupRefreshAsk): string {
  return ask.files.join('\n');
}
export interface ToolConnection {
  id: string;
  tool: string;
  project: string;
  role: 'main' | 'worker' | 'drivespawned';
  busy: boolean;
}
export interface PermissionProject {
  id: string;
  name: string;
  root: string;
  stores?: string[];
  apiPath: string;
  /** HS2-CW8EY3: a remote tab's machine name; absent for a local project. */
  remoteHost?: string;
}
export interface PermissionItem extends WirePermissionRequest {
  key: string;
  /**
   * The owning project. For a machine-scope request (HS2-VA5MGY) it is the carrier tab, the first
   * open project on that machine, which only routes the one answer; no project tab counts it.
   */
  projectId: string;
  projectName: string;
  projectRoot?: string;
  agent: string;
  role: string;
  receivedAt: number;
  ignored: boolean;
  /** HS2-Y1MACR: when the request was minimized into the Minimized control; absent otherwise. */
  minimizedAt?: number;
  /**
   * HS2-VA5MGY: the machine scope of a request that names no open project. It is listed once, counted
   * by the toolbar bell and Notifications, and badges no project tab.
   */
  machineScope?: string;
}
export interface PermissionHistoryItem extends PermissionItem {
  decision: PermissionHistoryDecision;
  scope?: PermissionScope;
  resolvedAt: number;
  automatic?: boolean;
}
/** A remembered answer as the authenticated `GET /permissions/rules` route lists it. */
export interface PermissionRule {
  project: string;
  connection?: string;
  tool: string;
  action: string;
  /** Decrypted command/action, confined to the authenticated response and local view. */
  exact_action?: string;
  match_type?: 'exact' | 'template' | 'regex' | 'tool';
  pattern?: PermissionPattern;
  /** Legacy label retained for older clients, never used as the rule identity. */
  description?: string;
  decision: PermissionDecision;
  scope: 'chat' | 'session' | 'always';
  /** HS2-XHQ1EH: set for a remembered orchestrator rule; it is kept or forgotten only. */
  orchestrator?: OrchestratorRule;
}

export interface PermissionPattern {
  version: 1;
  kind: 'template' | 'regex';
  expression: string;
}

/** Remote tabs display the host's checkout without changing the rule's native write key. */
export function permissionRuleHasCheckoutOwner(ruleProject: string, projectId: string): boolean {
  if (ruleProject === `checkout:${projectId}`) return true;
  const remote = parseRemoteProjectId(projectId);
  return remote !== undefined && ruleProject === `checkout:${remote.checkoutId}`;
}

/** The remembered rules that belong to a checkout, including visible legacy store rules. */
export function projectPermissionRules(
  rules: readonly PermissionRule[],
  project: Pick<PermissionProject, 'id' | 'root' | 'stores'>,
): PermissionRule[] {
  return rules.filter(
    (rule) =>
      permissionRuleHasCheckoutOwner(rule.project, project.id) ||
      rule.project === project.id ||
      rule.project === project.root ||
      project.stores?.includes(rule.project),
  );
}

/** The identity a client uses to name one remembered rule (row keys and revoke targets). */
export function permissionRuleKey(rule: Pick<PermissionRule, 'project' | 'connection' | 'tool' | 'action'>): string {
  return JSON.stringify([rule.project, rule.connection ?? '', rule.tool, rule.action]);
}

export interface PermissionAutomation {
  action: PermissionAutomationAction;
  delayMs: number;
}

/**
 * Every automatic-decision delay. `0` is the immediate Auto-allow option (HS2-EBGCGW): the request is
 * allowed and recorded without ever presenting the popup. It is deliberately not offered for
 * Auto-deny; use {@link permissionDelaysFor} for the delays a given action may choose.
 */
export const PERMISSION_DELAYS = [0, 5_000, 15_000, 60_000, 120_000, 300_000, 900_000, 3_600_000] as const;
export const DEFAULT_PERMISSION_AUTOMATION: PermissionAutomation = { action: 'off', delayMs: 60_000 };
const IMMEDIATE_DENY_FALLBACK_DELAY = 15_000;

/** The delays the settings form offers for `action`; immediate (0 s) is Auto-allow only. */
export function permissionDelaysFor(action: PermissionAutomationAction): readonly number[] {
  return action === 'deny' ? PERMISSION_DELAYS.filter((value) => value > 0) : PERMISSION_DELAYS;
}

/** Human label for an automatic-decision delay, as shown in the "After visible for" select. */
export function formatPermissionDelay(value: number): string {
  if (value < 60_000) {
    const seconds = value / 1000;
    return `${seconds} second${seconds === 1 ? '' : 's'}`;
  }
  return `${value / 60_000} minute${value === 60_000 ? '' : 's'}`;
}

/** Whether `automation` allows a request immediately, so the popup must never be presented. */
export function allowsImmediately(automation: PermissionAutomation): boolean {
  return automation.action === 'allow' && automation.delayMs === 0;
}

/**
 * HS2-42WS4Z: whether a project's automatic decision (Auto-allow or Auto-deny after a delay, and
 * the Always review it continues into) may decide this request. An orchestrator request is answered
 * only by a person (docs/26 §26.7): it never starts a countdown and is never decided automatically.
 * Neither is a machine-scope request (HS2-VA5MGY): it belongs to no project, so no project's
 * automatic decision applies to it.
 */
export function automationDecides(
  item: Pick<PermissionItem, 'orchestrator' | 'machineScope' | 'setup_refresh'>,
): boolean {
  // HS2-K99RB5: the project-open setup refresh asks a person; no automatic decision answers it.
  return item.orchestrator === undefined && item.setup_refresh === undefined && item.machineScope === undefined;
}

/**
 * The open project a machine-wide request belongs to, or `undefined` when it names no open project:
 * no identity, an unregistered terminal, or a checkout that is not open here. Terminal and hook asks
 * carry the checkout permission identity (HS2-H8TDMP).
 */
export function permissionOwner(
  request: WirePermissionRequest,
  connections: ToolConnection[],
  projects: PermissionProject[],
): string | undefined {
  const identity = request.project || connections.find((item) => item.id === request.connection)?.project;
  if (!identity) return undefined;
  return projects.find(
    (item) =>
      item.id === identity ||
      identity === `checkout:${item.id}` ||
      item.root === identity ||
      item.stores?.includes(identity),
  )?.id;
}

/**
 * Whether `currentId` owns the request. An unattributed request belongs to no project; it is listed
 * once in its machine scope instead of once per open project (HS2-VA5MGY).
 */
export function permissionBelongsToProject(
  request: WirePermissionRequest,
  connections: ToolConnection[],
  projects: PermissionProject[],
  currentId: string,
): boolean {
  return permissionOwner(request, connections, projects) === currentId;
}

/** The label of the local machine scope that lists unattributed requests (HS2-VA5MGY). */
export const THIS_MACHINE_LABEL = 'This machine';

export interface PermissionMachineScope {
  /** `machine:local`, or `machine:<binding id>` for a remote machine's tabs. */
  id: string;
  label: string;
}

/**
 * HS2-VA5MGY: the machine whose machine-wide `GET /permissions` a project tab reads. Local tabs share
 * `machine:local`; a remote machine's tabs share its reviewed binding and are labelled with its name.
 */
export function permissionMachineScope(project: Pick<PermissionProject, 'id' | 'remoteHost'>): PermissionMachineScope {
  const remote = parseRemoteProjectId(project.id);
  if (!remote) return { id: 'machine:local', label: THIS_MACHINE_LABEL };
  return { id: `machine:${remote.bindingId}`, label: project.remoteHost?.trim() || 'Remote machine' };
}

/** HS2-VA5MGY: the inbox key of a machine-scope request. */
export function machinePermissionKey(scopeId: string, requestId: number | string): string {
  return `${scopeId}:${requestId}`;
}

/**
 * HS2-VA5MGY: the open tab that carries a machine scope's requests, the first open project on that
 * machine in tab order. It routes the answer, so the answer still posts once.
 */
export function permissionMachineCarrier<T extends Pick<PermissionProject, 'id' | 'remoteHost'>>(
  scopeId: string,
  projects: readonly T[],
): T | undefined {
  return projects.find((item) => permissionMachineScope(item).id === scopeId);
}

/**
 * HS2-VA5MGY: whether a project's toolbar bell and Notifications view list `item`: its own requests and
 * every machine-scope request. A project tab's badge counts only its own requests.
 */
export function permissionShownInProject(
  item: Pick<PermissionItem, 'projectId' | 'machineScope'>,
  projectId: string,
): boolean {
  return item.machineScope !== undefined || item.projectId === projectId;
}

/** HS2-VA5MGY: whether a project tab's bell counts `item`; machine-scope requests badge no tab. */
export function permissionBadgesProjectTab(
  item: Pick<PermissionItem, 'projectId' | 'machineScope'>,
  projectId: string,
): boolean {
  return item.machineScope === undefined && item.projectId === projectId;
}

export function parsePermissionAutomation(raw: unknown): PermissionAutomation {
  if (!raw || typeof raw !== 'object') return DEFAULT_PERMISSION_AUTOMATION;
  const value = raw as Partial<PermissionAutomation>;
  const action = value.action === 'allow' || value.action === 'deny' ? value.action : 'off';
  const delayMs = PERMISSION_DELAYS.includes(value.delayMs as (typeof PERMISSION_DELAYS)[number])
    ? value.delayMs!
    : 60_000;
  // Immediate (0 s) is Auto-allow only; a deny (for example after switching from Auto-allow 0 s)
  // keeps the established 15-second fallback rather than denying without showing the request (HS2-0XF17D).
  return { action, delayMs: action === 'deny' && delayMs === 0 ? IMMEDIATE_DENY_FALLBACK_DELAY : delayMs };
}

export function parsePermissionHistory(raw: unknown, now = Date.now()): PermissionHistoryItem[] {
  if (!Array.isArray(raw)) return [];
  const cutoff = now - 7 * 24 * 60 * 60 * 1000;
  return raw
    .filter(
      (item): item is PermissionHistoryItem =>
        Boolean(item) &&
        typeof item === 'object' &&
        typeof (item as PermissionHistoryItem).key === 'string' &&
        typeof (item as PermissionHistoryItem).resolvedAt === 'number' &&
        (item as PermissionHistoryItem).resolvedAt >= cutoff,
    )
    .slice(-200);
}

export function formatPermissionCountdown(milliseconds: number): string {
  const total = Math.ceil(Math.max(0, milliseconds) / 1000);
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, '0')}`;
}

export function parsePermissionResolution(
  message?: string,
): { decision: PermissionDecision; scope: PermissionScope } | undefined {
  const [decision, scope] = message?.split(':') ?? [];
  if (decision !== 'allow' && decision !== 'deny') return undefined;
  return { decision, scope: scope === 'always' ? 'always' : scope === 'chat' ? 'chat' : 'once' };
}

export class PermissionInbox {
  private pendingItems = new Map<string, PermissionItem>();
  private historyItems: PermissionHistoryItem[];
  constructor(history: unknown = []) {
    this.historyItems = parsePermissionHistory(history);
  }
  pending() {
    return [...this.pendingItems.values()].sort((a, b) => a.receivedAt - b.receivedAt);
  }
  history(now = Date.now()) {
    const cutoff = now - 7 * 24 * 60 * 60 * 1000;
    return this.historyItems
      .map((item, index) => ({ item, index }))
      .filter(({ item }) => item.resolvedAt >= cutoff)
      .sort((a, b) => b.item.resolvedAt - a.item.resolvedAt || b.index - a.index)
      .map(({ item }) => item);
  }
  visible() {
    return this.pending().find((item) => !item.ignored);
  }
  /**
   * Pending requests identical to `key`'s — same project, chat, tool, and action — oldest first,
   * including `key` itself (HS2-JNHAYB). The popup shows them as one group and one answer covers it.
   */
  identical(key: string) {
    const item = this.pendingItems.get(key);
    if (!item) return [];
    return this.pending().filter(
      (other) =>
        other.projectId === item.projectId &&
        other.machineScope === item.machineScope &&
        other.connection === item.connection &&
        other.tool === item.tool &&
        other.action === item.action,
    );
  }
  /**
   * Replace `project`'s pending requests with `requests`. With `machine` (HS2-VA5MGY) they are that
   * machine's unattributed requests instead: each is keyed once by the machine scope and carried by
   * `project`, and only that scope's earlier requests are retired.
   */
  reconcile(
    project: PermissionProject,
    requests: WirePermissionRequest[],
    connections: ToolConnection[],
    now = Date.now(),
    machine?: PermissionMachineScope,
  ) {
    let changed = false;
    const keyOf = (request: WirePermissionRequest) =>
      machine ? machinePermissionKey(machine.id, request.id) : `${project.id}:${request.id}`;
    const owned = (item: PermissionItem) =>
      machine ? item.machineScope === machine.id : item.machineScope === undefined && item.projectId === project.id;
    const currentKeys = new Set(requests.map(keyOf));
    for (const item of this.pending())
      if (owned(item) && !currentKeys.has(item.key)) {
        this.pendingItems.delete(item.key);
        this.record({ ...item, decision: 'external', resolvedAt: now });
        changed = true;
      }
    for (const request of requests) {
      const key = keyOf(request),
        existing = this.pendingItems.get(key),
        connection = connections.find((item) => item.id === request.connection);
      // HS2-XHQ1EH: an orchestrator request has no tool connection; it names its project.
      const identity = request.orchestrator
        ? orchestratorIdentity(request.orchestrator)
        : request.setup_refresh
          ? setupRefreshIdentity()
          : undefined;
      if (!existing) {
        this.pendingItems.set(key, {
          ...request,
          key,
          projectId: project.id,
          projectName: machine?.label ?? project.name,
          projectRoot: machine ? undefined : project.root,
          ...(machine ? { machineScope: machine.id } : {}),
          agent: identity?.agent ?? displayAgent(connection?.tool || request.agent),
          role:
            identity?.role ??
            (connection?.role === 'worker' ? 'worker' : connection?.role === 'main' ? 'main worker' : ''),
          receivedAt: now,
          ignored: false,
        });
        changed = true;
        continue;
      }
      const next = {
        ...existing,
        ...request,
        // A machine-scope request follows its carrier when the first tab on that machine changes.
        projectId: project.id,
        projectName: machine?.label ?? project.name,
        projectRoot: machine ? undefined : project.root,
        agent: identity?.agent ?? displayAgent(connection?.tool || request.agent || existing.agent),
        role:
          identity?.role ??
          (connection?.role === 'worker' ? 'worker' : connection?.role === 'main' ? 'main worker' : ''),
      };
      if (
        existing.projectId !== next.projectId ||
        existing.connection !== next.connection ||
        existing.tool !== next.tool ||
        existing.action !== next.action ||
        existing.always_allow_supported !== next.always_allow_supported ||
        existing.projectName !== next.projectName ||
        existing.projectRoot !== next.projectRoot ||
        existing.agent !== next.agent ||
        existing.role !== next.role
      ) {
        this.pendingItems.set(key, next);
        changed = true;
      }
    }
    return changed;
  }
  /** Drop a project's own pending requests; the machine-scope requests it carries stay (HS2-VA5MGY). */
  discardProject(projectId: string) {
    let changed = false;
    for (const item of this.pendingItems.values())
      if (item.machineScope === undefined && item.projectId === projectId) {
        this.pendingItems.delete(item.key);
        changed = true;
      }
    return changed;
  }
  /** HS2-VA5MGY: drop a machine scope's pending requests once no open tab reads that machine. */
  discardMachine(scopeId: string) {
    let changed = false;
    for (const item of this.pendingItems.values())
      if (item.machineScope === scopeId) {
        this.pendingItems.delete(item.key);
        changed = true;
      }
    return changed;
  }
  ignore(key: string) {
    const item = this.pendingItems.get(key);
    if (item) this.pendingItems.set(key, { ...item, ignored: true });
  }
  present(key: string) {
    const item = this.pendingItems.get(key);
    if (item) this.pendingItems.set(key, { ...item, ignored: false, minimizedAt: undefined });
  }
  /**
   * HS2-Y1MACR: put a request and its identical group aside, unanswered, into the Minimized control.
   * The popup skips them, so a later request shows as usual; Notifications still lists them.
   */
  minimize(key: string, now = Date.now()) {
    const group = this.identical(key);
    for (const item of group) this.pendingItems.set(item.key, { ...item, ignored: true, minimizedAt: now });
    return group.length > 0;
  }
  /** Show a minimized request's group again. */
  restoreMinimized(key: string) {
    const group = this.identical(key).filter((item) => item.minimizedAt !== undefined);
    for (const item of group) this.present(item.key);
    return group.length > 0;
  }
  /** One minimized request per identical group, oldest minimized first. */
  minimized() {
    const listed = new Set<string>();
    return this.pending()
      .filter((item) => item.minimizedAt !== undefined)
      .filter((item) => {
        const group = JSON.stringify([item.projectId, item.machineScope, item.connection, item.tool, item.action]);
        if (listed.has(group)) return false;
        listed.add(group);
        return true;
      })
      .sort((a, b) => (a.minimizedAt ?? 0) - (b.minimizedAt ?? 0));
  }
  resolve(key: string, decision: PermissionDecision, scope: PermissionScope, automatic = false, now = Date.now()) {
    const item = this.pendingItems.get(key);
    if (!item) {
      // A collection refresh can observe the empty queue before the resolution event.
      // Replace only that provisional external history with the server's known answer.
      const external = this.historyItems.find((value) => value.key === key && value.decision === 'external');
      if (!external) return false;
      this.record({ ...external, decision, scope, resolvedAt: now, automatic });
      return true;
    }
    this.pendingItems.delete(key);
    this.record({ ...item, decision, scope, resolvedAt: now, automatic });
    return true;
  }
  removeExternal(key: string, now = Date.now()) {
    const item = this.pendingItems.get(key);
    if (!item) return false;
    this.pendingItems.delete(key);
    this.record({ ...item, decision: 'external', resolvedAt: now });
    return true;
  }
  restore(item: PermissionItem) {
    this.historyItems = this.historyItems.filter((value) => value.key !== item.key);
    this.pendingItems.set(item.key, { ...item, ignored: false });
  }
  private record(item: PermissionHistoryItem) {
    this.historyItems = [...this.historyItems.filter((value) => value.key !== item.key), item].slice(-200);
  }
}

function displayAgent(agent?: string) {
  if (!agent) return 'AI tool';
  if (agent.toLowerCase() === 'codex') return 'Codex';
  if (agent.toLowerCase() === 'claude') return 'Claude';
  return agent;
}

export class VisiblePermissionTimer {
  private remaining = new Map<string, number>();
  private active?: { key: string; at: number };
  private cancelled = new Set<string>();
  show(key: string, delayMs: number, now = Date.now()) {
    if (!this.remaining.has(key)) this.remaining.set(key, delayMs);
    this.active = { key, at: now };
  }
  hide(now = Date.now()) {
    this.consume(now);
    this.active = undefined;
  }
  cancel(key: string, now = Date.now()) {
    this.consume(now);
    this.cancelled.add(key);
    if (this.active?.key === key) this.active = undefined;
  }
  isCancelled(key: string) {
    return this.cancelled.has(key);
  }
  remove(key: string) {
    this.remaining.delete(key);
    this.cancelled.delete(key);
    if (this.active?.key === key) this.active = undefined;
  }
  tick(key: string, delayMs: number, now = Date.now()) {
    if (this.cancelled.has(key)) return undefined;
    if (this.active?.key !== key) {
      this.hide(now);
      this.show(key, delayMs, now);
    }
    this.consume(now);
    if (this.active) this.active.at = now;
    return this.remaining.get(key) ?? delayMs;
  }
  private consume(now: number) {
    if (!this.active) return;
    const value = this.remaining.get(this.active.key) ?? 0;
    this.remaining.set(this.active.key, Math.max(0, value - (now - this.active.at)));
    this.active.at = now;
  }
}
