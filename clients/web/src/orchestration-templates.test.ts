import { describe, expect, it } from 'vitest';

import {
  acceptedText,
  accessText,
  applyBanner,
  applyProblems,
  GOAL_LABEL_TITLE_CHARS,
  initialInputs,
  inputsToSend,
  localInputProblems,
  newApplyOperationId,
  parsePlanTemplate,
  parseTemplateApply,
  parseTemplateList,
  parseTemplatePreview,
  permissionRows,
  planningRows,
  problemText,
  savableGoalLabel,
  savableGoals,
  saveProblem,
  startWorkText,
  stepNumbers,
  stepText,
  unverifiedProfilesText,
} from './orchestration-templates';
import { defined } from './test-defined';
import { demoTemplateApply, demoTemplatePreview, demoTemplates } from './ux-demo/orchestration-fixtures';

it('HS2-QPY06D previews both milestone rules with the resolved project label', () => {
  const preview = parseTemplatePreview({
    steps: [
      {
        key: 'ship',
        target_id: 'web',
        title: 'Ship the page',
        milestones: [
          { target: 'api', milestone_id: 'API stable', rule: 'members_finished', gates: 'review' },
          { target: 'web', milestone_id: 'Preview check', rule: 'closed' },
        ],
      },
    ],
  });
  const line = stepText(defined(preview.steps[0]), {}, [
    { target_id: 'api', label: 'API' },
    { target_id: 'web', label: 'Web' },
  ]);
  expect(line).toContain('after all members of milestone “API stable” in API finish and pass CI and review');
  expect(line).toContain('after milestone “Preview check” in Web closes as completed');
});

/** The wire shape the server answers (`templates/list`), synthetic. */
const wire = {
  revision: 'R1',
  templates: [
    {
      template_id: 'T1',
      name: 'Feature',
      version: 2,
      state: 'active',
      inputs: [
        { key: 'feature', label: 'Feature', kind: 'text', required: true },
        { key: 'count', label: 'Count', kind: 'number' },
        { key: 'flag', label: 'Flag', kind: 'boolean', default: true },
        { key: 'odd', label: 'Odd', kind: 'colour' },
      ],
      goal: { title: '{{feature}}' },
      steps: [
        { key: 'a', target: '{{api}}', title: 'A', priority: 'high' },
        { key: 'b', target: 'T', title: 'B', ticket: 'create', after: [{ step: 'a', gates: 'review' }, { nope: 1 }] },
        { key: 'broken' },
      ],
    },
    { template_id: 'T2', name: 'Old', state: 'retired', goal: { title: 'x' }, steps: [] },
    { name: 'no id' },
  ],
  applies: [
    { operation_id: 'op-1', template_id: 'T1', template_name: 'Feature', template_version: 1, state: 'planning' },
    { operation_id: 'op-2', template_id: 'T1', state: 'unknown' },
  ],
};

