import { type BrowserContext, chromium, expect, type Page } from '@playwright/test';

import type * as Ownership from '../src/browser-draft-ownership';
import type * as Session from '../src/workspace-session';
import { manualWebKitTest as test, slotted } from './browser-slot';

/**
 * HS2-9J99CX: browser draft-file collection across real tabs of one secure origin. The shipped
 * modules run in a synthetic page (no app boot), with synthetic records only: no customer content.
 */
const SYNTHETIC_PATH = '/__synthetic-draft-ownership';
const SESSION = 'hotsheet.workspace.project-session.v1.';

interface Harness {
  ownership: typeof Ownership;
  session: typeof Session;
  store: Ownership.BrowserDraftStore;
  collector: Ownership.BrowserDraftStore;
}
declare global {
  interface Window {
    draftHarness?: Harness;
  }
}

async function openTab(context: BrowserContext, baseURL: string): Promise<Page> {
  const page = await context.newPage();
  await page.goto(`${baseURL}${SYNTHETIC_PATH}`);
  expect(await page.evaluate(() => isSecureContext && 'locks' in navigator)).toBe(true);
  await page.evaluate(async () => {
    const ownershipPath = '/src/browser-draft-ownership.ts',
      sessionPath = '/src/workspace-session.ts',
      ownership = (await import(ownershipPath)) as typeof Ownership,
      session = (await import(sessionPath)) as typeof Session;
    window.draftHarness = {
      ownership,
      session,
      // This tab's owner, as the app's draft paths use it.
      store: ownership.createBrowserDraftStore(),
      // A collector with no wait between proofs, so each second run deletes what the first marked.
      collector: ownership.createBrowserDraftStore({ sweepDelayMs: 0 }),
    };
  });
  return page;
}
async function stage(page: Page, key: string, text: string) {
  await page.evaluate(
    async ([stagedKey, content]) => {
      const contractPath = '/src/browser-draft-file-contract.ts',
        { browserDraftFileRecord } = (await import(
          contractPath
        )) as typeof import('../src/browser-draft-file-contract');
      await window.draftHarness!.store.save(
        stagedKey,
        await browserDraftFileRecord(new File([content], 'synthetic.txt')),
      );
    },
    [key, text] as const,
  );
}
const collect = (page: Page) => page.evaluate(() => window.draftHarness!.collector.collect());
async function storedKeys(page: Page): Promise<string[]> {
  return page.evaluate(
    () =>
      new Promise<string[]>((resolve, reject) => {
        const request = indexedDB.open('hotsheet-draft-files-v1');
        request.onsuccess = () => {
          const db = request.result,
            keys = db.transaction('files').objectStore('files').getAllKeys();
          keys.onsuccess = () => {
            db.close();
            resolve((keys.result as string[]).sort());
          };
        };
        request.onerror = () => {
          reject(request.error ?? new Error('Could not read synthetic draft keys.'));
        };
      }),
  );
}
async function ownerLockGone(observer: Page, owner: string) {
  await expect
    .poll(() =>
      observer.evaluate(
        async (name) => ((await navigator.locks.query()).held ?? []).some((lock) => lock.name === name),
        `hotsheet-draft-holder:${owner}`,
      ),
    )
    .toBe(false);
}

