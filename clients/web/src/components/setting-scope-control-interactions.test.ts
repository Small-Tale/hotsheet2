import { describe, expect, it, vi } from 'vitest';

import { settingScopeTarget, wireSettingScopeControls } from './setting-scope-control-interactions';

interface Registration {
  event: string;
  selector: string;
  handle: (event: Event, target: Element) => unknown;
}
const registrations = vi.hoisted(() => [] as Registration[]);
vi.mock('kerfjs', async (original) => ({
  ...(await original<typeof import('kerfjs')>()),
  delegate: (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    registrations.push({ event, selector, handle });
    return () => undefined;
  },
}));
const element = (dataset: Record<string, string>) => ({ dataset }) as unknown as Element;

describe('wireSettingScopeControls (HS2-8D5S9E)', () => {
  it('routes scope moves and resets with their key and scope, ignoring malformed targets', () => {
    const bindings = { move: vi.fn(), reset: vi.fn() };
    wireSettingScopeControls({} as HTMLElement, bindings);
    const handler = (selector: string) => registrations.find((item) => item.selector === selector)!.handle;
    handler('[data-action="move-setting-scope"]')(
      new Event('click'),
      element({ settingKey: 'k', settingScope: 'shared' }),
    );
    handler('[data-action="move-setting-scope"]')(
      new Event('click'),
      element({ settingKey: 'k', settingScope: 'browser' }),
    );
    handler('[data-action="reset-setting-scope"]')(
      new Event('click'),
      element({ settingKey: 'k', settingScope: 'local' }),
    );
    handler('[data-action="reset-setting-scope"]')(new Event('click'), element({ settingScope: 'local' }));
    expect(bindings.move.mock.calls).toEqual([['k', 'shared']]);
    expect(bindings.reset.mock.calls).toEqual([['k', 'local']]);
    expect(settingScopeTarget(element({ settingKey: 'k', settingScope: 'global' }))).toEqual({
      key: 'k',
      scope: 'global',
    });
  });
});
