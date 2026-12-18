/**
 * HS2-S3FKJ7: the orchestration line of a project's own tickets in its List and Columns. The project is
 * a target of an orchestration project on this machine; the server reads that plan from the target side
 * (`GET /checkouts/{checkout}/orchestration/target-lines`). One read when the ticket views show; while
 * the project is orchestrated, this machine's `tickets` channel pushes each change (HS2-PYP3P1), and a
 * server without the topic keeps a cursor long poll. Nothing polls on a timer, and a project nothing
 * orchestrates is read again only when its ticket views show again.
 */
import { effect, type ReadonlySignal, signal } from 'kerfjs';

import type { TicketRowContextLine } from '../components/ticket-row';
import type { Project } from '../interactions/types';
import { followTargetLines, type TargetLinesChannel } from '../orchestration-target-lines-feed';
import type { OrchestrationTargetLines } from '../orchestration-timeline';
import { targetLineKey, targetLineMap } from '../orchestration-timeline-board';
import { ORCHESTRATION_TARGET_LINES_TOPIC, orchestrationRemoteTargetLinesTopic } from '../realtime-protocol';
import { parseRemoteProjectId } from '../remote-projects/identity';

/** The two reads an API client offers for target lines (HS2-3D8D6V). */
export interface TargetLinesApi {
  orchestrationTargetLines: (
    checkout: string,
    after?: string,
    signal?: AbortSignal,
  ) => Promise<OrchestrationTargetLines>;
  orchestrationRemoteTargetLines: (
    registration: string,
    checkout: string,
    after?: string,
    signal?: AbortSignal,
  ) => Promise<OrchestrationTargetLines>;
}

/** HS2-SHBSQF: the two halves of a combined version, this machine's then the remote server's; `-` is unread. */
const COMBINED = '~';
const combinedVersion = (here?: OrchestrationTargetLines, there?: OrchestrationTargetLines) =>
  `${here?.version ?? '-'}${COMBINED}${there?.version ?? '-'}`;

/**
 * HS2-SHBSQF: one answer from both halves. This machine's lines win per ticket; the remote server's lines (what
 * other machines pushed to it, HS2-KB2Y51) fill the tickets this machine does not plan.
 */
export function mergeTargetLines(
  here: OrchestrationTargetLines | undefined,
  there: OrchestrationTargetLines | undefined,
): OrchestrationTargetLines {
  const mine = here?.lines ?? [],
    taken = new Set(mine.map((line) => targetLineKey(line.item.target.connection_id, line.item.target.native_id)));
  return {
    version: combinedVersion(here, there),
    orchestrated: Boolean(here?.orchestrated) || Boolean(there?.orchestrated),
    lines: [
      ...mine,
      ...(there?.lines ?? []).filter(
        (line) => !taken.has(targetLineKey(line.item.target.connection_id, line.item.target.native_id)),
      ),
    ],
  };
}

/**
 * HS2-CW8EY3: the remote server answers from its own point of view, so a line it reads as running on its own
 * machine (a pushed line, HS2-KB2Y51) runs on the remote host as this browser sees it. It reads as that host, the
 * way a paired server's placement always reads (§26.26); a line the remote server already places elsewhere keeps
 * its label. The version is untouched.
 */
export function fromRemoteServer(value: OrchestrationTargetLines, host: string | undefined): OrchestrationTargetLines {
  return {
    ...value,
    lines: value.lines.map((line) =>
      line.item.location === 'local'
        ? { ...line, item: { ...line.item, location: 'remote', machine_label: host } }
        : line,
    ),
  };
}

type Half = 'here' | 'there';

/** One server's half of a shown project's lines. */
export interface TargetLinesHalf {
  /** `here` is this machine's server; `there` is a remote project's own server. */
  readonly half: Half;
  readonly read: (after: string | undefined, signal: AbortSignal) => Promise<OrchestrationTargetLines>;
  /** HS2-PYP3P1: the `tickets` channel topic of this machine's server that pushes this half. */
  readonly live?: { readonly apiPath: string; readonly topic: string };
}

/**
 * HS2-3D8D6V, HS2-SHBSQF: where a shown project's lines come from. A local project asks its own server. A remote
 * project's tab with a local project open reads both halves: this machine's server, through that local project,
 * for the lines its orchestration projects plan through a remote binding (the plan never leaves this machine),
 * and the remote project's own server for the lines other machines pushed to it (HS2-KB2Y51). With no local
 * project open the tab asks the remote project's server alone. HS2-PYP3P1: this machine's half follows its
 * `tickets` channel topic; the remote server's route is machine-local there, so its half keeps the long poll.
 */
