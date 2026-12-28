import { spawn } from 'node:child_process';

/**
 * One long-lived PowerShell answers every Windows process-table query of a test file
 * (HS2-S5BQRD). Starting `powershell.exe` for each query cost 0.7-1.0 s on a quiet Windows 11
 * ARM64 VM, and several cold starts per poll pushed the owned-server and server-identity fixtures
 * past their timeouts on the hosted arm64 runner. Each request writes one line to the helper's
 * stdin; the helper answers with one tab-separated `pid ppid started name command-line` line per
 * process and a lone `.` line. It prints `#ready` once PowerShell has started, so a timeout can say
 * which stage is slow. Concurrent callers share the query in flight.
 *
 * The table is read without WMI (HS2-V9PS2V). On the hosted arm64 runner the helper started in
 * 0.4-2 s, but its first `Get-CimInstance Win32_Process` returned no row for 20-41 s: the stall is
 * the WMI provider, not PowerShell. The helper instead emits P/Invoke stubs in process
 * (Reflection.Emit, so no compiler runs) and reads a Toolhelp snapshot for pid, parent pid and
 * executable name, then `GetProcessTimes` for the creation FILETIME and
 * `NtQueryInformationProcess(ProcessCommandLineInformation)` for the command line. A process it
 * may not open keeps start time 0 and an empty command line, as WMI reported it. Rows stream as
 * they are read.
 *
 * The script calls no cmdlet, only .NET and its own function. Platforms 52091215407 showed the
 * stall was not WMI alone: in `stable-dev.e2e` on the arm64 runner the helper printed `#ready`,
 * then did not reach `#native` in 41 s, and the only PowerShell command between the two was
 * `New-Object`, whose first use loads and discovers modules. `#native` marks the reader ready.
 */
