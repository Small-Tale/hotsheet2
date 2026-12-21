import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { foregroundColorVar } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { RadioGroup } from '@kerfjs/ui/radio-group';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { SunkenPanel } from '@kerfjs/ui/sunken-panel';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Mark, Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarText } from '@kerfjs/ui/toolbar-text';
import { attr, delegate, effect, signal } from 'kerfjs';
import { action } from 'kerfjs/actions';
import { createScope } from 'kerfjs/scope';
import { CircleHelp } from 'lucide';

import {
  type ConversationActivity,
  type ConversationMessage,
  type ConversationTurnProgress,
  conversationTurnProgress,
  conversationUsage,
} from '../ai-conversation';
import type { DriveContextUsage } from '../api';
import { AIConversation, type AIConversationProps } from '../components/ai-conversation';
import { wireAiConversation } from '../components/ai-conversation-interactions';
import { AIConversationToolbar } from '../components/ai-conversation-toolbar';
import { NoteRepairReview } from '../components/note-repair-review';
import { NotificationCard } from '../components/notification-card';
import { syncControlledOpen } from '../controlled-open';
import { expandedActivityGroups } from '../conversation-activity-disclosure';
import { conversationContextMessageIds } from '../conversation-context-menu';
import {
  type ConversationHistoryCursor,
  conversationSentHistory,
  stepConversationHistory,
} from '../conversation-history';
import { createConversationRowFocusContinuity } from '../conversation-row-focus';
import {
  type ConversationMessageSelection,
  conversationSelectionAfterPick,
  EMPTY_CONVERSATION_SELECTION,
  selectedConversationMessagesFor,
} from '../conversation-selection';
import { contextReadingView } from '../drive-context-reading';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import type { PermissionItem } from '../permission-notifications';
import { trackReactiveRead } from '../track-reactive-read';
import { DemoEvent } from './components/demo-event';
import { type DemoDevice, DeviceSetting } from './components/device-setting';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { sidebarEvent } from './project-sidebar-demo';
import { syncSettingsControls } from './settings-controls';

export type AIConversationScenario =
  | 'empty'
  | 'streaming'
  | 'running-tool'
  | 'stuck'
  | 'permission'
  | 'completed'
  | 'usage-unpriced'
  | 'failed'
  | 'limited'
  | 'interrupted'
  | 'saved'
  | 'repair-question'
  | 'repair-problem-design'
  | 'repair-highlight-design';
export const aiConversationScenario = signal<AIConversationScenario>('streaming');
// HS2-TTYCWS design v2: fixture-only state, entirely separate from the real note repair action.
const repairProblem = signal('');
const repairDetails = signal('');
const repairDesignDraft = signal('');
const repairDesignDiscussing = signal(false);
const repairChoices = [
  { value: 'formatting', label: 'Formatting is broken' },
  { value: 'duplicate', label: 'Duplicated text' },
  { value: 'section', label: 'Wrong section' },
  { value: 'other', label: 'Something else' },
];
const repairProblemName = attr('name', 'repair-design-problem');
const repairDetailsName = attr('name', 'repair-design-details');
const repairDesignActions = {
  cancel: action('demo-cancel-note-repair-problem'),
  proceed: action('demo-continue-note-repair-problem'),
  close: action('demo-close-note-repair-preview'),
  discuss: action('demo-discuss-note-repair-preview'),
  apply: action('demo-apply-note-repair-preview'),
};

function repairProblemDescription() {
  const choice = repairChoices.find((item) => item.value === repairProblem.value);
  return [choice?.value === 'other' ? undefined : choice?.label, repairDetails.value.trim()].filter(Boolean).join('. ');
}

