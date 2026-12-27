import { existsSync } from 'node:fs';
import { posix, win32 } from 'node:path';

/**
 * AI tool commands a spec that hides every AI tool must not leave on the server's PATH
 * (HS2-XJP2NA). Matched without extension; Windows adds each PATHEXT extension.
 */
const AI_TOOL_COMMANDS = Object.freeze(['claude', 'codex', 'gemini', 'agy', 'cursor-agent', 'copilot', 'opencode']);

/** The key the environment already uses for PATH (Windows spells it `Path`), else `PATH`. */
export function pathKey(env) {
  return Object.keys(env).find((key) => key.toUpperCase() === 'PATH') ?? 'PATH';
}

/**
 * A PATH override that hides every AI tool from a fixture server but still finds `git`
 * (HS2-XJP2NA). POSIX keeps `/usr/bin:/bin`. Windows has no such directories, so the override
 * is the inherited directory holding `git` plus the system and Windows PowerShell directories; it
 * refuses a git directory that also holds an AI tool, because the override would then not hide it.
 *
 * @param {Record<string, string | undefined>} [env] the inherited environment
 * @param {NodeJS.Platform} [platform] the platform the fixture runs on
 * @param {(path: string) => boolean} [exists] file probe, for tests
 * @returns {Record<string, string>} a one-key object to spread into a fixture's `env`
 */
export function aiFreePathEnv(env = process.env, platform = process.platform, exists = existsSync) {
  const key = pathKey(env);
  if (platform !== 'win32') return { [key]: ['/usr/bin', '/bin'].join(posix.delimiter) };
  const extensions = (env.PATHEXT ?? '.COM;.EXE;.BAT;.CMD')
      .split(';')
      .map((extension) => extension.trim().toLowerCase())
      .filter(Boolean),
    holds = (directory, command) =>
      extensions.some((extension) => exists(win32.join(directory, `${command}${extension}`))),
    directories = (env[key] ?? '')
      .split(win32.delimiter)
      .map((entry) => entry.trim().replace(/^"(.*)"$/u, '$1'))
      .filter(Boolean),
    gitDirectory = directories.find((directory) => holds(directory, 'git'));
  if (gitDirectory === undefined) throw new Error('No directory on the inherited PATH holds git.');
  const exposed = AI_TOOL_COMMANDS.filter((command) => holds(gitDirectory, command));
  if (exposed.length > 0)
    throw new Error(`The git directory ${gitDirectory} also holds ${exposed.join(', ')}; it cannot hide AI tools.`);
  const systemRoot = env.SystemRoot ?? env.SYSTEMROOT ?? 'C:\\Windows',
    system32 = win32.join(systemRoot, 'System32'),
    entries = [gitDirectory, system32, systemRoot, win32.join(system32, 'WindowsPowerShell', 'v1.0')];
  return { [key]: [...new Set(entries)].join(win32.delimiter) };
}
