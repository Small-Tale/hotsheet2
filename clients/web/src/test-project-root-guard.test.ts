import { resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import { createDevApp } from './dev-server';
import {
  isSameOrInside,
  refuseRepositoryProjectUnderTest,
  RepositoryProjectUnderTestError,
} from './test-project-root-guard';

const repository = '/Users/synthetic/hotsheet2';
const cwd = `${repository}/clients/web`;
const underTest = { HOTSHEET_WEB_TEST_SERVER_ID: 'run-1' };
const identity = (path: string) => Promise.resolve(path);

describe('HS2-14BRKF: the dev bridge never opens the repository checkout under Playwright', () => {
  it.each(['.', '', '  ', cwd, repository, `${repository}/crates`, '../..'])(
    'refuses %j inside the checkout',
    async (root) => {
      await expect(
        refuseRepositoryProjectUnderTest(root, {
          environment: underTest,
          cwd,
          repositoryRoot: repository,
          realpath: identity,
        }),
      ).rejects.toThrow(RepositoryProjectUnderTestError);
    },
  );

  it.each(['/private/tmp/hotsheet-fixture-x/project', `${repository}-sibling`, '/Users/synthetic', '../../../other'])(
    'allows %j outside the checkout',
    async (root) => {
      await expect(
        refuseRepositoryProjectUnderTest(root, {
          environment: underTest,
          cwd,
          repositoryRoot: repository,
          realpath: identity,
        }),
      ).resolves.toBeUndefined();
    },
  );

  it.each([{}, { HOTSHEET_WEB_TEST_SERVER_ID: '' }, { HOTSHEET_WEB_TEST_SERVER_ID: '   ' }])(
    'leaves every root alone outside a Playwright run (%j)',
    async (environment) => {
      await expect(
        refuseRepositoryProjectUnderTest('.', { environment, cwd, repositoryRoot: repository, realpath: identity }),
      ).resolves.toBeUndefined();
    },
  );

  it('compares canonical paths, so a symlink into the checkout is refused', async () => {
    // HS2-4WMG49: the guard resolves roots first, so on Windows these carry the current drive.
    const link = resolve('/private/tmp/link'),
      target = resolve(repository, 'clients/web');
    const realpath = (path: string) => Promise.resolve(path === link ? target : path);
    await expect(
      refuseRepositoryProjectUnderTest('/private/tmp/link', {
        environment: underTest,
        cwd,
        repositoryRoot: repository,
        realpath,
      }),
    ).rejects.toThrow(target);
  });

  it('defaults the repository to two levels above the working directory', async () => {
    await expect(
      refuseRepositoryProjectUnderTest(`${repository}/docs`, { environment: underTest, cwd, realpath: identity }),
    ).rejects.toThrow(RepositoryProjectUnderTestError);
  });

  it('isSameOrInside matches path segments, not string prefixes', () => {
    expect(isSameOrInside('/a/b', '/a/b')).toBe(true);
    expect(isSameOrInside('/a/b', '/a/b/c')).toBe(true);
    expect(isSameOrInside('/a/b', '/a/bc')).toBe(false);
    expect(isSameOrInside('/a/b', '/a')).toBe(false);
  });

  describe('bridge routes refuse before they open, set up or migrate', () => {
    const previous = process.env.HOTSHEET_WEB_TEST_SERVER_ID;
    const withTestRun = async (run: () => Promise<void>) => {
      process.env.HOTSHEET_WEB_TEST_SERVER_ID = 'run-1';
      try {
        await run();
      } finally {
        if (previous === undefined) delete process.env.HOTSHEET_WEB_TEST_SERVER_ID;
        else process.env.HOTSHEET_WEB_TEST_SERVER_ID = previous;
      }
    };
    const post = (path: string, body: unknown) =>
      new Request(`http://bridge.test${path}`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(body),
      });

    it('projects/open with the dialog default `.`', async () => {
      await withTestRun(async () => {
        const response = await createDevApp().fetch(post('/__hotsheet/projects/open', { root: '.' }));
        expect(response.status).toBe(400);
        expect(((await response.json()) as { error: string }).error).toContain('HS2-14BRKF');
      });
    });

    it('projects/setup-git never reaches the setup writer', async () => {
      await withTestRun(async () => {
        let called = false;
        const setupGit = () => {
          called = true;
          return Promise.resolve({ ticketStore: '/x', existing: false });
        };
        const response = await createDevApp(true, undefined, undefined, setupGit).fetch(
          post('/__hotsheet/projects/setup-git', { root: '.' }),
        );
        expect(response.status).toBe(400);
        expect(called).toBe(false);
      });
    });

    it('projects/migration-jobs never starts a job', async () => {
      await withTestRun(async () => {
        let started = false;
        const jobs = {
          start: () => {
            started = true;
            return Promise.reject(new Error('unreachable'));
          },
          watch: () => Promise.resolve(undefined),
        };
        const response = await createDevApp(
          true,
          undefined,
          undefined,
          undefined,
          undefined,
          undefined,
          undefined,
          undefined,
          jobs,
        ).fetch(
          post('/__hotsheet/projects/migration-jobs', { projectId: 'p', root: '.', location: '/x', kind: 'import' }),
        );
        expect(response.status).toBe(409);
        expect(((await response.json()) as { error: string }).error).toContain('HS2-14BRKF');
        expect(started).toBe(false);
      });
    });

    it('a non-string root is left to the route', async () => {
      await expect(
        refuseRepositoryProjectUnderTest(undefined, { environment: underTest, cwd }),
      ).resolves.toBeUndefined();
    });
  });
});
