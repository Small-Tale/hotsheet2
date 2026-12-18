import { afterEach, describe, expect, it, vi } from 'vitest';

import type { CheckoutGroupSummary } from '../server-response-parsers';
import { TicketGroupSettings, type TicketGroupSettingsProps } from './ticket-group-settings';
import { type TicketGroupSettingsBindings, wireTicketGroupSettings } from './ticket-group-settings-interactions';

const legacy: CheckoutGroupSummary = {
  id: 'Board drag',
  name: 'Board drag',
  count: 4,
  named: true,
  legacy: true,
  duplicate: false,
};

function mount(props: TicketGroupSettingsProps) {
  const root = document.createElement('div');
  root.innerHTML = String(TicketGroupSettings(props));
  document.body.replaceChildren(root);
  const bindings = {
    newGroup: vi.fn(),
    viewTickets: vi.fn(),
    rename: vi.fn(),
    merge: vi.fn(),
    remove: vi.fn(),
    mergeSelected: vi.fn(),
    removeSelected: vi.fn(),
    migrate: vi.fn(),
    chooseMergeDestination: vi.fn(),
    submitMerge: vi.fn(),
    cancelMerge: vi.fn(),
  } satisfies TicketGroupSettingsBindings;
  const dispose = wireTicketGroupSettings(root, bindings);
  const button = () => root.querySelector<HTMLButtonElement>('[data-action="migrate-settings-groups"]');
  return { bindings, dispose, button };
}

afterEach(() => {
  document.body.replaceChildren();
});

describe('wireTicketGroupSettings Migrate Groups… (HS2-9MDX5N)', () => {
  it('asks to migrate from the legacy-group notice, and stops after dispose', () => {
    const { bindings, dispose, button } = mount({ groups: [legacy] });
    button()!.click();
    expect(bindings.migrate).toHaveBeenCalledTimes(1);
    expect(bindings.remove).not.toHaveBeenCalled();
    dispose();
    button()!.click();
    expect(bindings.migrate).toHaveBeenCalledTimes(1);
  });

  it('does not ask while the action waits for a running group change', () => {
    const { bindings, button } = mount({ groups: [legacy], busyGroups: [legacy.id] });
    expect(button()!.disabled).toBe(true);
    button()!.click();
    expect(bindings.migrate).not.toHaveBeenCalled();
  });

  it('renders no action without legacy groups', () => {
    const { button } = mount({ groups: [{ ...legacy, id: '01M7P6A000', legacy: false }] });
    expect(button()).toBeNull();
  });
});