export function targetLinesHalvesFor(
  project: Project,
  open: readonly Project[],
  api: (apiPath: string) => TargetLinesApi,
): TargetLinesHalf[] {
  const remote = parseRemoteProjectId(project.id);
  if (!remote) {
    const own = api(project.apiPath);
    return [
      {
        half: 'here',
        read: (after, signal) => own.orchestrationTargetLines(project.id, after, signal),
        live: { apiPath: project.apiPath, topic: ORCHESTRATION_TARGET_LINES_TOPIC },
      },
    ];
  }
  const remoteServer = api(project.apiPath);
  const there: TargetLinesHalf = {
    half: 'there',
    read: (after, signal) =>
      remoteServer
        .orchestrationTargetLines(project.id, after, signal)
        .then((value) => fromRemoteServer(value, project.remoteHost)),
  };
  const local = open.find((candidate) => !parseRemoteProjectId(candidate.id));
  if (!local) return [there];
  const here = api(local.apiPath);
  return [
    {
      half: 'here',
      read: (after, signal) => here.orchestrationRemoteTargetLines(remote.bindingId, remote.checkoutId, after, signal),
      live: {
        apiPath: local.apiPath,
        topic: orchestrationRemoteTargetLinesTopic(remote.bindingId, remote.checkoutId),
      },
    },
    there,
  ];
}

export interface OrchestrationTargetLinesDependencies {
  /** The project whose ticket views show, or `undefined` while none does (another view, settings, no project). */
  readonly shown: ReadonlySignal<Project | undefined>;
  readonly halves: (project: Project) => readonly TargetLinesHalf[];
  /** HS2-PYP3P1: a server's `tickets` channel, by API path. Without one every half long polls. */
  readonly channel?: (apiPath: string) => TargetLinesChannel | undefined;
  readonly delay?: (ms: number, signal: AbortSignal) => Promise<void>;
  /**
   * Run the first read after the next paint, so a warm project switch paints its cached tickets (and the
   * lines last read for them) first (HS2-8YHY6V). Returns a cancel. Tests pass an immediate one.
   */
  readonly afterPaint?: (run: () => void) => () => void;
}

const afterNextPaint = (run: () => void) => {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const frame =
    typeof requestAnimationFrame === 'function'
      ? requestAnimationFrame(() => {
          timer = setTimeout(run, 0);
        })
      : undefined;
  if (frame === undefined) timer = setTimeout(run, 0);
  return () => {
    if (frame !== undefined) cancelAnimationFrame(frame);
    if (timer !== undefined) clearTimeout(timer);
  };
};

type Opening = { half: TargetLinesHalf; value: OrchestrationTargetLines } | { half: TargetLinesHalf; error: unknown };

export function createOrchestrationTargetLines(dependencies: OrchestrationTargetLinesDependencies) {
  /** The lines last read per project, so returning to a project paints them with its cached tickets. */
  const lines = signal<Readonly<Partial<Record<string, ReadonlyMap<string, TicketRowContextLine>>>>>({});
  let stop: (() => void) | undefined;
  const halt = () => {
    stop?.();
    stop = undefined;
  };
  const dispose = effect(() => {
    const project = dependencies.shown.value;
    halt();
    if (!project) return;
    const halves = dependencies.halves(project);
    const last: Partial<Record<Half, OrchestrationTargetLines>> = {};
    const apply = () => {
      const merged = mergeTargetLines(last.here, last.there);
      lines.value = {
        ...lines.peek(),
        [project.id]: merged.lines.length ? targetLineMap(merged.lines) : undefined,
      };
    };
    const follows: Array<() => void> = [];
    const controller = new AbortController();
    // The first read of every half decides: nothing orchestrates the project, so nothing follows it.
    const cancelRead = (dependencies.afterPaint ?? afterNextPaint)(() => {
      void Promise.all(
        halves.map((half): Promise<Opening> =>
          half.read(undefined, controller.signal).then(
            (value) => ({ half, value }),
            (error: unknown) => ({ half, error }),
          ),
        ),
      ).then((answers) => {
        if (controller.signal.aborted) return;
        for (const answer of answers) if ('value' in answer) last[answer.half.half] = answer.value;
        // A server without the route, or failed first reads everywhere, show no lines.
        if (answers.every((answer) => 'error' in answer)) return;
        apply();
        if (!answers.some((answer) => 'value' in answer && answer.value.orchestrated)) return;
        // Each half follows on its own: one that fails keeps its last answer while the other still follows.
        for (const answer of answers) {
          const { live } = answer.half;
          const channel = live ? dependencies.channel?.(live.apiPath) : undefined;
          follows.push(
            followTargetLines({
              read: answer.half.read,
              onValue: (value) => {
                last[answer.half.half] = value;
                apply();
              },
              ...(channel && live ? { channel, topic: live.topic } : {}),
              ...('value' in answer ? { initialVersion: answer.value.version } : {}),
              ...(dependencies.delay ? { delay: dependencies.delay } : {}),
            }),
          );
        }
      });
    });
    stop = () => {
      cancelRead();
      controller.abort();
      for (const follow of follows.splice(0)) follow();
    };
  });
  return {
    /** The line of one of the shown project's tickets, when an orchestration project plans it. */
    lineFor(projectId: string | undefined, ticket: { connection_id: string; native_id: string }) {
      if (projectId === undefined) return undefined;
      return lines.value[projectId]?.get(targetLineKey(ticket.connection_id, ticket.native_id));
    },
    dispose() {
      dispose();
      halt();
    },
  };
}

export type OrchestrationTargetLinesController = ReturnType<typeof createOrchestrationTargetLines>;
