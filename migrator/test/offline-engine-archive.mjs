import { execFileSync } from 'node:child_process';
import { isAbsolute, join } from 'node:path';
import cacache from 'cacache';
import { SUBPROCESS_WATCHDOG_MS } from './subprocess-watchdog.mjs';

// HS2-SX2YWN: resolve configuration from the installing package, not a scratch cwd.
export function npmCache(cwd, { env = process.env, platform = process.platform, run = execFileSync } = {}) {
  const args = ['config', 'get', 'cache', '--logs-max=0', '--no-update-notifier'];
  const options = { cwd, env, encoding: 'utf8', timeout: SUBPROCESS_WATCHDOG_MS };
  const npmEntry = env.npm_execpath;
  let output;
  if (npmEntry?.endsWith('npm-cli.js')) {
    output = run(process.execPath, [npmEntry, ...args], options);
  } else if (platform === 'win32') {
    // The command contains only fixed arguments; cwd is passed separately.
    output = run(env.ComSpec || 'cmd.exe', ['/d', '/s', '/c', `npm.cmd ${args.join(' ')}`], options);
  } else {
    output = run('npm', args, options);
  }
  const cache = output.trim();
  if (!isAbsolute(cache)) throw new Error('npm must report an absolute cache directory');
  return cache;
}

export async function readLockedArchive(cache, installed, release) {
  const resolved = `https://registry.npmjs.org/@electric-sql/pglite/-/pglite-${release.version}.tgz`;
  if (
    installed?.version !== release.version ||
    installed?.resolved !== resolved ||
    installed?.integrity !== release.integrity ||
    installed?.dev !== true
  ) {
    throw new Error('The dev-only PG18 fixture lock must match the selected engine version, URL and integrity');
  }
  try {
    // npm ci can retain content without the URL index needed by npm pack. Read the
    // original archive by its locked digest; cacache verifies it, without networking.
    return await cacache.get.byDigest(join(cache, '_cacache'), release.integrity, { memoize: false });
  } catch (cause) {
    throw new Error('Run npm ci in migrator with the same npm cache before testing the offline PG18 fixture.', {
      cause,
    });
  }
}
