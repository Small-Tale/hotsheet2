import { realpath as fsRealpath } from 'node:fs/promises';
import { isAbsolute, relative, resolve } from 'node:path';

import { nonBlank } from './machine-home';
import { developmentRepositoryRoot } from './repository-root';

/**
 * HS2-14BRKF: a Playwright spec that left `/__hotsheet/projects/open` unmocked sent the Open
 * Project dialog's default root `.` to the real dev bridge. The bridge resolved it against Vite's
 * working directory (`clients/web`), and opening ran `hotsheet-cli setup --refresh` there, which
 * wrote AGENTS.md, CLAUDE.md, .mcp.json, .codex/, skills and .hotsheet2/ into the package.
 *
 * While Vite serves a Playwright run (`HOTSHEET_WEB_TEST_SERVER_ID`, set only by
 * `playwright.config.ts`), the bridge refuses to open, set up or migrate a project at or inside the
 * development repository checkout. Fixture projects live in temporary directories, so a refusal
 * always means a spec reached the real bridge by mistake.
 */
export class RepositoryProjectUnderTestError extends Error {
  constructor(root: string) {
    super(
      `Playwright tests may not open the Hot Sheet repository checkout as a project (HS2-14BRKF): ${root}. ` +
        'Mock /__hotsheet/projects/open or open a temporary fixture project.',
    );
    this.name = 'RepositoryProjectUnderTestError';
  }
}

/** Whether `candidate` is `parent` or lies inside it. Both must be absolute, resolved paths. */
export function isSameOrInside(parent: string, candidate: string): boolean {
  const path = relative(parent, candidate);
  return path === '' || (!path.startsWith('..') && !isAbsolute(path));
}

export interface RepositoryProjectGuardOptions {
  environment?: Readonly<Record<string, string | undefined>>;
  repositoryRoot?: string;
  cwd?: string;
  realpath?: (path: string) => Promise<string>;
}

/** Refuse `root` while a Playwright run serves this bridge and `root` is inside the checkout. A
 * non-string root is left to the route's own validation. */
export async function refuseRepositoryProjectUnderTest(
  root: unknown,
  {
    environment = process.env,
    cwd = process.cwd(),
    repositoryRoot = developmentRepositoryRoot(cwd, environment),
    realpath = fsRealpath,
  }: RepositoryProjectGuardOptions = {},
): Promise<void> {
  if (nonBlank(environment.HOTSHEET_WEB_TEST_SERVER_ID) === undefined || typeof root !== 'string') return;
  // A blank root resolves to the working directory, as `.` does; both are refused below.
  const canonical = async (path: string) => {
    const absolute = resolve(cwd, path.trim());
    return realpath(absolute).catch(() => absolute);
  };
  const [candidate, repository] = await Promise.all([canonical(root), canonical(repositoryRoot)]);
  if (isSameOrInside(repository, candidate)) throw new RepositoryProjectUnderTestError(candidate);
}