describe('plan templates in the Orchestration view (HS2-A4RVYA)', () => {
  it('parses the list defensively: unknown kinds, broken steps and unknown states are left out', () => {
    const list = parseTemplateList(wire);
    expect(list.revision).toBe('R1');
    expect(list.templates.map((template) => template.template_id)).toEqual(['T1', 'T2']);
    const [feature, retired] = list.templates;
    expect(feature?.inputs.map((input) => input.key)).toEqual(['feature', 'count', 'flag']);
    expect(feature?.inputs[2]?.default).toBe(true);
    expect(feature?.steps.map((step) => [step.key, step.ticket])).toEqual([
      ['a', 'search'],
      ['b', 'create'],
    ]);
    expect(feature?.steps[1]?.after).toEqual([{ step: 'a', gates: 'review' }]);
    expect(feature?.goal_title).toBe('{{feature}}');
    expect(retired?.state).toBe('retired');
    expect(list.applies.map((apply) => apply.operation_id)).toEqual(['op-1']);
    expect(parseTemplateList(undefined)).toEqual({ templates: [], applies: [] });
    expect(parsePlanTemplate({ template_id: 'X' })).toBeUndefined();
  });

  it('starts inputs at their defaults and sends only what is set, numbers as numbers', () => {
    const template = defined(parseTemplateList(wire).templates[0]);
    const values = initialInputs(template);
    expect(values).toEqual({ feature: '', count: '', flag: true });
    expect(inputsToSend(template, values)).toEqual({ flag: true });
    expect(inputsToSend(template, { feature: '  Rate limits ', count: '3', flag: false })).toEqual({
      feature: 'Rate limits',
      count: 3,
      flag: false,
    });
    // A number field that is not a number is sent as typed, so the server names it.
    expect(inputsToSend(template, { count: 'three' })).toEqual({ count: 'three' });
  });

  it('keeps Apply disabled while a required input is empty or the preview names a problem', () => {
    const template = defined(parseTemplateList(wire).templates[0]);
    expect(localInputProblems(template, { feature: ' ' })).toEqual([{ code: 'input_missing', at: 'inputs.feature' }]);
    expect(localInputProblems(template, { feature: 'X' })).toEqual([]);
    const preview = {
      ...demoTemplatePreview(),
      template_id: 'T1',
      problems: [
        { code: 'input_invalid', at: 'inputs.count' },
        { code: 'input_missing', at: 'inputs.feature' },
        { code: 'target_unknown', at: 'steps[1].target' },
      ],
    };
    // The preview's missing-input problem is judged locally; an edited input waits for the next preview.
    expect(applyProblems(template, { feature: 'X', count: 'x' }, preview, new Set())).toEqual([
      { code: 'input_invalid', at: 'inputs.count' },
      { code: 'target_unknown', at: 'steps[1].target' },
    ]);
    expect(applyProblems(template, { feature: 'X', count: '4' }, preview, new Set(['count']))).toEqual([
      { code: 'target_unknown', at: 'steps[1].target' },
    ]);
    // A preview of another template counts for nothing.
    expect(applyProblems(template, { feature: 'X' }, { ...preview, template_id: 'T9' }, new Set())).toEqual([]);
    expect(applyProblems(template, { feature: '' }, undefined, new Set())).toEqual([
      { code: 'input_missing', at: 'inputs.feature' },
    ]);
  });

  it('words problems, steps, access and the planner flow', () => {
    const template = parseTemplateList(wire).templates[0];
    expect(problemText(template, { code: 'input_missing', at: 'inputs.feature' })).toBe('Feature needs a value.');
    expect(problemText(template, { code: 'target_unknown', at: 'steps[1].target' })).toBe(
      'Step 2 names a project this orchestration project does not include.',
    );
    expect(problemText(undefined, { code: 'choice_unknown', at: 'choices.zzz' })).toBe(
      'zzz names a step this template does not have.',
    );
    expect(problemText(undefined, { code: 'brand_new', at: '' })).toBe('Brand new.');
    const preview = demoTemplatePreview();
    expect(stepText(defined(preview.steps[0]))).toBe(
      'Find or create “Add rate-limit headers” · high priority · prefers claude · validated by contract-check',
    );
    expect(stepText(defined(preview.steps[1]))).toBe(
      'Find or create “Show rate-limit errors” · after api once its CI passes',
    );
    expect(stepText(defined(preview.steps[1]), stepNumbers(preview.steps))).toBe(
      'Find or create “Show rate-limit errors” · after step 1 once its CI passes',
    );
    expect(stepText({ ...defined(preview.steps[2]), after: [{ step: 'web', gates: 'none' }] })).toBe(
      'Create “Document rate limits” · after web once it is finished',
    );
    expect(accessText('asks')).toBe('Asks through the permission prompt');
    expect(permissionRows(preview)).toEqual([
      { label: 'Create Tickets in API', value: 'Allowed by a remembered rule' },
      { label: 'Create Tickets in Web', value: 'Asks through the permission prompt' },
    ]);
    // An AI session's apply also asks for each project.
    expect(
      permissionRows({ ...preview, targets: [{ ...defined(preview.targets[0]), apply: 'asks' }] }).map(
        (row) => row.label,
      ),
    ).toEqual(['Create Tickets in API', 'Apply for API']);
    expect(planningRows({ ...preview, wait_for_accept: false }).map((row) => row.value)).toEqual([
      'Proposes a plan for the new goal (Propose Plan)',
      'Within the Orchestration settings once it is planned, without waiting for an accept',
    ]);
    expect(
      planningRows({ ...preview, planning: 'update', placement_automatic: false }).map((row) => row.value),
    ).toEqual([
      'Drafts the new goal beside the running plan (Update Plan)',
      'After you review the plan and start orchestration',
    ]);
  });

  it('says what an apply did in every state', () => {
    expect(applyBanner(demoTemplateApply('planning'))).toMatchObject({
      tone: 'success',
      title: 'The Planner Is Adapting the Template',
    });
    expect(applyBanner({ ...demoTemplateApply('planning'), outcome: 'existing' }).title).toBe('Already Applied');
    expect(applyBanner({ ...demoTemplateApply('planning'), planning: 'update' }).detail).toContain('plan update');
    expect(applyBanner(demoTemplateApply('waiting_planner')).detail).toContain('is busy with another proposal');
    expect(
      applyBanner({ ...demoTemplateApply('waiting_planner'), reason: 'session_host_unavailable' }).detail,
    ).toContain('could not take it (session host unavailable)');
    // HS2-4BQACQ: a refused admission says why, with the machine's numbers and where to change the limit.
    const refused = {
      ...demoTemplateApply('waiting_planner'),
      reason: 'session_admission_refused',
      admission: { reason: 'above_cpu_ceiling', setting: 'max_cpu_percent', limit: 90, observed: 96 },
    };
    expect(applyBanner(refused)).toEqual({
      tone: 'warning',
      title: 'Waiting for the Planner',
      detail:
        'LCH-7 is open, but the machine did not start the planner. CPU load is 96%, above the 90% ceiling. ' +
        'Wait for the load to drop, or raise CPU Ceiling in Settings › Orchestration › Machine Defaults. ' +
        'Then apply again, or press Propose Plan or Update Plan: either plans every open goal.',
    });
    expect(
      applyBanner({ ...refused, admission: { reason: 'session_cap_reached', limit: 0, observed: 0 } }).detail,
    ).toContain('The machine’s session limit is 0, so no AI session may start.');
    // A record from before the detail was kept still says the machine refused, in words.
    const older = { ...refused, admission: undefined };
    expect(applyBanner(older).detail).toContain('The machine refused to start another AI session.');
    expect(applyBanner(older).detail).not.toContain('session admission refused');
    expect(applyBanner(demoTemplateApply('waiting_permission')).tone).toBe('info');
    expect(applyBanner(demoTemplateApply('denied')).tone).toBe('danger');
    const parsed = parseTemplateApply({
      operation_id: 'op',
      template_id: 'T1',
      snapshot: { name: 'Feature', version: 4 },
      state: 'waiting_planner',
      goal: { connection_id: 'c', native_id: 'n', slug: 'LCH-9', created: true },
      planning: 'update',
      permission_requests: ['r1', 7],
      outcome: 'applied',
    });
    expect(parsed).toEqual({
      operation_id: 'op',
      template_id: 'T1',
      template_name: 'Feature',
      template_version: 4,
      state: 'waiting_planner',
      goal: { connection_id: 'c', native_id: 'n', slug: 'LCH-9', created: true },
      planning: 'update',
      permission_requests: ['r1'],
      outcome: 'applied',
    });
    // HS2-4BQACQ: the admission detail is read when present and ignored when malformed.
    expect(
      parseTemplateApply({
        operation_id: 'op',
        template_id: 'T1',
        state: 'waiting_planner',
        reason: 'session_admission_refused',
        admission: { reason: 'session_cap_reached', setting: 'max_sessions', limit: 0, observed: 0 },
      })?.admission,
    ).toEqual({ reason: 'session_cap_reached', setting: 'max_sessions', limit: 0, observed: 0, tool: undefined });
    expect(
      parseTemplateApply({ operation_id: 'op', template_id: 'T1', state: 'waiting_planner', admission: { limit: 1 } }),
    ).not.toHaveProperty('admission');
  });

  it('parses the pre-run summary and keeps fresh operation ids within bounds', () => {
    const preview = parseTemplatePreview({
      template: { template_id: 'T1' },
      problems: [{ code: 'input_missing', at: 'inputs.feature' }, { at: 'x' }],
      goal_title: 'G',
      steps: [{ key: 'a', target_id: 'api', title: 'A', ticket: 'create' }, { key: 'b' }],
      skipped: ['c'],
      targets: [{ target_id: 'api', declared: true, steps: ['a'], apply: 'person', ticket_writes: 'odd' }],
      planning: 'update',
      placement_automatic: true,
    });
    expect(preview.problems).toEqual([{ code: 'input_missing', at: 'inputs.feature' }]);
    expect(preview.steps.map((step) => step.key)).toEqual(['a']);
    expect(preview.targets[0]).toMatchObject({ apply: 'person', ticket_writes: 'asks' });
    expect(preview.planning).toBe('update');
    expect(newApplyOperationId(() => 'abc')).toBe('tpl-abc');
    expect(newApplyOperationId(() => 'x'.repeat(400))).toHaveLength(140);
    expect(newApplyOperationId()).toMatch(/^tpl-[0-9a-f]{32}$/);
  });

  it('offers only open goals with steps to Save a Goal as Template…, and says why Save is disabled', () => {
    const goals = savableGoals({
      goals: [
        { connection_id: 'c', native_id: 'g1', slug: 'LCH-1', steps: 2 },
        { connection_id: 'c', native_id: 'g2', slug: 'LCH-2', steps: 0 },
        { native_id: 'g3', steps: 3 },
      ],
    });
    expect(goals).toEqual([{ connection_id: 'c', native_id: 'g1', slug: 'LCH-1', title: '', steps: 2 }]);
    const form = { goal: 'g1', name: 'Again', description: '', targetsAsInputs: false };
    expect(saveProblem(form, goals)).toBeUndefined();
    expect(saveProblem(form, [])).toBe('No open goal has plan steps to save yet');
    expect(saveProblem({ ...form, goal: 'g2' }, goals)).toBe('Choose a goal');
    expect(saveProblem({ ...form, name: '  ' }, goals)).toBe('Name the template');
    expect(saveProblem({ ...form, name: 'x'.repeat(201) }, goals)).toBe('Use a name of at most 200 characters');
    expect(savableGoals(undefined)).toEqual([]);
  });

  it('HS2-M7RXCB names goals by title in the Save a Goal as Template… select', () => {
    const [titled, untitled, long, one] = savableGoals({
      goals: [
        { connection_id: 'c', native_id: 'g1', slug: 'LCH-1', title: '  Rate limits for the API ', steps: 2 },
        { connection_id: 'c', native_id: 'g2', slug: 'LCH-2', steps: 3 },
        { connection_id: 'c', native_id: 'g3', slug: 'LCH-3', title: 'x'.repeat(200), steps: 4 },
        { connection_id: 'c', native_id: 'g4', slug: 'LCH-4', title: 'One step', steps: 1 },
      ],
    });
    expect(titled?.title).toBe('Rate limits for the API');
    expect(savableGoalLabel(defined(titled))).toBe('Rate limits for the API · LCH-1 · 2 steps');
    // An older server sends no title: the slug alone, as before.
    expect(savableGoalLabel(defined(untitled))).toBe('LCH-2 · 3 steps');
    const label = savableGoalLabel(defined(long));
    expect(label).toBe(`${'x'.repeat(GOAL_LABEL_TITLE_CHARS - 1)}… · LCH-3 · 4 steps`);
    expect(savableGoalLabel(defined(one))).toBe('One step · LCH-4 · 1 step');
    // A title of exactly the bound is not shortened, and characters are counted, not code units.
    expect(savableGoalLabel({ ...defined(long), title: '😀'.repeat(GOAL_LABEL_TITLE_CHARS) })).toBe(
      `${'😀'.repeat(GOAL_LABEL_TITLE_CHARS)} · LCH-3 · 4 steps`,
    );
    const family = '\u{1F469}\u200D\u{1F469}\u200D\u{1F467}';
    expect(savableGoalLabel({ ...defined(long), title: family.repeat(GOAL_LABEL_TITLE_CHARS + 1) })).toBe(
      `${family.repeat(GOAL_LABEL_TITLE_CHARS - 1)}… · LCH-3 · 4 steps`,
    );
  });

  it('HS2-K3ESZR words test profile problems with the profile and project, and names unchecked projects', () => {
    const preview = demoTemplatePreview();
    const template = demoTemplates()[0];
    const unknown = { code: 'validation_profile_unknown', at: 'steps[0].validation[0]' };
    expect(problemText(template, unknown, preview)).toBe(
      'Step 1 names the test profile “contract-check”, which API does not offer.',
    );
    // Without the preview, or pointing past its steps, the generic words name the step.
    expect(problemText(template, unknown)).toBe('Step 1 names a test profile its project does not offer.');
    expect(problemText(template, { ...unknown, at: 'steps[9].validation[0]' }, preview)).toBe(
      'Step 10 names a test profile its project does not offer.',
    );
    expect(problemText(template, { ...unknown, at: 'steps[0].validation[4]' }, preview)).toBe(
      'Step 1 names a test profile its project does not offer.',
    );
    const invalid = { code: 'validation_profiles_invalid', at: 'steps[1].validation' };
    expect(problemText(template, invalid, preview)).toBe(
      'Step 2 names test profiles, but the test profile file of Web has problems.',
    );
    // The wire parser keeps `profiles` only when it is a known value.
    const parsed = parseTemplatePreview({
      template: { template_id: 'T' },
      problems: [unknown],
      steps: [],
      targets: [
        { target_id: 'a', profiles: 'checked' },
        { target_id: 'b', profiles: 'unverified' },
        { target_id: 'c', profiles: 'later' },
        { target_id: 'd' },
      ],
    });
    expect(parsed.problems).toEqual([unknown]);
    expect(parsed.targets.map((target) => target.profiles)).toEqual(['checked', 'unverified', undefined, undefined]);
    expect(unverifiedProfilesText(preview)).toBeUndefined();
    const one = {
      ...preview,
      targets: preview.targets.map((target) => ({ ...target, profiles: 'unverified' as const })),
    };
    expect(unverifiedProfilesText(one)).toBe(
      'The test profiles of API and Web could not be checked now; the planner checks them when it plans.',
    );
    expect(
      unverifiedProfilesText({
        ...one,
        targets: [...one.targets, { ...defined(one.targets[0]), target_id: 'docs', label: undefined }],
      }),
    ).toBe('The test profiles of API, Web and docs could not be checked now; the planner checks them when it plans.');
    expect(unverifiedProfilesText({ ...one, targets: [defined(one.targets[0])] })).toBe(
      'The test profiles of API could not be checked now; the planner checks them when it plans.',
    );
  });

  it('demo templates parse back through the wire parser', () => {
    for (const template of demoTemplates())
      expect(
        parsePlanTemplate({
          ...template,
          goal: { title: template.goal_title },
        }),
      ).toEqual(template);
  });
});