function RepairProblemDesign() {
  return (
    <CatalogExample label="Design v2 — Problem Prompt" viewport={{ width: 'full' }}>
      <List gap="xs">
        <Text weight="strong" flush>
          Release check
        </Text>
        <Text flush>Build package package and confirm signature.</Text>
        <Row>
          <Button action="open-ai-conversation-demo">AI Fix This Note</Button>
        </Row>
      </List>
      <DialogSurface
        label="AI Fix This Note"
        size="small"
        rootAttributes={{
          'data-note-repair-problem-design': '',
          'data-controlled-open': String(aiConversationDemoOpen.value),
        }}
        footer={
          <Row gap="xs" hAlign="right" wrap>
            <Button emphasis="plain" action={repairDesignActions.cancel.value}>
              Cancel
            </Button>
            <Button
              emphasis="primary"
              action={repairDesignActions.proceed.value}
              disabled={!repairProblemDescription()}
            >
              Continue
            </Button>
          </Row>
        }
      >
        <List gap="m">
          <RadioGroup
            label="What's wrong with this note?"
            name={repairProblemName.value}
            value={repairProblem.value || undefined}
            choices={repairChoices}
          />
          <TextField
            name={repairDetailsName.value}
            label="Describe the Problem"
            hint="Choose a preset or enter details."
            value={repairDetails.value}
            multiline
            rows={3}
            placeholder="What should the AI fix?"
          />
        </List>
      </DialogSurface>
    </CatalogExample>
  );
}

function RepairHighlightDesign() {
  return (
    <section data-note-repair-highlight-design="">
      <NotificationCard
        identity={aiConversationProviderLabel()}
        projectName="Synthetic project"
        summary={{
          icon: CircleHelp,
          iconName: 'circle-help',
          label: 'AI waiting for your answer',
          color: foregroundColorVar('--wa-color-brand-fill-loud'),
        }}
        quietActions={
          <Button size="compact" emphasis="plain" action={repairDesignActions.close.value}>
            Close Without Applying
          </Button>
        }
        endActions={
          <Row gap="xs" vAlign="middle" hAlign="right" wrap>
            <Button size="compact" emphasis="secondary" tone="neutral" action={repairDesignActions.discuss.value}>
              Discuss
            </Button>
            <Button size="compact" emphasis="primary" tone="brand" action={repairDesignActions.apply.value}>
              Apply Changes
            </Button>
          </Row>
        }
      >
        <List gap="xs" textInsets="rl">
          <Text weight="strong" flush>
            Proposed changes
          </Text>
          <Text weight="strong" flush>
            Before
          </Text>
          <SunkenPanel ariaLabel="Before">
            <Text font="monospace" size="compact" wrap="anywhere" flush>
              Release check
              <br />
              <br />
              Build package package and confirm signature.
              <br />
              <br />
              Upload after review.
            </Text>
          </SunkenPanel>
          <Text weight="strong" flush>
            After
          </Text>
          <SunkenPanel ariaLabel="After">
            <Text font="monospace" size="compact" wrap="anywhere" flush>
              Release check
              <br />
              <br />
              Build <Mark>the package</Mark> and confirm <Mark>its signature</Mark>.<br />
              <br />
              Upload after review.
            </Text>
          </SunkenPanel>
          <Text flush>Removed the repeated word and clarified the sentence.</Text>
          <Text weight="strong" flush>
            Apply these changes to the note?
          </Text>
        </List>
      </NotificationCard>
    </section>
  );
}

/** Remote clients disable the host-only export and saved-conversation actions (HS2-NWWF1Z). */
export const aiConversationDevice = signal<DemoDevice>('host');
export const aiConversationDemoOpen = signal(true);
export const aiConversationPresentation = signal<'dialog' | 'embedded'>('dialog');
/** The embedded chat's measured height: the full stage, or a default-height drawer (HS2-SZZGC6). */
export const aiConversationChatHeight = signal<'full' | 'short'>('full');
/** The default drawer's chat height at 390x844 and 1280x800, which compacts the floating form. */
const SHORT_DRAWER_CHAT_HEIGHT = 262;
export const aiConversationSaveCount = signal(0);
/** Transcript selection, driven by the production plain / Cmd-Ctrl / Shift pick rules (HS2-WV88W3). */
export const aiConversationSelection = signal<ConversationMessageSelection>(EMPTY_CONVERSATION_SELECTION);
function demoSelectedMessageIds(messages: readonly ConversationMessage[]): string[] {
  return selectedConversationMessagesFor(messages, aiConversationSelection.value).map((message) => message.id);
}
export const aiConversationDraft = signal('Can you also explain the compatibility boundary?');
export const aiConversationProvider = signal('codex');
export const AI_CONVERSATION_PROVIDERS = [
  { id: 'codex', label: 'Codex' },
  { id: 'claude', label: 'Claude' },
] as const;
export function aiConversationProviderLabel(id = aiConversationProvider.value) {
  return AI_CONVERSATION_PROVIDERS.find((item) => item.id === id)?.label ?? id;
}