for (const browserName of ['Chromium', 'WebKit'] as const) {
  test.describe(`${browserName} browser draft collection (HS2-9J99CX)`, () => {
    let context: BrowserContext;
    let close: () => Promise<void>;
    test.beforeEach(async ({ manualWebKit }) => {
      const browser = browserName === 'WebKit' ? await manualWebKit.launch() : await slotted(chromium).launch();
      context = await browser.newContext();
      await context.route(`**${SYNTHETIC_PATH}`, (route) =>
        route.fulfill({ contentType: 'text/html', body: '<!doctype html><title>Synthetic draft ownership</title>' }),
      );
      close = () => browser.close();
    });
    test.afterEach(async () => {
      await close();
    });

    test(`${browserName} keeps a live tab's unreferenced draft file through collection and sweeps it after the tab closes`, async ({
      baseURL,
    }) => {
      const live = await openTab(context, baseURL!),
        closed = await openTab(context, baseURL!),
        collector = await openTab(context, baseURL!);
      await stage(live, 'composer:synthetic:live', 'held only by an open tab');
      await stage(closed, 'composer:synthetic:saved', 'referenced by a saved session');
      await stage(closed, 'not-working:synthetic:orphan', 'referenced by nothing');
      // The latest saved session lost the live tab's reference (another tab overwrote it).
      await collector.evaluate(
        ([key, value]) => {
          localStorage.setItem(key, value);
        },
        [
          `${SESSION}synthetic`,
          JSON.stringify({ composer: { attachments: [{ id: 'saved', name: 'saved.txt' }] }, notWorking: null }),
        ] as const,
      );
      const closedOwner = await closed.evaluate(() => window.draftHarness!.store.ownerId());
      await closed.close();
      await ownerLockGone(collector, closedOwner!);

      // First proof marks only the record nothing references; the closed tab's owner goes.
      expect(await collect(collector)).toMatchObject({
        status: 'collected',
        deleted: [],
        marked: ['not-working:synthetic:orphan'],
        removedOwners: 1,
      });
      // Second proof deletes it; repeated collections keep the live and saved records.
      expect(await collect(collector)).toMatchObject({ deleted: ['not-working:synthetic:orphan'], marked: [] });
      expect(await collect(collector)).toMatchObject({ deleted: [], marked: [], removedOwners: 0 });
      expect(await storedKeys(collector)).toEqual(['composer:synthetic:live', 'composer:synthetic:saved']);
      expect(
        await live.evaluate(async () => {
          const [value] = await window.draftHarness!.store.load(['composer:synthetic:live']),
            contractPath = '/src/browser-draft-file-contract.ts',
            { fileFromBrowserDraftRecord } = (await import(
              contractPath
            )) as typeof import('../src/browser-draft-file-contract');
          return fileFromBrowserDraftRecord(value).text();
        }),
      ).toBe('held only by an open tab');

      // Once the live tab closes, nothing references its file: marked, then swept.
      const liveOwner = await live.evaluate(() => window.draftHarness!.store.ownerId());
      await live.close();
      await ownerLockGone(collector, liveOwner!);
      expect(await collect(collector)).toMatchObject({ marked: ['composer:synthetic:live'], removedOwners: 1 });
      expect(await collect(collector)).toMatchObject({ deleted: ['composer:synthetic:live'] });
      expect(await storedKeys(collector)).toEqual(['composer:synthetic:saved']);

      // Empty, then refill: a new tab's staged file is owned before any session mentions it.
      const refill = await openTab(context, baseURL!);
      await stage(refill, 'composer:synthetic:refill', 'staged again');
      expect(await collect(collector)).toMatchObject({ deleted: [], marked: [] });
      expect(await collect(collector)).toMatchObject({ deleted: [], marked: [] });
      expect(await storedKeys(collector)).toEqual(['composer:synthetic:refill', 'composer:synthetic:saved']);
    });

    test(`${browserName} keeps a held save, upgrades version 1 records, fences old builds, and fails closed (HS2-9J99CX)`, async ({
      baseURL,
    }) => {
      const first = await context.newPage();
      await first.goto(`${baseURL}${SYNTHETIC_PATH}`);
      // A version 1 database written by an older build, before any owner existed.
      await first.evaluate(
        () =>
          new Promise<void>((resolve, reject) => {
            const request = indexedDB.open('hotsheet-draft-files-v1', 1);
            request.onupgradeneeded = () => {
              request.result.createObjectStore('files');
            };
            request.onsuccess = () => {
              const db = request.result,
                tx = db.transaction('files', 'readwrite');
              tx.objectStore('files').put(
                {
                  blob: new TextEncoder().encode('older').buffer,
                  size: 5,
                  name: 'old.txt',
                  type: 'text/plain',
                  lastModified: 1,
                },
                'composer:synthetic:older',
              );
              tx.oncomplete = () => {
                db.close();
                resolve();
              };
            };
            request.onerror = () => {
              reject(request.error ?? new Error('Could not seed a version 1 database.'));
            };
          }),
      );
      await first.close();
      const writer = await openTab(context, baseURL!),
        collector = await openTab(context, baseURL!);

      // A save whose bytes are still being prepared leaves nothing to collect, then commits owned.
      await writer.evaluate(() => {
        let release: () => void = () => undefined;
        const gate = new Promise<void>((resolve) => {
            release = resolve;
          }),
          file = new File(['in flight'], 'held.txt'),
          bytes = file.arrayBuffer.bind(file);
        file.arrayBuffer = async () => {
          await gate;
          return bytes();
        };
        Reflect.set(window, 'releaseHeldSave', release);
        Reflect.set(window, 'heldSave', window.draftHarness!.session.saveDraftFile('composer:synthetic', 'held', file));
      });
      expect(await collect(collector)).toMatchObject({ status: 'collected', marked: ['composer:synthetic:older'] });
      await writer.evaluate(async () => {
        (Reflect.get(window, 'releaseHeldSave') as () => void)();
        await (Reflect.get(window, 'heldSave') as Promise<void>);
      });
      expect(await collect(collector)).toMatchObject({ deleted: ['composer:synthetic:older'], marked: [] });
      expect(await storedKeys(collector)).toEqual(['composer:synthetic:held']);

      // An already-open older build asks for version 1 and can no longer write unowned records.
      expect(
        await collector.evaluate(
          () =>
            new Promise<string>((resolve) => {
              const request = indexedDB.open('hotsheet-draft-files-v1', 1);
              request.onsuccess = () => {
                request.result.close();
                resolve('opened');
              };
              request.onerror = () => {
                resolve(request.error?.name ?? 'error');
              };
            }),
        ),
      ).toBe('VersionError');

      // A crashed tab left an owner record whose lock no one holds, and an unreferenced file.
      await collector.evaluate(
        () =>
          new Promise<void>((resolve) => {
            const request = indexedDB.open('hotsheet-draft-files-v1');
            request.onsuccess = () => {
              const db = request.result,
                tx = db.transaction(['files', 'holders'], 'readwrite');
              tx.objectStore('files').put(
                {
                  blob: new TextEncoder().encode('crash').buffer,
                  size: 5,
                  name: 'c.txt',
                  type: 'text/plain',
                  lastModified: 1,
                },
                'composer:synthetic:crashed',
              );
              tx.objectStore('holders').put(
                {
                  schema: 'hotsheet-draft-holder',
                  version: 1,
                  id: 'crashed-tab',
                  proof: 'web-lock',
                  keys: ['composer:synthetic:crashed'],
                },
                'crashed-tab',
              );
              tx.oncomplete = () => {
                db.close();
                resolve();
              };
            };
          }),
      );
      // Malformed or unknown-version sessions stop collection without deleting anything.
      for (const [key, value] of [
        [`${SESSION}corrupt`, '{'],
        [`${SESSION}partial`, JSON.stringify({ composer: { attachments: [{ id: 'nameless' }] } })],
        ['hotsheet.workspace.project-session.v9.future', JSON.stringify({ composer: { attachments: [] } })],
      ] as const) {
        await collector.evaluate(
          ([k, v]) => {
            localStorage.setItem(k, v);
          },
          [key, value] as const,
        );
        expect(await collect(collector)).toMatchObject({ status: 'aborted' });
        expect(await collect(collector)).toMatchObject({ status: 'aborted' });
        expect(await storedKeys(collector)).toEqual(['composer:synthetic:crashed', 'composer:synthetic:held']);
        await collector.evaluate((k) => {
          localStorage.removeItem(k);
        }, key);
      }
      expect(await collect(collector)).toMatchObject({ marked: ['composer:synthetic:crashed'], removedOwners: 1 });
      expect(await collect(collector)).toMatchObject({ deleted: ['composer:synthetic:crashed'] });
      // The writer is still open, so its held save survives every collection.
      expect(await storedKeys(collector)).toEqual(['composer:synthetic:held']);
    });

    test(`${browserName} the app collects once after it restores, keeping referenced drafts (HS2-9J99CX)`, async ({
      baseURL,
    }) => {
      const seed = await openTab(context, baseURL!);
      // An unreferenced record marked long ago, and a record a saved session still references.
      await seed.evaluate(async (sessionKey) => {
        const contractPath = '/src/browser-draft-file-contract.ts',
          { browserDraftFileRecord } = (await import(
            contractPath
          )) as typeof import('../src/browser-draft-file-contract'),
          orphan = await browserDraftFileRecord(new File(['stale'], 'stale.txt')),
          kept = await browserDraftFileRecord(new File(['kept'], 'kept.txt')),
          db = await window.draftHarness!.ownership.openDraftDatabase(indexedDB);
        await new Promise<void>((resolve, reject) => {
          const tx = db.transaction(['files', 'marks'], 'readwrite');
          tx.objectStore('files').put(orphan, 'composer:synthetic:stale');
          tx.objectStore('marks').put({ version: 1, since: 0 }, 'composer:synthetic:stale');
          tx.objectStore('files').put(kept, 'composer:synthetic:kept');
          tx.oncomplete = () => {
            db.close();
            resolve();
          };
          tx.onerror = () => {
            reject(tx.error ?? new Error('Could not seed synthetic records.'));
          };
        });
        localStorage.setItem(
          sessionKey,
          JSON.stringify({ composer: { attachments: [{ id: 'kept', name: 'kept.txt' }] }, notWorking: null }),
        );
      }, `${SESSION}synthetic`);
      await seed.close();
      const app = await context.newPage();
      await app.goto('/');
      await expect.poll(() => storedKeys(app)).toEqual(['composer:synthetic:kept']);
    });
  });
}