const SCRIPT = String.raw`
$ErrorActionPreference = 'Stop'
[Console]::Out.WriteLine('#ready')
[Console]::Out.Flush()
$assembly = [AppDomain]::CurrentDomain.DefineDynamicAssembly(
  [Reflection.AssemblyName]::new('HotSheetProcessTable'), [Reflection.Emit.AssemblyBuilderAccess]::Run)
$native = $assembly.DefineDynamicModule('HotSheetProcessTable').DefineType('HotSheetProcessTable.Native', 'Public, Class')
function Add-Native([string]$dll, [string]$name, [Type]$returns, [Type[]]$parameters) {
  $method = $native.DefinePInvokeMethod($name, $dll, [Reflection.MethodAttributes]'Public, Static, PinvokeImpl',
    [Reflection.CallingConventions]::Standard, $returns, $parameters,
    [Runtime.InteropServices.CallingConvention]::Winapi, [Runtime.InteropServices.CharSet]::Unicode)
  $method.SetImplementationFlags([Reflection.MethodImplAttributes]::PreserveSig)
}
$long = [long].MakeByRefType()
Add-Native 'kernel32.dll' 'CreateToolhelp32Snapshot' ([IntPtr]) @([uint32], [uint32])
Add-Native 'kernel32.dll' 'Process32FirstW' ([bool]) @([IntPtr], [byte[]])
Add-Native 'kernel32.dll' 'Process32NextW' ([bool]) @([IntPtr], [byte[]])
Add-Native 'kernel32.dll' 'OpenProcess' ([IntPtr]) @([uint32], [bool], [uint32])
Add-Native 'kernel32.dll' 'GetProcessTimes' ([bool]) @([IntPtr], $long, $long, $long, $long)
Add-Native 'kernel32.dll' 'CloseHandle' ([bool]) @([IntPtr])
Add-Native 'ntdll.dll' 'NtQueryInformationProcess' ([int]) @([IntPtr], [int], [byte[]], [int], [int].MakeByRefType())
$api = $native.CreateType()
[Console]::Out.WriteLine('#native')
[Console]::Out.Flush()
# PROCESSENTRY32W offsets and the UNICODE_STRING header size depend on the pointer size.
$wide = [IntPtr]::Size -eq 8
$entrySize = if ($wide) { 568 } else { 556 }
$parentAt = if ($wide) { 32 } else { 24 }
$nameAt = if ($wide) { 44 } else { 36 }
$textAt = if ($wide) { 16 } else { 8 }
$entry = [byte[]]::new($entrySize)
$text = [byte[]]::new(65552)
while ($null -ne [Console]::In.ReadLine()) {
  $snapshot = $api::CreateToolhelp32Snapshot(2, 0)
  if ($snapshot.ToInt64() -eq -1) { throw 'CreateToolhelp32Snapshot failed' }
  try {
    [BitConverter]::GetBytes([int]$entrySize).CopyTo($entry, 0)
    $more = $api::Process32FirstW($snapshot, $entry)
    while ($more) {
      $id = [BitConverter]::ToUInt32($entry, 8)
      $parent = [BitConverter]::ToUInt32($entry, $parentAt)
      $name = [Text.Encoding]::Unicode.GetString($entry, $nameAt, 520).Split([char]0)[0] -replace '[\t\r\n]', ' '
      $started = 0
      $command = ''
      # PROCESS_QUERY_LIMITED_INFORMATION suffices for both reads.
      $handle = $api::OpenProcess(0x1000, $false, $id)
      if ($handle.ToInt64() -ne 0) {
        try {
          [long]$created = 0; [long]$exited = 0; [long]$kernel = 0; [long]$user = 0
          if ($api::GetProcessTimes($handle, [ref]$created, [ref]$exited, [ref]$kernel, [ref]$user)) { $started = $created }
          [int]$written = 0
          if ($api::NtQueryInformationProcess($handle, 60, $text, $text.Length, [ref]$written) -eq 0) {
            $length = [BitConverter]::ToUInt16($text, 0)
            $command = [Text.Encoding]::Unicode.GetString($text, $textAt, $length) -replace '[\t\r\n]', ' '
          }
        } finally {
          [void]$api::CloseHandle($handle)
        }
      }
      [Console]::Out.WriteLine((@($id, $parent, $started, $name, $command) -join [char]9))
      # Each row reaches the caller at once, so a stalled query names the last process it read.
      [Console]::Out.Flush()
      $more = $api::Process32NextW($snapshot, $entry)
    }
  } finally {
    [void]$api::CloseHandle($snapshot)
  }
  [Console]::Out.WriteLine('.')
  [Console]::Out.Flush()
}
`;

/** The PowerShell command line of the helper; the script is passed encoded, so no quoting applies. */
export function powershellHelperCommand() {
  return {
    command: 'powershell.exe',
    args: ['-NoProfile', '-NonInteractive', '-EncodedCommand', Buffer.from(SCRIPT, 'utf16le').toString('base64')],
  };
}

/** Parse one answer (the lines before the `.` terminator) into a pid-keyed table. */
export function parseProcessRows(lines) {
  const table = new Map();
  for (const line of lines) {
    const match = /^(\d+)\t(\d+)\t(\d+)\t([^\t]*)\t?(.*)$/u.exec(line.replace(/\r$/u, ''));
    if (!match) continue;
    const [, pid, ppid, started, name, command] = match;
    table.set(Number(pid), { pid: Number(pid), ppid: Number(ppid), started, name, command });
  }
  return table;
}

const STDERR_TAIL = 2_000;

/**
 * A process table backed by one helper process. `command` and `spawnImpl` are injectable so the
 * line protocol, restart, and timeout are tested off Windows.
 *
 * A caller that waits longer than `timeoutMs` gets an error naming the helper's stage, but the
 * helper keeps working on that query: the next caller shares its answer (HS2-S5BQRD follow-up).
 * Killing a slow helper made every later query pay the PowerShell cold start again, so a host on
 * which the first answer takes longer than the bound never answered at all. Only a query that
 * stays unanswered past `restartAfterMs` replaces the helper.
 */