const completed: ConversationMessage[] = [
  {
    id: 'question-1',
    role: 'user',
    sequence: 0,
    content: 'Review the client connection flow in `api.ts`.',
    // Referenced files render as Kerf link Chips on both bubble tones (HS2-94T958).
    files: [
      {
        id: 'api-ts',
        filename: 'api.ts',
        mime_type: 'text/typescript',
        kind: 'attachment',
        url: '/ux-demo/fixtures/api.ts',
      },
    ],
  },
  {
    id: 'answer-1',
    role: 'assistant',
    // The turn's tool activity lands between the question and its answer.
    sequence: 3,
    status: 'completed',
    content:
      'The connection uses the project event stream, so the transcript updates without simple polling.\n\n- Turns stay in one session.\n- Permissions appear inline.',
    usage: { tokensIn: 18_234, tokensOut: 2_101, costUsd: 0.0423, model: 'codex-5.6' },
    files: [
      {
        id: 'connection-diagram',
        filename: 'connection-flow-diagram-with-a-long-descriptive-name.png',
        mime_type: 'image/png',
        kind: 'media',
        url: '/ux-demo/fixtures/connection-flow.png',
      },
    ],
  },
];
const activity: ConversationActivity[] = [
  {
    id: 'activity-1',
    tool: 'Codex',
    sequence: 1,
    kind: 'edit',
    summary: 'Edited the conversation state boundary',
    importance: 'normal',
  },
  {
    id: 'activity-2',
    tool: 'Codex',
    sequence: 2,
    kind: 'command',
    summary:
      "Codex ran `zsh -ic 'npm run test -- --project chromium --grep ai-conversation-activity-presentation-with-a-deliberately-long-filter'`",
    importance: 'normal',
  },
];
const permission: PermissionItem = {
  id: 42,
  connection: 'hotsheet-sidebar',
  tool: 'Bash',
  action: 'npm run test',
  always_allow_supported: true,
  key: 'demo:42',
  projectId: 'demo',
  projectName: 'Hot Sheet 2',
  agent: 'Codex',
  role: 'main worker',
  receivedAt: Date.now(),
  ignored: false,
};

