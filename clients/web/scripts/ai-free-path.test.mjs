import { describe, expect, it } from 'vitest';

import { aiFreePathEnv, pathKey } from './ai-free-path.mjs';

/** A file probe that answers for a fixed set of lower-cased Windows paths. */
const files = (...paths) => {
  const present = new Set(paths.map((path) => path.toLowerCase()));
  return (path) => present.has(path.toLowerCase());
};

describe('AI-free fixture PATH (HS2-XJP2NA)', () => {
  it('keeps /usr/bin and /bin on POSIX under the inherited key', () => {
    expect(aiFreePathEnv({ PATH: '/opt/homebrew/bin:/usr/bin' }, 'darwin', () => true)).toEqual({
      PATH: '/usr/bin:/bin',
    });
    expect(aiFreePathEnv({}, 'linux', () => false)).toEqual({ PATH: '/usr/bin:/bin' });
  });

  it('keeps only the git directory and system directories on Windows, under the Path key', () => {
    const env = {
      Path: 'C:\\npm\\global;"C:\\Program Files\\Git\\cmd";C:\\Windows\\System32',
      PATHEXT: '.COM;.EXE;.BAT;.CMD',
      SystemRoot: 'C:\\Windows',
    };
    const probe = files('C:\\npm\\global\\claude.cmd', 'C:\\Program Files\\Git\\cmd\\git.exe');
    expect(aiFreePathEnv(env, 'win32', probe)).toEqual({
      Path: 'C:\\Program Files\\Git\\cmd;C:\\Windows\\System32;C:\\Windows;C:\\Windows\\System32\\WindowsPowerShell\\v1.0',
    });
  });

  it('takes the first git on the inherited PATH and defaults PATHEXT and SystemRoot', () => {
    const probe = files('D:\\first\\git.cmd', 'D:\\second\\git.exe');
    expect(aiFreePathEnv({ PATH: 'D:\\first;D:\\second' }, 'win32', probe)).toEqual({
      PATH: 'D:\\first;C:\\Windows\\System32;C:\\Windows;C:\\Windows\\System32\\WindowsPowerShell\\v1.0',
    });
  });

  it('refuses a Windows PATH with no git and a git directory that also holds an AI tool', () => {
    expect(() => aiFreePathEnv({ Path: 'C:\\tools' }, 'win32', files('C:\\tools\\codex.exe'))).toThrow(
      'No directory on the inherited PATH holds git.',
    );
    expect(() =>
      aiFreePathEnv(
        { Path: 'C:\\scoop\\shims' },
        'win32',
        files('C:\\scoop\\shims\\git.exe', 'C:\\scoop\\shims\\claude.exe'),
      ),
    ).toThrow('also holds claude');
  });

  it('finds the PATH key case-insensitively and falls back to PATH', () => {
    expect(pathKey({ Path: 'x' })).toBe('Path');
    expect(pathKey({ HOME: 'x' })).toBe('PATH');
  });
});
