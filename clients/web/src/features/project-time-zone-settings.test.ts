import { describe, expect, it, vi } from 'vitest';

import type { TimeZoneSettings } from '../api';
import { defined } from '../test-defined';
import { createProjectTimeZoneSettings } from './project-time-zone-settings';

interface Pending {
  resolve: (value: TimeZoneSettings) => void;
  reject: (reason: Error) => void;
}

/** A client whose answers the test releases in any order. */
function deferredClient() {
  const reads: Pending[] = [],
    saves: (Pending & { zone: string })[] = [];
  return {
    reads,
    saves,
    client: {
      timeZoneSettings: vi.fn(
        () => new Promise<TimeZoneSettings>((resolve, reject) => reads.push({ resolve, reject })),
      ),
      saveTimeZoneSettings: vi.fn(
        (_projectId: string, zone: string) =>
          new Promise<TimeZoneSettings>((resolve, reject) => saves.push({ resolve, reject, zone })),
      ),
    },
  };
}

describe('project time zone settings controller (HS2-SZF152)', () => {
  it('loads the zone in effect, then a choice shows at once and saves', async () => {
    const { client, reads, saves } = deferredClient();
    const settings = createProjectTimeZoneSettings({ client: () => client });
    expect(settings.view('p')).toMatchObject({ timeZone: undefined, loading: true });
    const loaded = settings.refresh('p');
    expect(settings.view('p').loading).toBe(true);
    defined(reads[0]).resolve({ time_zone: 'UTC' });
    await loaded;
    expect(settings.view('p')).toEqual({ timeZone: 'UTC', loading: false, message: '', diagnostic: '' });

    const saved = settings.save('p', 'Europe/Berlin');
    expect(settings.view('p').timeZone).toBe('Europe/Berlin');
    expect(client.saveTimeZoneSettings).toHaveBeenCalledWith('p', 'Europe/Berlin');
    defined(saves[0]).resolve({ time_zone: 'Europe/Berlin' });
    await saved;
    expect(settings.view('p')).toMatchObject({ timeZone: 'Europe/Berlin', message: '' });

    // Choosing the zone already in effect writes nothing.
    await settings.save('p', 'Europe/Berlin');
    expect(client.saveTimeZoneSettings).toHaveBeenCalledTimes(1);
  });

  it('restores the previous zone and names a refusal, then a later edit clears it', async () => {
    const { client, reads, saves } = deferredClient();
    const settings = createProjectTimeZoneSettings({ client: () => client });
    const loaded = settings.refresh('p');
    defined(reads[0]).resolve({ time_zone: 'Asia/Tokyo' });
    await loaded;
    const refused = settings.save('p', 'Etc/Unknown');
    defined(saves[0]).reject(new Error('"Etc/Unknown" is not a known time zone.'));
    await refused;
    expect(settings.view('p')).toMatchObject({
      timeZone: 'Asia/Tokyo',
      message: '"Etc/Unknown" is not a known time zone.',
    });
    // Re-choosing the same zone after a refusal retries, and success clears the message.
    const retried = settings.save('p', 'Asia/Tokyo');
    expect(settings.view('p').message).toBe('');
    defined(saves[1]).resolve({ time_zone: 'Asia/Tokyo' });
    await retried;
    expect(settings.view('p')).toMatchObject({ timeZone: 'Asia/Tokyo', message: '' });
  });

  it('applies only the newest answer when saves and reads resolve out of order', async () => {
    const { client, reads, saves } = deferredClient();
    const settings = createProjectTimeZoneSettings({ client: () => client });
    const loaded = settings.refresh('p');
    defined(reads[0]).resolve({ time_zone: 'UTC' });
    await loaded;
    const first = settings.save('p', 'Europe/Berlin'),
      second = settings.save('p', 'America/New_York');
    expect(settings.view('p').timeZone).toBe('America/New_York');
    defined(saves[1]).resolve({ time_zone: 'America/New_York' });
    defined(saves[0]).resolve({ time_zone: 'Europe/Berlin' });
    await Promise.all([first, second]);
    expect(settings.view('p').timeZone).toBe('America/New_York');
    // A failure of the older save does not restore over the newer one either.
    const third = settings.save('p', 'Asia/Kolkata'),
      refresh = settings.refresh('p', true);
    defined(saves[2]).reject(new Error('lost'));
    defined(reads[1]).resolve({ time_zone: 'Asia/Kolkata' });
    await Promise.all([third, refresh]);
    expect(settings.view('p')).toMatchObject({ timeZone: 'Asia/Kolkata', message: '' });
  });

  it('reconciles an invalidation once after in-flight saves finish (HS2-S39PG2)', async () => {
    const { client, reads, saves } = deferredClient();
    const settings = createProjectTimeZoneSettings({ client: () => client });
    const loaded = settings.refresh('p');
    defined(reads[0]).resolve({ time_zone: 'UTC' });
    await loaded;

    const first = settings.save('p', 'Asia/Tokyo');
    await settings.reconcile('p');
    const second = settings.save('p', 'Europe/Berlin');
    await settings.reconcile('p');
    defined(saves[1]).resolve({ time_zone: 'Europe/Berlin' });
    await second;
    expect(reads).toHaveLength(1);
    expect(settings.view('p')).toMatchObject({ timeZone: 'Europe/Berlin', loading: false });

    defined(saves[0]).resolve({ time_zone: 'Asia/Tokyo' });
    await first;
    expect(reads).toHaveLength(2);
    defined(reads[1]).resolve({ time_zone: 'Asia/Kolkata' });
    await Promise.resolve();
    expect(settings.view('p')).toMatchObject({ timeZone: 'Asia/Kolkata', loading: false });
  });

  it('preserves a refusal across an unrelated milestone event (HS2-S39PG2)', async () => {
    const { client, reads, saves } = deferredClient();
    const settings = createProjectTimeZoneSettings({ client: () => client });
    const loaded = settings.refresh('p');
    defined(reads[0]).resolve({ time_zone: 'UTC' });
    await loaded;

    const refused = settings.save('p', 'Europe/Berlin');
    defined(saves[0]).reject(new Error('Read-only settings'));
    await refused;
    const unchanged = settings.reconcile('p');
    expect(settings.view('p').loading).toBe(false);
    defined(reads[1]).resolve({ time_zone: 'UTC' });
    await unchanged;
    expect(settings.view('p').message).toBe('Read-only settings');

    const changed = settings.reconcile('p');
    defined(reads[2]).resolve({ time_zone: 'Asia/Tokyo' });
    await changed;
    expect(settings.view('p')).toMatchObject({ timeZone: 'Asia/Tokyo', message: '', loading: false });
  });

  it('names a hand-edited bad value until a zone is chosen, and keeps projects apart', async () => {
    const { client, reads, saves } = deferredClient();
    const settings = createProjectTimeZoneSettings({ client: () => client });
    const loaded = settings.refresh('a');
    defined(reads[0]).resolve({ time_zone: 'UTC', invalid_value: 'Mars', diagnostic: 'Mars is not known.' });
    await loaded;
    expect(settings.view('a').diagnostic).toBe('Mars is not known.');
    expect(settings.view('b')).toMatchObject({ timeZone: undefined, diagnostic: '' });
    // Choosing UTC itself is allowed so the bad value can be replaced.
    const saved = settings.save('a', 'UTC');
    defined(saves[0]).resolve({ time_zone: 'UTC' });
    await saved;
    expect(settings.view('a').diagnostic).toBe('');
  });

  it.each(['answer', 'error'] as const)('reports a failed read and ignores a late %s after reset', async (outcome) => {
    const { client, reads } = deferredClient();
    let open = true;
    const settings = createProjectTimeZoneSettings({ client: () => (open ? client : undefined) });
    const loaded = settings.refresh('p');
    defined(reads[0]).reject(new Error('offline'));
    await loaded;
    expect(settings.view('p')).toMatchObject({ message: 'offline', loading: false });

    const pending = settings.refresh('p');
    open = false;
    await settings.refresh('p');
    await settings.save('p', 'UTC');
    expect(client.timeZoneSettings).toHaveBeenCalledTimes(2);
    expect(client.saveTimeZoneSettings).not.toHaveBeenCalled();
    settings.reset();
    expect(settings.states.value).toEqual({});
    if (outcome === 'answer') defined(reads[1]).resolve({ time_zone: 'Europe/Berlin' });
    else defined(reads[1]).reject(new Error('stale read failure'));
    await pending;
    expect(settings.states.value).toEqual({});

    open = true;
    const reopened = settings.refresh('p');
    defined(reads[2]).resolve({ time_zone: 'Asia/Tokyo' });
    await reopened;
    expect(settings.view('p')).toEqual({ timeZone: 'Asia/Tokyo', loading: false, message: '', diagnostic: '' });
  });
});