function scenarioState() {
  const scenario = aiConversationScenario.value;
  if (scenario === 'empty') return { messages: [] as ConversationMessage[], busy: false, interruptible: false };
  if (scenario === 'saved') return { messages: completed, busy: false, interruptible: false };
  if (scenario === 'completed') return { messages: completed, busy: false, interruptible: false, activity };
  // HS2-YP9WXV: a note repair proposal, then the conversation's question about it.
  if (scenario === 'repair-problem-design')
    return { messages: [] as ConversationMessage[], busy: false, interruptible: false };
  if (scenario === 'repair-highlight-design')
    return {
      messages: [
        {
          id: 'repair-design-question',
          role: 'user' as const,
          content: `Fix this note. ${repairProblemDescription() || 'Duplicated text. Keep the original meaning.'}`,
        },
        {
          id: 'repair-design-answer',
          role: 'assistant' as const,
          status: 'completed' as const,
          content: 'I found a repeated word and suggest a small wording adjustment.',
        },
      ],
      busy: false,
      interruptible: false,
    };
  if (scenario === 'repair-question')
    return {
      messages: [
        { id: 'repair-question', role: 'user' as const, content: 'Use the note-repair skill to inspect one note.' },
        {
          id: 'repair-answer',
          role: 'assistant' as const,
          status: 'completed' as const,
          content: JSON.stringify({ note_id: 'synthetic-note', kind: 'feedback_needed' }),
        },
      ],
      busy: false,
      interruptible: false,
    };
  if (scenario === 'usage-unpriced')
    return {
      messages: completed.map((message) =>
        message.role === 'assistant'
          ? { ...message, usage: { tokensIn: 8_420, tokensOut: 943, model: 'unpriced-model' } }
          : message,
      ),
      busy: false,
      interruptible: false,
      activity,
    };
  if (scenario === 'interrupted')
    return {
      messages: [
        ...completed,
        { id: 'question-2', role: 'user' as const, content: 'Run the full suite.' },
        {
          id: 'answer-2',
          role: 'assistant' as const,
          status: 'interrupted' as const,
          content: 'Stopped before the suite completed.',
        },
      ],
      busy: false,
      interruptible: false,
    };
  if (scenario === 'failed' || scenario === 'limited')
    return {
      messages: [
        ...completed,
        { id: 'question-2', role: 'user' as const, content: 'Inspect the server.' },
        {
          id: 'answer-2',
          role: 'assistant' as const,
          status: 'failed' as const,
          content: 'The turn ended without output.',
        },
      ],
      busy: false,
      interruptible: false,
      // HS2-NAR3Y0: a provider at its limit; Continue names the next available one.
      error: scenario === 'limited' ? 'Codex reached its usage limit. It resets at 3:40 PM.' : 'The tool turn failed.',
    };
  const messages = [
    ...completed,
    { id: 'question-2', role: 'user' as const, content: 'Run the focused browser test.' },
    {
      id: 'answer-2',
      role: 'assistant' as const,
      status: 'streaming' as const,
      content: scenario === 'streaming' ? 'I found the production route and I’m checking its' : '',
    },
  ];
  return {
    messages,
    busy: true,
    interruptible: true,
    progress: scenario === 'permission' ? 'Waiting for permission…' : 'Running the focused browser test…',
    permissions: scenario === 'permission' ? [permission] : undefined,
    turnProgress: demoTurnProgress(scenario),
  };
}

/**
 * Deterministic running-turn progress (HS2-XV1VCR) through the production derivation: a fixed
 * clock stands in for the app's local render clock, and a fixed connection snapshot for the server.
 */
const DEMO_TURN_START = Date.UTC(2026, 9, 16, 9, 0, 0);
function demoTurnProgress(scenario: AIConversationScenario): ConversationTurnProgress | undefined {
  const tool = scenario === 'running-tool' || scenario === 'stuck',
    // Streaming: 3m 12s in, active now. Tool: Bash open for 2m 5s, last event 8s ago. Stuck: 6m silent.
    elapsed = scenario === 'stuck' ? 9 * 60_000 : 192_000,
    lastEventAt =
      DEMO_TURN_START + (scenario === 'stuck' ? 3 * 60_000 : scenario === 'running-tool' ? 184_000 : elapsed),
    connection = {
      busy: true,
      turn_id: 'demo-turn',
      turn_started_at_ms: DEMO_TURN_START,
      last_event_at_ms: lastEventAt,
      in_flight_tool: tool ? { name: 'Bash', started_at_ms: DEMO_TURN_START + 67_000, count: 1 } : undefined,
    };
  return conversationTurnProgress({ messages: [] }, connection, DEMO_TURN_START + elapsed, {
    waitingForPermission: scenario === 'permission',
  });
}

