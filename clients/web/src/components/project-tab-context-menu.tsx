import type { TerminalOrchestrator } from '../api';
import type { MenuTrigger } from '../context-menu-position';
import type { FeedbackPrimaryMenuItem } from '../terminal-feedback-primary';
import { AppTabContextMenu } from './app-tab-context-menu';

export type AppTabKind = 'project' | 'terminal' | 'ai-chat';
/** An open tab context menu: where, which tab, and what the tab's terminal runs. */
export interface AppTabMenuState {
  x: number;
  y: number;
  kind: AppTabKind;
  id: string;
  direction: 'left' | 'right';
  /** A remembered project that could not open has no live project to minimize (HS2-TGYKHQ). */
  restoreFailure?: boolean;
  /** HS2-6MNMVB: the orchestrator session in a terminal tab, when one started it here. */
  orchestrator?: Pick<TerminalOrchestrator, 'owner'>;
  /** HS2-H3S7YQ: a terminal tab's feedback-primary command, enabled or disabled with its reason. */
  feedback?: FeedbackPrimaryMenuItem;
  /**
   * HS2-X8E1M2: why this terminal can't be renamed or ended here (read-only or ended remote access).
   * Every command on the terminal's tab is disabled with it, since each one changes the remote server.
   */
  lockedReason?: string;
  /**
   * HS2-QEWM8K: the project's attention label while one of its AI sessions is halted or waiting on the
   * user; the menu then offers Show Waiting Session, described by this label.
   */
  waitingSession?: string;
  /** HS2-QEWM8K: the focused tab a keyboard-opened menu anchors to and returns focus to. */
  trigger?: MenuTrigger;
}

export function ProjectTabContextMenu({
  projectId,
  x,
  y,
  direction = 'right',
  restoreFailure = false,
  waitingSession,
}: {
  projectId: string;
  x: number;
  y: number;
  direction?: 'left' | 'right';
  restoreFailure?: boolean;
  /** HS2-QEWM8K: the project's attention label; offers Show Waiting Session. */
  waitingSession?: string;
}) {
  return (
    <AppTabContextMenu
      kind="project"
      id={projectId}
      x={x}
      y={y}
      direction={direction}
      restoreFailure={restoreFailure}
      waitingSession={waitingSession}
    />
  );
}
