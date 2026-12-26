//! When and how a lost-claim notice reaches a live AI session (HS2-23G0Z8,
//! `docs/36-resource-claims.md` §36.14).
//!
//! A queued prompt reaches the model of a busy session only when its turn ends (HS2-ACPYJW
//! measured 4 s and 8 s for the held Codex 0.179.0 turns). Both supported tools instead read
//! `PreToolUse` hook context before each tool call, so a session whose tool-boundary hook has
//! asked for notices is told at its next tool call. This ledger is the pure, in-memory decision
//! record per terminal session:
//!
//! - a busy turn whose session has a proven tool-boundary hook **holds** the notice for that
//!   hook instead of queueing it; a turn that ends with it still pending is pushed at once;
//! - any other session is pushed through its transport **once** per session, never again on
//!   every sync pass;
//! - a confirmed push into an idle session is a delivery (the prompt starts its turn); a
//!   confirmed push into a busy turn is only acceptance and is acknowledged when that turn ends;
//!   an unconfirmed push stays pending (HS2-NMZX5D).
//!
//! A new session id in the terminal starts a fresh record, so a restarted session is told again.

use std::collections::HashMap;
use std::path::PathBuf;

use hotsheet_ticketing::claim_gate::ClaimConflict;

/// What to do with one pending conflict for one session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// Leave it pending for the session's next tool-boundary hook.
    Hold,
    /// Push it through the session's transport now.
    Push,
    /// This session was already pushed this conflict; do nothing.
    Skip,
}

/// What a sync pass must do with a push's outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Acknowledge the conflict now.
    Acknowledge,
    /// Keep it pending; the ledger acknowledges it when the busy turn ends.
    AtTurnEnd,
    /// Keep it pending for the hook, CLI or MCP fallback.
    Pending,
}

/// Work a finished turn releases.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TurnEnd {
    /// Conflicts accepted into the turn that just ended, with their store roots: the tool reads
    /// its queue now.
    pub acknowledge: Vec<(PathBuf, ClaimConflict)>,
    /// `(project, store root)` passes that held a notice for this turn's tool boundary: rerun
    /// them, now that the session is idle.
    pub rerun: Vec<(PathBuf, PathBuf)>,
}

#[derive(Debug, Default)]
struct SessionNotices {
    session: Option<String>,
    /// The session's `PreToolUse` hook has asked for notices, so it reads them mid-turn.
    tool_boundary: bool,
    /// Conflicts pushed (or being pushed) through the transport to this session.
    pushed: Vec<ClaimConflict>,
    /// Accepted into a busy turn: acknowledged when that turn ends.
    queued: Vec<(PathBuf, ClaimConflict)>,
    /// Passes whose notices wait for this turn's tool boundary.
    held: Vec<(PathBuf, PathBuf)>,
}

/// Every live terminal's notice record, keyed by terminal id.
#[derive(Debug, Default)]
pub struct ClaimNoticeLedger(HashMap<String, SessionNotices>);

impl ClaimNoticeLedger {
    fn session(&mut self, terminal: &str, session: Option<&str>) -> &mut SessionNotices {
        let entry = self.0.entry(terminal.to_owned()).or_default();
        if entry.session.as_deref() != session {
            *entry = SessionNotices {
                session: session.map(str::to_owned),
                ..SessionNotices::default()
            };
        }
        entry
    }

    /// The session's tool-boundary hook asked for notices: it can be told mid-turn.
    pub fn tool_boundary(&mut self, terminal: &str, session: Option<&str>) {
        self.session(terminal, session).tool_boundary = true;
    }

    /// Decide one conflict for `terminal`'s current `session`. A [`Plan::Push`] reserves the
    /// push, so a concurrent pass skips it; call [`Self::pushed`] or [`Self::push_failed`] after.
    pub fn plan(
        &mut self,
        terminal: &str,
        session: Option<&str>,
        busy: bool,
        conflict: &ClaimConflict,
    ) -> Plan {
        let entry = self.session(terminal, session);
        if entry.pushed.contains(conflict) {
            return Plan::Skip;
        }
        if busy && entry.tool_boundary {
            return Plan::Hold;
        }
        entry.pushed.push(conflict.clone());
        Plan::Push
    }

    /// Remember that the pass over `store_root` of `project` held a notice for this turn.
    pub fn hold(
        &mut self,
        terminal: &str,
        session: Option<&str>,
        project: PathBuf,
        store_root: PathBuf,
    ) {
        let entry = self.session(terminal, session);
        let pass = (project, store_root);
        if !entry.held.contains(&pass) {
            entry.held.push(pass);
        }
    }

    /// A reserved push did not reach the session: the next pass may try again.
    pub fn push_failed(&mut self, terminal: &str, session: Option<&str>, conflict: &ClaimConflict) {
        self.session(terminal, session)
            .pushed
            .retain(|pushed| pushed != conflict);
    }

    /// A reserved push reached the transport. `busy` is the turn state the push was planned in.
    pub fn pushed(
        &mut self,
        terminal: &str,
        session: Option<&str>,
        busy: bool,
        confirmed: bool,
        store_root: PathBuf,
        conflict: &ClaimConflict,
    ) -> Outcome {
        match (confirmed, busy) {
            (false, _) => Outcome::Pending,
            (true, false) => Outcome::Acknowledge,
            (true, true) => {
                self.session(terminal, session)
                    .queued
                    .push((store_root, conflict.clone()));
                Outcome::AtTurnEnd
            }
        }
    }

    /// `terminal`'s turn ended: release what waited for it.
    pub fn turn_ended(&mut self, terminal: &str) -> TurnEnd {
        let Some(entry) = self.0.get_mut(terminal) else {
            return TurnEnd::default();
        };
        TurnEnd {
            acknowledge: std::mem::take(&mut entry.queued),
            rerun: std::mem::take(&mut entry.held),
        }
    }

    /// The terminal or its session ended. Unread notices stay pending in the store for the CLI,
    /// MCP or the next session.
    pub fn forget(&mut self, terminal: &str) {
        self.0.remove(terminal);
    }
}

#[cfg(test)]
#[path = "claim_notice_ledger_tests.rs"]
mod tests;