export function AIConversationDemo() {
  const state = scenarioState();
  const embedded = aiConversationPresentation.value === 'embedded';
  const conversation: AIConversationProps = {
    presentation: aiConversationPresentation.value,
    availableHeight: embedded && aiConversationChatHeight.value === 'short' ? SHORT_DRAWER_CHAT_HEIGHT : undefined,
    open: aiConversationDemoOpen.value,
    tool: aiConversationProviderLabel(),
    sessionId: '019-demo-session',
    selectionId: 'demo-conversation',
    selectedMessageIds: demoSelectedMessageIds(state.messages),
    messages: state.messages,
    // The saved transcript reopens a non-contiguous selection that left three messages out (HS2-BZB93V).
    skippedBefore: aiConversationScenario.value === 'saved' ? { 'answer-1': 3 } : undefined,
    draft:
      aiConversationScenario.value === 'repair-highlight-design' ? repairDesignDraft.value : aiConversationDraft.value,
    busy: state.busy,
    progress: state.progress,
    turnProgress: 'turnProgress' in state ? state.turnProgress : undefined,
    interruptible: state.interruptible,
    permissions: state.permissions,
    activity: state.activity,
    totalUsage: conversationUsage({ messages: state.messages }),
    error: state.error,
    // HS2-NAR3Y0: Continue names the next available provider while this one is at its limit.
    continueWith:
      aiConversationScenario.value === 'limited'
        ? { tool: 'claude', label: aiConversationProviderLabel('claude') }
        : undefined,
    feedbackAvailable: true,
    providerId: aiConversationProvider.value,
    providers: AI_CONVERSATION_PROVIDERS,
    canChangeProvider: true,
    model: 'gpt-5.6',
    effort: 'high',
    models: [
      { id: 'gpt-5.6', label: 'GPT-5.6' },
      { id: 'gpt-5.6-codex', label: 'GPT-5.6 Codex' },
    ],
    efforts: ['medium', 'high', 'xhigh'],
    canChangeModel: true,
    canChangeEffort: true,
    readOnly: aiConversationScenario.value === 'saved',
    savedSource: aiConversationScenario.value === 'saved' ? 'client-review.hotsheet-chat' : undefined,
    hostActionsAvailable: aiConversationDevice.value === 'host',
    prompt:
      aiConversationScenario.value === 'repair-question' ? (
        <NoteRepairReview
          noteId="synthetic-note"
          tool={aiConversationProviderLabel()}
          projectName="Hot Sheet 2"
          before="FEEDBACK NEEDED: choose a synthetic option"
          beforeKind="regular"
          preview={{
            proposal: { note_id: 'synthetic-note', kind: 'feedback_needed', explanation: 'Correct the note type.' },
            unavailable: [],
            patch: { note_id: 'synthetic-note', note_kind: 'feedback_needed' },
            changed: true,
          }}
        />
      ) : aiConversationScenario.value === 'repair-highlight-design' && !repairDesignDiscussing.value ? (
        <RepairHighlightDesign />
      ) : undefined,
  };
  if (aiConversationScenario.value === 'repair-problem-design') return <RepairProblemDesign />;
  // Embedded, the Kerf app-height viewport is the definite height the conversation fills. The
  // List stack owns the selected-message status row and flexing conversation (HS2-H1DRJB, HS2-0T1TM5).
  return (
    <>
      <CatalogExample label="Interactive" viewport={embedded ? { width: 'full', height: 'app' } : { width: 'full' }}>
        <List
          fill={embedded}
          gap="xs"
          className="ai-conversation-demo"
          rootAttributes={{
            role: 'region',
            'aria-label': 'AIConversation demo',
            'data-demo-presentation': aiConversationPresentation.value,
          }}
        >
          {aiConversationPresentation.value === 'dialog' && (
            <Button emphasis="primary" action={'open-ai-conversation-demo'}>
              Open Conversation
            </Button>
          )}
          <DemoEvent>
            {aiConversationSaveCount.value
              ? `Prepared ${aiConversationSaveCount.value} conversation export${aiConversationSaveCount.value === 1 ? '' : 's'}.`
              : ''}
          </DemoEvent>
          <List flex={embedded}>
            {/* The drawer renders these controls in its tab toolbar; this compact Kerf Toolbar stands in
              for that row and exposes the combined model/effort trigger (HS2-59F7WK, HS2-XWSXWD). */}
            {embedded && (
              <Toolbar
                density="compact"
                dividerSides="b"
                leading={<ToolbarText text="Drawer tab toolbar" size="small" />}
                trailing={<AIConversationToolbar {...conversation} />}
              />
            )}
            <AIConversation {...conversation} />
          </List>
        </List>
      </CatalogExample>
      {/* HS2-RH6AJ3: the driven chat's context reading in the drawer's tab toolbar trigger. */}
      {CONTEXT_READING_EXAMPLES.map(({ label, reading, compact }) => (
        <CatalogExample label={label} viewport={{ width: 'full' }}>
          <Toolbar
            density="compact"
            dividerSides="b"
            leading={<ToolbarText text="Drawer tab toolbar" size="small" />}
            trailing={
              <AIConversationToolbar
                {...conversation}
                presentation="embedded"
                readOnly={false}
                contextReading={contextReadingView(reading)}
                contextCompact={compact}
              />
            }
          />
        </CatalogExample>
      ))}
    </>
  );
}