export function createProcessTable({
  command = powershellHelperCommand(),
  spawnImpl = spawn,
  timeoutMs = 20_000,
  restartAfterMs = 120_000,
  now = () => Date.now(),
} = {}) {
  let helper;

  const start = () => {
    const child = spawnImpl(command.command, command.args, { stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
    const state = {
      child,
      buffer: '',
      lines: [],
      pending: undefined,
      failed: undefined,
      startedAt: now(),
      readyAt: 0,
      nativeAt: 0,
      stderr: '',
    };
    const fail = (error) => {
      state.failed ??= error;
      if (helper === state) helper = undefined;
      state.pending?.reject(state.failed);
      state.pending = undefined;
    };
    child.stdout.setEncoding('utf8');
    child.stdout.on('data', (chunk) => {
      state.buffer += chunk;
      let end;
      while ((end = state.buffer.indexOf('\n')) >= 0) {
        const line = state.buffer.slice(0, end).replace(/\r$/u, '');
        state.buffer = state.buffer.slice(end + 1);
        if (line === '#ready') {
          state.readyAt ||= now();
          continue;
        }
        if (line === '#native') {
          state.nativeAt ||= now();
          continue;
        }
        if (line !== '.') {
          state.lines.push(line);
          continue;
        }
        const rows = state.lines.splice(0);
        state.pending?.resolve(parseProcessRows(rows));
        state.pending = undefined;
      }
    });
    child.stderr?.setEncoding('utf8');
    child.stderr?.on('data', (chunk) => {
      state.stderr = (state.stderr + chunk).slice(-STDERR_TAIL);
    });
    child.once('error', fail);
    child.once('exit', (code) =>
      fail(new Error(`The Windows process-table helper exited (${code}).${stderrNote(state)}`)),
    );
    child.stdin.on('error', fail);
    // An idle helper never keeps the test process alive; a pending query holds its own timer.
    child.unref();
    child.stdout.unref?.();
    child.stderr?.unref?.();
    child.stdin.unref?.();
    return state;
  };

  /** The answer to the helper's current query, asking a new one only when none is outstanding. */
  const answer = (state) => {
    if (state.pending) return state.pending.promise;
    const pending = { askedAt: now() };
    pending.promise = new Promise((resolveAnswer, rejectAnswer) => {
      pending.resolve = resolveAnswer;
      pending.reject = rejectAnswer;
    });
    // A caller that timed out leaves this promise unobserved; its rejection is reported to the next caller.
    pending.promise.catch(() => {});
    state.pending = pending;
    if (state.failed) pending.reject(state.failed);
    else state.child.stdin.write('query\n');
    return pending.promise;
  };

  const describe = (state) => {
    const age = now() - state.startedAt;
    const last = parseProcessRows(state.lines.slice(-1)).values().next().value;
    const reader = state.nativeAt
      ? `its process reader was ready after ${state.nativeAt - state.startedAt} ms`
      : 'its process reader is not ready';
    const stage = state.readyAt
      ? `PowerShell started after ${state.readyAt - state.startedAt} ms; ${reader}; the query has run ` +
        `${now() - (state.pending?.askedAt ?? now())} ms with ${state.lines.length} rows so far` +
        (last ? ` (last pid ${last.pid} ${last.name})` : '')
      : `PowerShell has not started after ${age} ms`;
    return `${stage}.${stderrNote(state)}`;
  };

  const query = () => {
    if (helper?.pending && now() - helper.pending.askedAt > restartAfterMs) {
      const stale = helper;
      helper = undefined;
      stale.pending.reject(new Error(`The Windows process-table helper was replaced: ${describe(stale)}`));
      stale.pending = undefined;
      stale.child.kill();
    }
    helper ??= start();
    const state = helper;
    return new Promise((resolveQuery, rejectQuery) => {
      const timer = setTimeout(() => {
        rejectQuery(
          new Error(`The Windows process-table helper did not answer within ${timeoutMs} ms: ${describe(state)}`),
        );
      }, timeoutMs);
      answer(state).then(
        (table) => {
          clearTimeout(timer);
          resolveQuery(table);
        },
        (error) => {
          clearTimeout(timer);
          rejectQuery(error);
        },
      );
    });
  };

  return {
    /** Every process now running, keyed by pid. Callers that ask while a query runs share it. */
    snapshot: query,
    /**
     * Start the helper and wait for its first answer, up to `waitMs`, so a test's own polls start
     * warm. Use it in a `beforeAll` whose timeout covers `waitMs`.
     */
    async warm(waitMs = restartAfterMs) {
      helper ??= start();
      const state = helper;
      let timer;
      try {
        await Promise.race([
          answer(state),
          new Promise((_, rejectWarm) => {
            timer = setTimeout(
              () =>
                rejectWarm(
                  new Error(`The Windows process-table helper did not warm within ${waitMs} ms: ${describe(state)}`),
                ),
              waitMs,
            );
          }),
        ]);
      } finally {
        clearTimeout(timer);
      }
    },
    /** End the helper; the next snapshot starts a new one. */
    close() {
      const state = helper;
      helper = undefined;
      state?.child.stdin.end();
    },
  };
}

function stderrNote(state) {
  const text = state.stderr.trim();
  return text ? ` Helper stderr: ${text}` : '';
}

let shared;

/** The process table shared by this test file's Windows fixtures. */
export function windowsProcessTable() {
  shared ??= createProcessTable();
  return shared;
}

const FILETIME = /^\d+$/u;
// FILETIME counts 100 ns ticks since 1601-01-01; the Unix epoch is 11 644 473 600 s later.
const UNIX_EPOCH_TICKS = 116_444_736_000_000_000n;

/** The Windows FILETIME of a `Date.now()` value, as the helper prints a creation time. */
export function windowsFiletime(epochMs) {
  return String(BigInt(Math.floor(epochMs)) * 10_000n + UNIX_EPOCH_TICKS);
}

/**
 * Whether `child` provably descends from a parent created at `parentStarted` (HS2-2XEDBD).
 *
 * Windows never reparents an orphan: a process keeps the pid of its exited creator, and Windows
 * reuses that pid. An MSBuild node left by an earlier native build named a pid that later belonged
 * to a Vite fixture, so a ppid-only walk waited on it. A Windows row's `started` is its creation
 * FILETIME; the link holds only when both times are known (a process the helper may not open
 * reports 0) and the child is not older than the parent. A POSIX row's `started` is `ps` text: the
 * kernel reparents orphans, so a POSIX ppid always names the live parent and needs no proof.
 */
export function provenChild(child, parentStarted) {
  const born = String(child.started ?? '');
  const parentBorn = String(parentStarted ?? '');
  const windowsTimes = [born, parentBorn].filter((time) => FILETIME.test(time)).length;
  if (windowsTimes === 0) return true;
  // A Windows link with an unknown time on either side is unproven.
  if (windowsTimes === 1) return false;
  return BigInt(born) > 0n && BigInt(parentBorn) > 0n && BigInt(born) >= BigInt(parentBorn);
}

/**
 * Every process whose parent chain provably leads to `rootPid` in `table`, nearest first. The
 * root's creation time is `rootStarted` when given (for a root that has exited, a lower bound such
 * as the time the caller spawned it), otherwise its row's.
 */
export function descendantsIn(table, rootPid, { rootStarted } = {}) {
  const found = [{ pid: rootPid, started: rootStarted ?? table.get(rootPid)?.started }];
  for (let index = 0; index < found.length; index += 1) {
    const parent = found[index];
    for (const row of table.values())
      if (row.ppid === parent.pid && provenChild(row, parent.started) && !found.some(({ pid }) => pid === row.pid))
        found.push(row);
  }
  return found.slice(1).map(({ pid }) => pid);
}
