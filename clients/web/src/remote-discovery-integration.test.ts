import { expect, it } from 'vitest';

import { pairedStartupFixture } from '../tests/remote-startup-fixture';
import { projectSessionRegistry } from './project-bridge';
import { defined } from './test-defined';

it('HS2-XYNRBG opens five paired-host projects through one live discovery and refuses a changed binding', async () => {
  const fixture = await pairedStartupFixture();
  try {
    const sessions = await Promise.all(fixture.checkouts.map(fixture.open));
    expect(fixture.discoveries()).toBe(1);
    expect(new Set(sessions.map((session) => session.id)).size).toBe(5);
    for (const session of sessions) expect(projectSessionRegistry().has(session.id)).toBe(true);
    const again = await fixture.open(defined(fixture.checkouts[0]));
    expect(again.id).toBe(defined(sessions[0]).id);
    expect(fixture.discoveries()).toBe(2);
    fixture.revokeOnNextConnection();
    await expect(fixture.open(defined(fixture.checkouts[0]))).rejects.toThrow(
      'Remote registry request failed. Check the server identity and pairing.',
    );
    expect(fixture.discoveries()).toBe(3);
    const revoked = await fixture.registry();
    expect(revoked.remote.revoked).toBe(true);
    expect(revoked.checkouts).toBeNull();
  } finally {
    await fixture.close();
  }
});