const contextUsage = (used: number | null, window: number | null): DriveContextUsage => ({
  observed_at_ms: 0,
  availability: 'available',
  used_tokens: used,
  context_window_tokens: window,
});
const CONTEXT_READING_EXAMPLES: ReadonlyArray<{ label: string; reading: DriveContextUsage; compact?: boolean }> = [
  { label: 'Context Reading', reading: contextUsage(38_400, 272_000) },
  { label: 'Context Reading Near the Window', reading: contextUsage(231_000, 272_000) },
  { label: 'Context Reading Full', reading: contextUsage(264_000, 272_000) },
  { label: 'Context Reading Without a Window', reading: contextUsage(38_400, null) },
  { label: 'Context Reading in a Narrow Drawer', reading: contextUsage(264_000, 272_000), compact: true },
];

/** Restore the canonical conversation settings and sync the live controls (HS2-X1SM48). */
export function resetAIConversationDemo(root?: ParentNode): void {
  aiConversationPresentation.value = 'dialog';
  aiConversationChatHeight.value = 'full';
  aiConversationScenario.value = 'streaming';
  repairProblem.value = '';
  repairDetails.value = '';
  repairDesignDraft.value = '';
  repairDesignDiscussing.value = false;
  aiConversationSelection.value = EMPTY_CONVERSATION_SELECTION;
  aiConversationDevice.value = 'host';
  aiConversationDemoOpen.value = true;
  if (root)
    syncSettingsControls(root, 'ai-conversation', {
      values: {
        presentation: aiConversationPresentation.value,
        'chat-height': aiConversationChatHeight.value,
        scenario: aiConversationScenario.value,
        device: aiConversationDevice.value,
      },
    });
}