describe('HS2-36XDDX Wait for Accept in Use Template…', () => {
  it('reads the setting as on unless the template turns it off', () => {
    const template = defined(parseTemplateList(wire).templates[0]);
    expect(template.wait_for_accept).toBe(true);
    const off = parseTemplateList({ ...wire, templates: [{ ...defined(wire.templates[0]), wait_for_accept: false }] });
    expect(off.templates[0]?.wait_for_accept).toBe(false);
    expect(parseTemplatePreview({}).wait_for_accept).toBe(true);
    expect(parseTemplatePreview({ wait_for_accept: false }).wait_for_accept).toBe(false);
  });

  it('says when the planned work starts for every placement and setting', () => {
    expect(startWorkText({ placement_automatic: false, wait_for_accept: true })).toBe(
      'After you review the plan and start orchestration',
    );
    expect(startWorkText({ placement_automatic: false, wait_for_accept: false })).toBe(
      'After you review the plan and start orchestration',
    );
    expect(startWorkText({ placement_automatic: true, wait_for_accept: true })).toBe(
      'After someone accepts the planned steps, within the Orchestration settings',
    );
    expect(startWorkText({ placement_automatic: true, wait_for_accept: false })).toBe(
      'Within the Orchestration settings once it is planned, without waiting for an accept',
    );
    const preview = demoTemplatePreview();
    expect(planningRows(preview).at(-1)).toEqual({
      label: 'Start Work',
      value: 'After someone accepts the planned steps, within the Orchestration settings',
    });
  });

  it('words the accept answer', () => {
    expect(acceptedText({ outcome: 'accepted', released: ['s1'] })).toBe(
      'Plan accepted: 1 step starts within the Orchestration settings.',
    );
    expect(acceptedText({ outcome: 'accepted', released: ['s1', 's2'] })).toBe(
      'Plan accepted: 2 steps start within the Orchestration settings.',
    );
    expect(acceptedText({ outcome: 'existing', released: [] })).toBe('The plan was already accepted.');
    expect(acceptedText(undefined)).toBe('The plan was already accepted.');
  });
});
