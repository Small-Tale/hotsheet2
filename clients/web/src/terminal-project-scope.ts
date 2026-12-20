export interface TerminalProjectScope {
  id: string;
  root: string;
}
export interface TerminalDrawerActivation {
  projectId: string;
  selectedId: string;
}

function normalizedRoot(root: string): string {
  return root.replace(/[\\/]+$/, '') || root;
}

function containsPath(root: string, path: string): boolean {
  const normalized = normalizedRoot(root);
  return path === normalized || path.startsWith(`${normalized}/`) || path.startsWith(`${normalized}\\`);
}

/** Assign a host-wide terminal to the most specific open project containing its cwd. */
export function terminalProjectOwner(projects: readonly TerminalProjectScope[], cwd?: string): string | undefined {
  if (!cwd) return projects.length === 1 ? projects[0]?.id : undefined;
  return projects
    .filter((project) => containsPath(project.root, cwd))
    .sort((left, right) => normalizedRoot(right.root).length - normalizedRoot(left.root).length)[0]?.id;
}

/**
 * The open project that owns a host-wide terminal: the most specific one containing its launch
 * directory, else its reported directory (HS2-XJ0KD6). The lone-project fallback applies only to a
 * terminal that reports no directory at all, so a terminal in another project's folder is never
 * claimed by the only project open so far, as `remoteTerminalOwner` already does for remote tabs.
 */
export function terminalSessionOwner(
  projects: readonly TerminalProjectScope[],
  session: { launch_cwd?: string | null; cwd?: string | null },
): string | undefined {
  const launch = session.launch_cwd || undefined,
    current = session.cwd || undefined;
  if (launch === undefined && current === undefined) return terminalProjectOwner(projects, undefined);
  return (
    (launch === undefined ? undefined : terminalProjectOwner(projects, launch)) ??
    (current === undefined ? undefined : terminalProjectOwner(projects, current))
  );
}

/** Resolve the project and its remembered drawer surface as one activation snapshot. */
export function terminalDrawerActivation(
  storage: Pick<Storage, 'getItem'>,
  projectId: string,
): TerminalDrawerActivation {
  return {
    projectId,
    selectedId: storage.getItem(`hotsheet.project.${projectId}.terminal-drawer-selection`) || 'grid',
  };
}