export function AIConversationSettings() {
  return (
    <DemoSettingsForm settings="ai-conversation">
      <Select
        name="presentation"
        label="Presentation"
        value={aiConversationPresentation.value}
        choices={[
          { value: 'dialog', label: 'Bottom Sheet' },
          { value: 'embedded', label: 'Embedded' },
        ]}
      />
      {aiConversationPresentation.value === 'embedded' && (
        <Select
          name="chat-height"
          label="Chat Height"
          value={aiConversationChatHeight.value}
          choices={[
            { value: 'full', label: 'Tall Chat' },
            { value: 'short', label: 'Short Drawer Chat' },
          ]}
        />
      )}
      <Select
        name="scenario"
        label="Public State"
        value={aiConversationScenario.value}
        choices={[
          { value: 'empty', label: 'Empty' },
          { value: 'streaming', label: 'Streaming' },
          { value: 'running-tool', label: 'Running a Tool' },
          { value: 'stuck', label: 'May Be Stuck' },
          { value: 'permission', label: 'Permission Requested' },
          { value: 'completed', label: 'Completed with Priced Usage' },
          { value: 'usage-unpriced', label: 'Completed with Unpriced Usage' },
          { value: 'failed', label: 'Failed' },
          { value: 'limited', label: 'At Its Limit' },
          { value: 'interrupted', label: 'Interrupted' },
          { value: 'saved', label: 'Saved Read-Only Transcript' },
          { value: 'repair-question', label: 'Note Repair Question' },
          { value: 'repair-problem-design', label: 'Note Repair Problem Prompt (Design v2)' },
          { value: 'repair-highlight-design', label: 'Note Repair Highlighted Preview (Design v2)' },
        ]}
      />
      <DeviceSetting value={aiConversationDevice.value} />
      {aiConversationPresentation.value === 'dialog' && (
        <Button type="button" action={'open-ai-conversation-demo'}>
          Open Conversation
        </Button>
      )}
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** Open the conversation surface, waiting a microtask for the controlled render to mount it. */
export function openAIConversationDemo(root: HTMLElement): void {
  aiConversationDemoOpen.value = true;
  queueMicrotask(() => {
    syncControlledOpen(root);
  });
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireAiConversationDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  const rowFocus = createConversationRowFocusContinuity(root.ownerDocument);
  let demoHistoryCursor: ConversationHistoryCursor | undefined;
  demoListeners.add(
    delegate(root, 'change', '[data-settings="ai-conversation"] [name="presentation"]', (_event, target) => {
      aiConversationPresentation.value = (target as FormControl).value as typeof aiConversationPresentation.value;
      openAIConversationDemo(root);
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="ai-conversation"] [name="chat-height"]', (_event, target) => {
      aiConversationChatHeight.value = (target as FormControl).value as typeof aiConversationChatHeight.value;
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="ai-conversation"] [name="scenario"]', (_event, target) => {
      aiConversationScenario.value = (target as FormControl).value as typeof aiConversationScenario.value;
      if (aiConversationScenario.value === 'repair-problem-design') {
        repairProblem.value = '';
        repairDetails.value = '';
      }
      repairDesignDraft.value = '';
      repairDesignDiscussing.value = false;
      aiConversationSelection.value = EMPTY_CONVERSATION_SELECTION;
      openAIConversationDemo(root);
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="ai-conversation"] [name="device"]', (_event, target) => {
      aiConversationDevice.value = (target as FormControl).value as DemoDevice;
      openAIConversationDemo(root);
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.openAiConversationDemo.selector, () => {
      openAIConversationDemo(root);
    }),
  );
  // The proposed note repair controls only advance synthetic demo states.
  demoListeners.add(
    delegate(root, 'change', repairProblemName.selector, (_event, target) => {
      repairProblem.value = (target as FormControl).value;
    }),
  );
  demoListeners.add(
    delegate(root, 'input', repairDetailsName.selector, (_event, target) => {
      repairDetails.value = (target as FormControl).value;
    }),
  );
  const closeRepairDesign = () => {
    aiConversationDemoOpen.value = false;
  };
  demoListeners.add(delegate(root, 'click', repairDesignActions.cancel.selector, closeRepairDesign));
  demoListeners.add(delegate(root, 'click', repairDesignActions.close.selector, closeRepairDesign));
  demoListeners.add(
    delegate(root, 'click', repairDesignActions.proceed.selector, () => {
      if (!repairProblemDescription()) return;
      aiConversationScenario.value = 'repair-highlight-design';
      repairDesignDraft.value = '';
      repairDesignDiscussing.value = false;
      syncSettingsControls(root, 'ai-conversation', { values: { scenario: aiConversationScenario.value } });
      openAIConversationDemo(root);
    }),
  );
  demoListeners.add(
    delegate(root, 'click', repairDesignActions.discuss.selector, () => {
      repairDesignDiscussing.value = true;
      queueMicrotask(() =>
        root.querySelector<HTMLElement>('[data-dialog-component="ai-conversation"] textarea')?.focus(),
      );
    }),
  );
  demoListeners.add(
    delegate(root, 'click', repairDesignActions.apply.selector, () => {
      sidebarEvent.value = 'Design mock: would apply the proposed note text.';
      closeRepairDesign();
    }),
  );
  const onProblemDialogClosed = (event: Event) => {
    if (
      event.target instanceof HTMLDialogElement &&
      event.target.hasAttribute('data-note-repair-problem-design') &&
      aiConversationScenario.value === 'repair-problem-design'
    )
      closeRepairDesign();
  };
  root.ownerDocument.addEventListener('close', onProblemDialogClosed, true);
  demoListeners.add(() => {
    root.ownerDocument.removeEventListener('close', onProblemDialogClosed, true);
  });
  // The selection actions use the production action attributes; the demo keeps its own range.
  demoListeners.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.clearConversationSelection.selector, () => {
      aiConversationSelection.value = EMPTY_CONVERSATION_SELECTION;
    }),
  );
  demoListeners.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.copyConversationSelection.selector, () => {
      sidebarEvent.value = `Copied ${demoSelectedMessageIds(scenarioState().messages).length} selected messages.`;
    }),
  );
  demoListeners.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.downloadConversationSelection.selector, () => {
      sidebarEvent.value = `Prepared download of ${demoSelectedMessageIds(scenarioState().messages).length} selected messages.`;
    }),
  );
  // The production AIConversation handlers, driving the fixture scenario (HS2-RWY78R).
  demoListeners.add(
    wireAiConversation(root, {
      rowFocus,
      onHidden: () => {
        aiConversationDemoOpen.value = false;
      },
      save: () => {
        aiConversationSaveCount.value++;
      },
      pickMessage: (_connectionId, messageId, modifiers) => {
        aiConversationSelection.value = conversationSelectionAfterPick(
          scenarioState().messages,
          aiConversationSelection.value,
          messageId,
          modifiers,
        );
        sidebarEvent.value = `Picked conversation message ${messageId}.`;
      },
      contextMessageIds: (_connectionId, messageId) =>
        conversationContextMessageIds(messageId, demoSelectedMessageIds(scenarioState().messages)),
      copyMessages: (_connectionId, messageIds) => {
        sidebarEvent.value = `Copied ${messageIds.length} context messages.`;
      },
      downloadMessages: (_connectionId, messageIds) => {
        sidebarEvent.value = `Prepared download of ${messageIds.length} context messages.`;
      },
      setDraft: (value) => {
        demoHistoryCursor = undefined;
        if (aiConversationScenario.value === 'repair-highlight-design') repairDesignDraft.value = value;
        else aiConversationDraft.value = value;
      },
      recallHistory: (direction, currentValue) => {
        const step = stepConversationHistory(
          conversationSentHistory(scenarioState().messages),
          demoHistoryCursor,
          direction,
          currentValue,
        );
        if (!step) return;
        demoHistoryCursor = step.cursor;
        aiConversationDraft.value = step.value;
        return step.value;
      },
      send: () => {
        aiConversationScenario.value = 'streaming';
      },
      stop: () => {
        aiConversationScenario.value = 'interrupted';
      },
      selectProvider: (id) => {
        if (!id) return;
        aiConversationProvider.value = id;
        sidebarEvent.value = `Switched conversation provider to ${aiConversationProviderLabel(id)}.`;
      },
      continueElsewhere: (_connectionId, tool) => {
        sidebarEvent.value = `Continued in a new ${aiConversationProviderLabel(tool)} chat; this one stays.`;
      },
      selectModel: (model) => {
        sidebarEvent.value = `Conversation model set to ${model}.`;
      },
      selectEffort: (effort) => {
        sidebarEvent.value = `Conversation effort set to ${effort}.`;
      },
      openManualModel: () => {
        sidebarEvent.value = 'Manual conversation model entry requested.';
      },
    }),
  );
  demoListeners.add(
    effect(() => {
      trackReactiveRead(aiConversationSelection.value);
      trackReactiveRead(expandedActivityGroups.value);
      queueMicrotask(() => {
        rowFocus.sync();
      });
    }),
  );
  return () => {
    demoListeners.dispose();
  };
}
/** The catalog entries this file renders (HS2-HMVBZW). */
export const demoModule: DemoModule = {
  entries: {
    'ai-conversation': {
      catalogExamples: true,
      Demo: AIConversationDemo,
      Settings: AIConversationSettings,
      reset: (root) => {
        resetAIConversationDemo(root);
        openAIConversationDemo(root);
      },
    },
  },
  wire: wireAiConversationDemo,
};
