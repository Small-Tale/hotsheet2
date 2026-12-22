import { providerSelection } from './ai-provider-defaults';
import type {
  AiCommandRun,
  AiProviderDefaults,
  AiToolDefaults,
  AiToolDescriptor,
  CommandDefinition,
  CommandRun,
  ToolConnection,
} from './api';
import { keptEffort } from './project-drive';

/** A streamed update may refresh the same run before its original POST returns. */
export function seedAiCommandRun(runs: CommandRun[], launched: CommandRun): CommandRun[] {
  return runs.some((run) => run.id === launched.id) ? runs : [launched, ...runs];
}

/** The toast after an AI command ran through its configured action (HS2-17Y2EC). */
export function aiCommandRunMessage(result: AiCommandRun, toolLabel: (tool: string) => string): string {
  const slug = result.ticket.slug;
  if (result.delivery === 'queued') return `Queued ${slug}.`;
  if (result.delivery === 'started') {
    const tool = result.run.launch?.tool;
    return `Started ${slug} in ${tool ? `a ${toolLabel(tool)}` : 'an AI'} session.`;
  }
  const reason = result.reason ? (RUN_FAILURE_REASONS[result.reason] ?? result.reason) : undefined;
  return `Queued ${slug}; no AI session could start it${reason ? ` (${reason})` : ''}.`;
}

/** Plain words for the host's hand-off failure codes; an unknown code is shown as sent. */
const RUN_FAILURE_REASONS: Record<string, string> = {
  ai_provider_unavailable: 'no AI tool is available',
  ai_handoff_failed: 'the AI session did not start',
  ticket_claimed: 'another worker holds the ticket',
  ticket_claim_failed: 'the ticket could not be claimed',
  ticket_source_unavailable: 'the ticket source is unavailable',
  ticket_unavailable: 'the ticket is unavailable',
  outside_focused_milestones: 'the ticket is outside the project’s focused milestones',
  milestone_focus_unavailable: 'the project’s work focus is unavailable',
};

export const HOTSHEET_SKILL_SIGNAL = '$hotsheet';

/** Manual and scheduled tickets share this provenance for the same-command guard (HS2-G5J2E7). */
export const customAiCommandTag = (commandId: string) => `hs2-command:${commandId}`;

export function customAiCommandTicket(command: CommandDefinition) {
  return {
    title: command.title.trim(),
    details: command.prompt?.trim() ?? '',
    category: 'task',
    priority: 'urgent',
    up_next: true,
    tags: [customAiCommandTag(command.id)],
  };
}

/** Choose one idle connection before sending. A failed send cannot establish a safe retry. */
export function customAiCommandSignal(
  connections: readonly ToolConnection[],
  command: Pick<CommandDefinition, 'tool' | 'model' | 'effort'>,
  defaults: AiToolDefaults,
  tools: readonly AiToolDescriptor[],
): { connection: ToolConnection; selection: AiProviderDefaults } | undefined {
  const [projectPreferred = defaults.tool, ...backups] = defaults.configured_tool_order ?? [
    defaults.tool,
    ...(defaults.fallback_tools ?? []),
  ];
  const preferred = (command.tool?.trim() || projectPreferred.trim()).toLowerCase();
  const candidates = new Set([preferred, ...backups.map((tool) => tool.trim().toLowerCase())]);
  for (const tool of candidates) {
    if (!tool) continue;
    const available = connections.filter(
      (connection) =>
        connection.tool.toLowerCase() === tool && !connection.busy && connection.actions?.includes('send_turn'),
    );
    const connection = available.find((item) => item.role === 'main') ?? available.at(0);
    if (!connection) continue;
    const descriptor = tools.find((item) => item.id.toLowerCase() === tool);
    const saved = providerSelection(defaults, tools, descriptor?.id ?? tool);
    const overrides = tool === preferred ? command : undefined;
    const model = overrides?.model ?? saved.model;
    const effort =
      overrides?.effort ??
      (model === saved.model
        ? saved.effort
        : keptEffort(descriptor?.models.find((item) => item.id === model)?.effort_levels, descriptor?.default_effort));
    return {
      connection,
      selection: {
        ...(model ? { model } : {}),
        ...(effort ? { effort } : {}),
        ...(saved.permission_mode ? { permission_mode: saved.permission_mode } : {}),
      },
    };
  }
  return undefined;
}
