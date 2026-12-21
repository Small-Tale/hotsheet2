//! HS2-XHQ1EH: orchestrator permission requests over the shared runtime.
//!
//! A request the gate files is shown to people through a [`PermissionPrompt`], which
//! the server implements with its permission bridge (`docs/05` §5.7), so it appears as
//! the ordinary permission card with Allow Once, Always Allow and Deny. Without a
//! server the request waits in this machine's ledger and is answered headlessly with
//! `orchestration permission answer`. Either way the answer goes through
//! [`OrchestrationRuntime::permission_answer`], is audited, and wakes the scheduler.
use hotsheet_ticketing::actor::MutationActor;
use hotsheet_ticketing::orchestration::{
    Answered, AuditOutcome, AuditRecord, DecisionAsked, DeclarationState, HostedSession,
    PermissionAction, PermissionAnswer, PermissionRequest, PermissionRule, PermissionState,
    PushAttempt, RetiredAuthority, SessionOwner, SessionRole, retired_authority,
};
use serde::{Deserialize, Serialize};

use super::*;

/// One orchestrator request as people see it: the record and the words for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PromptRequest {
    #[serde(flatten)]
    pub request: PermissionRequest,
    /// The target project's label from the declaration.
    pub target_label: String,
    /// The orchestration project's checkout alias.
    pub owner_label: String,
    /// One sentence naming the action, for example "Start a codex session in API".
    pub summary: String,
}

/// Where a waiting request is shown. The server's implementation enqueues it in the
/// permission bridge with the `orchestrator` requester kind and no waiter.
pub trait PermissionPrompt: Send + Sync {
    /// Show a waiting request. Idempotent by request id: one already shown stays one.
    fn raise(&self, request: &PromptRequest);
    /// The request was answered or withdrawn elsewhere: stop showing it.
    fn settle(&self, request_id: &str, decision: &str);
}

/// A headless process shows nothing; the ledger keeps the request.
pub struct NoPrompt;
impl PermissionPrompt for NoPrompt {
    fn raise(&self, _request: &PromptRequest) {}
    fn settle(&self, _request_id: &str, _decision: &str) {}
}

/// A remembered rule as Settings → Permissions lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleView {
    #[serde(flatten)]
    pub rule: PermissionRule,
    pub target_label: String,
    pub owner_label: String,
    pub summary: String,
}

/// An orchestration project's requests and rules, and any retired authority found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PermissionList {
    pub requests: Vec<PromptRequest>,
    pub rules: Vec<RuleView>,
    /// HS2-0RAZ1J: judgment calls asked on the goal tickets, waiting or answered, by
    /// identifiers: the note a person answers and, once answered, the response.
    pub decisions: Vec<DecisionAsked>,
    /// HS2-XHQ1EH: grant and approval files from before this model. They are never
    /// read as authority; remove them once nothing needs their history.
    pub retired: RetiredAuthority,
}

/// HS2-JWV5S1: what removing the retired files removed, and what is left (nothing,
/// unless another process wrote one back meanwhile).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RetiredRemoved {
    pub removed: RetiredAuthority,
    pub remaining: RetiredAuthority,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnswerPermission {
    pub answer: PermissionAnswer,
}

/// A person remembers a rule ahead of any request (headless setup).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RememberPermission {
    pub target_id: String,
    pub action: PermissionAction,
    /// The AI tool, for `session_start` only.
    #[serde(default)]
    pub tool: Option<String>,
}

/// The rule remembered and what it settled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Remembered {
    #[serde(flatten)]
    pub rule: RuleView,
    /// False when the rule was already remembered.
    pub created: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also_allowed: Vec<String>,
}

/// HS2-E16FWJ: the directory a runtime touches whenever its permission ledger changes
/// (a request filed, answered, remembered or forgotten), so a server on this machine
/// shows a request a headless CLI filed, or settles one it answered, without waiting
/// for a client to read the pending permissions.
pub const PERMISSION_SIGNAL_DIRECTORY: &str = "orchestration-permission-signal";

/// The permission signal's directory under a machine home.
pub fn permission_signal_directory(home: &std::path::Path) -> std::path::PathBuf {
    home.join(PERMISSION_SIGNAL_DIRECTORY)
}

/// The permission signal's current token; `None` before the first change.
pub fn permission_signal_token(home: &std::path::Path) -> Option<String> {
    signal_token(&permission_signal_directory(home))
}

/// HS2-E16FWJ: waits for a machine-local signal directory's token to change (the
/// permission signal; HS2-DX1PQB the hosted-session signal). It holds one platform
/// file watcher for its lifetime; every wait also re-checks the token locally at least
/// once a second, so a missed file event cannot strand it. It never makes a request.
pub struct SignalWaiter {
    directory: std::path::PathBuf,
    seen: Option<String>,
    waiter: hotsheet_jobs::ChangeWaiter,
}

/// The waiter for the permission signal (HS2-E16FWJ).
pub type PermissionSignalWaiter = SignalWaiter;

impl std::fmt::Debug for SignalWaiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignalWaiter")
            .field("seen", &self.seen)
            .finish_non_exhaustive()
    }
}

/// A signal directory's current token; `None` before the first change.
pub fn signal_token(directory: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(directory.join("token")).ok()
}

/// Write a fresh token to a signal directory. Best effort: a missed signal is caught
/// up by the next read.
///
/// HS2-4QRWVQ: the token is written to a temporary file and renamed into place, so a
/// reader sees the old token or the new one, never the truncated file between. An
/// in-place write let a waiter read the empty file as one change and the new token as
/// a second, so one hosted start was announced twice on a slow machine.
pub(super) fn touch_signal(directory: &std::path::Path) {
    let _ = write_signal_token(directory);
}

fn write_signal_token(directory: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write as _;
    std::fs::create_dir_all(directory)?;
    let mut staged = tempfile::NamedTempFile::new_in(directory)?;
    staged.write_all(ulid::Ulid::new().to_string().as_bytes())?;
    hotsheet_sync::files::persist(staged, directory.join("token"))?;
    Ok(())
}

impl SignalWaiter {
    /// Start watching `home`'s permission signal; a change already written counts as
    /// seen.
    pub fn new(home: &std::path::Path) -> std::io::Result<Self> {
        Self::at(&permission_signal_directory(home))
    }

    /// Start watching one signal directory; a change already written counts as seen.
    pub fn at(directory: &std::path::Path) -> std::io::Result<Self> {
        Self::since(directory, signal_token(directory))
    }

    /// HS2-TWSXK7: start watching one signal directory from a token read earlier, so a
    /// change written while the watcher was still starting is reported by the first
    /// wait instead of being taken as already seen.
    pub fn since(directory: &std::path::Path, seen: Option<String>) -> std::io::Result<Self> {
        // HS2-6RQVFY: `wait` reads the token before and after each wait, so the stream
        // starts in the background instead of holding the caller for its start.
        let waiter = hotsheet_jobs::ChangeWaiter::starting(&[directory])?;
        Ok(Self {
            directory: directory.to_path_buf(),
            seen,
            waiter,
        })
    }

    /// HS2-492NHE: stop waiting for changes from a runtime stop hook.
    pub fn cancel_handle(&self) -> impl Fn() + Send + Sync + use<> {
        self.waiter.cancel_handle()
    }

    /// Wait at most `timeout` for the signal to change since the last change seen.
    /// Returns whether it changed. Cancellation ends the wait without a change.
    pub fn wait(&mut self, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        while !self.waiter.is_cancelled() {
            let token = signal_token(&self.directory);
            if token != self.seen {
                self.seen = token;
                return true;
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return false;
            }
            self.waiter.wait(remaining);
        }
        false
    }
}

/// The sentence for an action on a target, by identifiers and labels only.
pub fn permission_summary(
    action: PermissionAction,
    tool: Option<&str>,
    model: Option<&str>,
    target_label: &str,
) -> String {
    let tool = tool.unwrap_or("AI");
    let model = model.map(|model| format!(" ({model})")).unwrap_or_default();
    match action {
        PermissionAction::TicketsWrite => format!("Create or change tickets in {target_label}"),
        PermissionAction::WorkStart => format!("Start work on a ticket in {target_label}"),
        PermissionAction::SessionStart => {
            format!("Start a {tool}{model} session in {target_label}")
        }
        PermissionAction::ValidationRun => format!("Run a validation step in {target_label}"),
        PermissionAction::DeploymentsRun => format!("Run a deployment in {target_label}"),
        PermissionAction::ProvisionalDispatch => {
            format!("Build ahead of a pending check in {target_label}")
        }
    }
}

/// A permission request names a worker, not a replaceable planner role or project
/// primary. Recheck the hosted session itself before reserving its notice.
fn is_requesting_planner(
    session: &HostedSession,
    request: &PermissionRequest,
    terminal_id: Option<&str>,
) -> bool {
    terminal_id.is_none_or(|id| id == session.session_id)
        && session.role == SessionRole::Planner
        && session.owner == SessionOwner::Orchestrator
        && session.checkout_id == request.key.target.owner_checkout_id
        && session.origin.owner_checkout_id == request.key.target.owner_checkout_id
        && session.started
        && session.ended_at_ms.is_none()
        && session.stopping.is_none()
        && !session.paused
        && request.requested_at_ms >= session.created_at_ms
        && hotsheet_aitools::session_worker_id(&session.tool, &session.session_id)
            == request.actor_id
}

impl OrchestrationRuntime {
    /// HS2-XHQ1EH: show this runtime's waiting requests through `prompt`.
    #[must_use]
    pub fn with_permission_prompt(mut self, prompt: Arc<dyn PermissionPrompt>) -> Self {
        self.prompt = prompt;
        self
    }

    /// HS2-E16FWJ: the directory this runtime's permission signal is written in.
    pub fn permission_signal_dir(&self) -> std::path::PathBuf {
        permission_signal_directory(&self.home)
    }

    /// HS2-E16FWJ: the permission signal's current token; `None` before any change.
    pub fn permission_signal_now(&self) -> Option<String> {
        permission_signal_token(&self.home)
    }

    /// HS2-E16FWJ: a waiter on this runtime's permission signal.
    pub fn permission_signal_waiter(&self) -> std::io::Result<PermissionSignalWaiter> {
        PermissionSignalWaiter::new(&self.home)
    }

    /// HS2-E16FWJ: tell every server on this machine that the permission ledger
    /// changed. Best effort: a missed signal is caught up by the next client read.
    pub(super) fn permission_signal(&self) {
        touch_signal(&permission_signal_directory(&self.home));
    }

    /// Labels of the owner and of one of its targets. A target that is no longer
    /// declared keeps its id as the label.
    fn permission_labels(&self, owner_id: &str, target_id: &str) -> (String, String) {
        let owner_label = self
            .checkouts
            .describe(owner_id)
            .map(|checkout| checkout.alias)
            .ok()
            .filter(|alias| !alias.is_empty())
            .unwrap_or_else(|| owner_id.to_owned());
        let target_label = self
            .declarations(owner_id)
            .ok()
            .and_then(|view| {
                view.targets
                    .into_iter()
                    .find(|target| target.target_id == target_id)
                    .filter(|target| target.state == DeclarationState::Active)
                    .map(|target| target.label)
            })
            .unwrap_or_else(|| target_id.to_owned());
        (owner_label, target_label)
    }

    pub(super) fn prompt_request(&self, request: &PermissionRequest) -> PromptRequest {
        let (owner_label, target_label) = self.permission_labels(
            &request.key.target.owner_checkout_id,
            &request.key.target.target_id,
        );
        PromptRequest {
            summary: permission_summary(
                request.key.action,
                request.key.tool.as_deref(),
                request.model.as_deref(),
                &target_label,
            ),
            request: request.clone(),
            target_label,
            owner_label,
        }
    }

    fn rule_view(&self, rule: PermissionRule) -> RuleView {
        let (owner_label, target_label) = self.permission_labels(
            &rule.key.target.owner_checkout_id,
            &rule.key.target.target_id,
        );
        RuleView {
            summary: permission_summary(
                rule.key.action,
                rule.key.tool.as_deref(),
                None,
                &target_label,
            ),
            rule,
            target_label,
            owner_label,
        }
    }

    /// Show a waiting request through the prompt. Never fails the gate.
    pub(super) fn show_permission(&self, _target: &TargetRef, request: &PermissionRequest) {
        self.prompt.raise(&self.prompt_request(request));
    }

    /// An orchestration project's permission requests (oldest first) and remembered
    /// rules. Reads this machine's ledger only.
    pub fn permission_list(
        &self,
        owner_id: &str,
        tx: &mut Transaction<'_>,
    ) -> Result<PermissionList, OrchestrationError> {
        let ledger = self.permission_ledger();
        Ok(PermissionList {
            requests: ledger
                .list(owner_id, tx.clock.now_ms())?
                .iter()
                .map(|request| self.prompt_request(request))
                .collect(),
            rules: ledger
                .rules(owner_id)?
                .into_iter()
                .map(|rule| self.rule_view(rule))
                .collect(),
            decisions: ledger.decisions(owner_id)?,
            retired: retired_authority(&self.home),
        })
    }

    /// HS2-JWV5S1: the retired grant and approval files on this machine, with their
    /// counts. Never read as authority.
    pub fn retired_permissions(
        &self,
        owner_id: &str,
    ) -> Result<RetiredAuthority, OrchestrationError> {
        self.owner(owner_id)?;
        Ok(retired_authority(&self.home))
    }

    /// HS2-JWV5S1: remove the retired grant and approval files from this machine and
    /// answer what was removed. A person's act: an `ai` or `system` actor is refused.
    /// Idempotent: once they are gone it removes nothing and audits nothing.
    pub fn retired_permissions_remove(
        &self,
        owner_id: &str,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<RetiredRemoved, OrchestrationError> {
        self.owner(owner_id)?;
        if !access::is_person(actor) {
            return Err(OrchestrationError::Forbidden(
                "only a person removes the retired grant and approval files",
            ));
        }
        let removed = hotsheet_ticketing::orchestration::remove_retired_authority(&self.home)?;
        for (present, reason) in [
            (removed.grants_file, "grants_file"),
            (removed.approvals_file, "approvals_file"),
        ] {
            if present {
                self.audit_record(
                    owner_id,
                    AuditRecord {
                        at_ms: tx.clock.now_ms(),
                        actor_role: access::role_code(actor),
                        actor_id: actor.and_then(|actor| actor.id.clone()),
                        target_id: None,
                        action: "retired_remove".into(),
                        operation_id: None,
                        outcome: AuditOutcome::Revoked,
                        reason: Some(reason.into()),
                        permission_id: None,
                        requested_by: None,
                    },
                )?;
            }
        }
        Ok(RetiredRemoved {
            removed,
            remaining: retired_authority(&self.home),
        })
    }

    /// Every waiting request on this machine, as a server shows them after it starts.
    pub fn pending_permissions(&self, now_ms: u64) -> Vec<PromptRequest> {
        self.permission_ledger()
            .pending_everywhere(now_ms)
            .unwrap_or_default()
            .iter()
            .map(|request| self.prompt_request(request))
            .collect()
    }

    /// Every remembered rule on this machine, for Settings → Permissions. Rules of
    /// orphaned targets are forgotten first (HS2-5675T5), so the list shows what can
    /// still answer.
    pub fn permission_rules_everywhere(&self) -> Vec<RuleView> {
        let _ = self.forget_orphaned_permission_rules(hotsheet_ticketing::Clock::now_ms(
            &super::request::Clock,
        ));
        self.permission_ledger()
            .all_rules()
            .unwrap_or_default()
            .into_iter()
            .map(|rule| self.rule_view(rule))
            .collect()
    }

    /// A person's answer to one request: Allow Once, Always Allow (which remembers a
    /// rule and allows every waiting request with the same key) or Deny. An AI actor
    /// is refused. The answer is audited, the prompt stops showing every request it
    /// settled, and the scheduler is woken.
    pub fn permission_answer(
        &self,
        owner_id: &str,
        request_id: &str,
        answer: PermissionAnswer,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<Answered, OrchestrationError> {
        access::person(actor)?;
        let answer_once = |tx: &mut Transaction<'_>| {
            self.permission_ledger().answer(
                owner_id,
                request_id,
                answer,
                actor.and_then(|actor| actor.id.clone()),
                tx,
            )
        };
        // HS2-5675T5: at the rule cap, forget the rules of orphaned targets and try once
        // more; the cap still refuses when every rule is live.
        let answered = match answer_once(tx) {
            Err(OrchestrationError::Capacity)
                if !self
                    .forget_orphaned_permission_rules(tx.clock.now_ms())?
                    .is_empty() =>
            {
                answer_once(tx)?
            }
            other => other?,
        };
        if answered.changed {
            let (decision, outcome) = match answer {
                PermissionAnswer::Deny => ("deny:once", AuditOutcome::Rejected),
                PermissionAnswer::AllowOnce => ("allow:once", AuditOutcome::Approved),
                PermissionAnswer::AlwaysAllow => ("allow:always", AuditOutcome::Approved),
            };
            let request = &answered.request;
            self.audit_record(
                owner_id,
                AuditRecord {
                    at_ms: tx.clock.now_ms(),
                    actor_role: access::role_code(actor),
                    actor_id: actor.and_then(|actor| actor.id.clone()),
                    target_id: Some(request.key.target.target_id.clone()),
                    action: "permission_answer".into(),
                    operation_id: Some(request.operation_id.clone()),
                    outcome,
                    reason: Some(request.key.action.code().into()),
                    permission_id: Some(request.request_id.clone()),
                    requested_by: None,
                },
            )?;
            if let Some(rule) = &answered.rule {
                self.audit_record(
                    owner_id,
                    AuditRecord {
                        at_ms: tx.clock.now_ms(),
                        actor_role: access::role_code(actor),
                        actor_id: actor.and_then(|actor| actor.id.clone()),
                        target_id: Some(rule.key.target.target_id.clone()),
                        action: "permission_remember".into(),
                        operation_id: None,
                        outcome: AuditOutcome::Changed,
                        reason: Some(rule.key.action.code().into()),
                        permission_id: Some(rule.rule_id.clone()),
                        requested_by: None,
                    },
                )?;
            }
            self.prompt.settle(request_id, decision);
            for other in &answered.also_allowed {
                self.prompt.settle(other, "allow:always");
            }
            // HS2-XHQ1EH: an answer is news to a scheduler that was waiting on it.
            Self::scheduler_wake_at(&self.home);
            self.permission_signal();
        }
        Ok(answered)
    }

    /// A person remembers a rule ahead of any request: the headless counterpart of
    /// Always Allow, for setup scripts and fixtures. The target must be declared
    /// (adding the project is the consent the rule builds on). An AI actor is refused.
    pub fn permission_remember(
        &self,
        owner_id: &str,
        request: RememberPermission,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<Remembered, OrchestrationError> {
        access::person(actor)?;
        let target = Self::target_ref(owner_id, &request.target_id)?;
        if !self.declared(owner_id)?.contains(&request.target_id) {
            return Err(OrchestrationError::NotFound);
        }
        let key = hotsheet_ticketing::orchestration::PermissionKey {
            target,
            action: request.action,
            tool: request.tool,
        };
        let remember_once = |tx: &mut Transaction<'_>| {
            self.permission_ledger().remember(
                key.clone(),
                actor.and_then(|actor| actor.id.clone()),
                tx,
            )
        };
        // HS2-5675T5: at the rule cap, forget the rules of orphaned targets and try once
        // more; the cap still refuses when every rule is live.
        let (rule, created, also_allowed) = match remember_once(tx) {
            Err(OrchestrationError::Capacity)
                if !self
                    .forget_orphaned_permission_rules(tx.clock.now_ms())?
                    .is_empty() =>
            {
                remember_once(tx)?
            }
            other => other?,
        };
        if created {
            self.audit_record(
                owner_id,
                AuditRecord {
                    at_ms: tx.clock.now_ms(),
                    actor_role: access::role_code(actor),
                    actor_id: actor.and_then(|actor| actor.id.clone()),
                    target_id: Some(rule.key.target.target_id.clone()),
                    action: "permission_remember".into(),
                    operation_id: None,
                    outcome: AuditOutcome::Changed,
                    reason: Some(rule.key.action.code().into()),
                    permission_id: Some(rule.rule_id.clone()),
                    requested_by: None,
                },
            )?;
            for other in &also_allowed {
                self.prompt.settle(other, "allow:always");
            }
            // A waiting request it allowed is news to a scheduler.
            if !also_allowed.is_empty() {
                Self::scheduler_wake_at(&self.home);
            }
            self.permission_signal();
        }
        Ok(Remembered {
            rule: self.rule_view(rule),
            created,
            also_allowed,
        })
    }

    /// Forget one remembered rule. Withdrawing authority needs an identified actor
    /// and no binding, manifest or reachable target, so it always works.
    pub fn permission_forget(
        &self,
        owner_id: &str,
        rule_id: &str,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<PermissionRule, OrchestrationError> {
        if actor.and_then(|actor| actor.id.as_ref()).is_none() && !access::is_person(actor) {
            return Err(OrchestrationError::Invalid(
                "an identified actor is required to forget a permission rule",
            ));
        }
        let rule = self.permission_ledger().forget(owner_id, rule_id)?;
        self.audit_record(
            owner_id,
            AuditRecord {
                at_ms: tx.clock.now_ms(),
                actor_role: access::role_code(actor),
                actor_id: actor.and_then(|actor| actor.id.clone()),
                target_id: Some(rule.key.target.target_id.clone()),
                action: "permission_forget".into(),
                operation_id: None,
                outcome: AuditOutcome::Revoked,
                reason: Some(rule.key.action.code().into()),
                permission_id: Some(rule.rule_id.clone()),
                requested_by: None,
            },
        )?;
        self.permission_signal();
        Ok(rule)
    }

    /// HS2-5675T5: forget, audited, every remembered rule whose target can no longer
    /// act: its declaration was removed from the owner's manifest (a removal is final,
    /// target ids are never reused), or its owner checkout is no longer registered on
    /// this machine. A rule is never forgotten on a guess: an owner whose manifest
    /// cannot be read, a checkout whose directory is missing (an unmounted volume), or
    /// a target its manifest does not name at all (an older branch checked out) keeps
    /// its rules. Each forgotten rule is a `permission_forget` entry (outcome
    /// `revoked`, reason `target_removed` or `owner_removed`, no actor) in its owner's
    /// journal, and Settings → Permissions is told. Answers the rules forgotten.
    pub fn forget_orphaned_permission_rules(
        &self,
        now_ms: u64,
    ) -> Result<Vec<PermissionRule>, OrchestrationError> {
        let ledger = self.permission_ledger();
        let rules = ledger.all_rules()?;
        let owners: std::collections::BTreeSet<&str> = rules
            .iter()
            .map(|rule| rule.key.target.owner_checkout_id.as_str())
            .collect();
        let mut orphaned = std::collections::BTreeMap::new();
        for owner_id in owners {
            let targets = rules
                .iter()
                .map(|rule| &rule.key.target)
                .filter(|target| target.owner_checkout_id == owner_id);
            match self.checkouts.describe(owner_id) {
                Err(CheckoutError::NotFound(_)) => {
                    for target in targets {
                        orphaned.insert(target.clone(), "owner_removed");
                    }
                }
                Ok(owner) if owner.id == owner_id => {
                    let Ok(manifest) = self.flow(&owner).and_then(|flow| flow.declarations())
                    else {
                        continue;
                    };
                    for target in targets {
                        let removed = manifest.targets.iter().any(|declared| {
                            declared.target_id == target.target_id
                                && declared.state == DeclarationState::Removed
                        });
                        if removed {
                            orphaned.insert(target.clone(), "target_removed");
                        }
                    }
                }
                _ => {}
            }
        }
        if orphaned.is_empty() {
            return Ok(Vec::new());
        }
        let forgotten = ledger.forget_targets(&orphaned.keys().cloned().collect())?;
        for rule in &forgotten {
            let target = &rule.key.target;
            self.audit_record(
                &target.owner_checkout_id,
                AuditRecord {
                    at_ms: now_ms,
                    actor_role: None,
                    actor_id: None,
                    target_id: Some(target.target_id.clone()),
                    action: "permission_forget".into(),
                    operation_id: None,
                    outcome: AuditOutcome::Revoked,
                    reason: orphaned.get(target).map(|reason| (*reason).to_owned()),
                    permission_id: Some(rule.rule_id.clone()),
                    requested_by: None,
                },
            )?;
        }
        if !forgotten.is_empty() {
            self.permission_signal();
        }
        Ok(forgotten)
    }

    /// Show every waiting request through the prompt, as a server does when it starts
    /// or when a client reads the bridge. Idempotent.
    pub fn show_waiting_permissions(&self, now_ms: u64) {
        for request in self.pending_permissions(now_ms) {
            self.prompt.raise(&request);
        }
    }

    /// HS2-REMFB3: wake the original hosted planner when a person settles its
    /// exact permission request. Called by the server's permission-signal follower
    /// and on a planner's readiness events. A busy planner may act on the decision
    /// during its own turn; wait for its safe point and skip a consumed grant.
    /// A disconnected planner, or a later planner for the same project, receives
    /// nothing. The push is a notice, never authority or an operation replay.
    pub fn notify_planner_permissions(
        &self,
        terminal_id: Option<&str>,
        now_ms: u64,
    ) -> Result<usize, OrchestrationError> {
        if self.sessions.stopping() {
            return Ok(0);
        }
        let registry = self.hosted_sessions_registry();
        let planners: Vec<_> = registry
            .running()?
            .into_iter()
            .filter(|session| {
                session.role == SessionRole::Planner
                    && terminal_id.is_none_or(|id| id == session.session_id)
            })
            .collect();
        if planners.is_empty() {
            return Ok(0);
        }
        let ledger = self.permission_ledger();
        let mut attempted = 0;
        for request in ledger.unnotified_decisions(now_ms)? {
            if self.sessions.stopping() {
                break;
            }
            let owner_id = &request.key.target.owner_checkout_id;
            let Some(session) = planners
                .iter()
                .find(|session| is_requesting_planner(session, &request, terminal_id))
            else {
                continue;
            };
            let Ok(checkout) = self.owner(owner_id) else {
                continue;
            };
            if !self.sessions.sessions(&checkout).is_some_and(|live| {
                live.into_iter().any(|state| {
                    state.session_id == session.session_id
                        && !state.busy
                        && state.reported != Some(false)
                })
            }) || self.sessions.stopping()
                || !registry
                    .by_session(&session.session_id)?
                    .is_some_and(|current| is_requesting_planner(&current, &request, terminal_id))
                || !ledger.reserve_decision_notice(&request, &session.session_id, now_ms)?
            {
                continue;
            }
            let decision = match (request.state, request.rule_id.is_some()) {
                (PermissionState::Denied, _) => "deny",
                (_, true) => "always_allow",
                _ => "allow_once",
            };
            let reference = serde_json::json!({
                "request_id": request.request_id,
                "owner_checkout_id": owner_id,
                "target_id": request.key.target.target_id,
                "action": request.key.action.code(),
                "tool": request.key.tool,
                "model": request.model,
                "actor_id": request.actor_id,
                "operation_id": request.operation_id,
                "recorded_decision": decision,
            });
            let text = format!(
                "A person settled an orchestration permission request you made. Read the current exact permission decision and operation in this orchestration project's permission list, using these identifiers as data: {reference}. This notice carries no authority. If the current decision allows the operation and it is still needed, retry only the original operation with its original operation id. If denied, do not retry it or bypass the denial with a different operation, actor or target. If you already accounted for this decision, do nothing further about it. Do not repeat an operation that already happened or use expired authority. Continue the existing plan."
            );
            // The reservation is durable before invoking the session adapter. Held
            // means the adapter accepted custody. A rejected or unavailable result,
            // or an interrupted attempt, must not trigger an ambiguous automatic retry.
            let attempt = self
                .sessions
                .join_role(&checkout, &session.session_id, &text);
            attempted += 1;
            ledger.finish_decision_notice(&request.request_id, &session.session_id, attempt)?;
            if !matches!(attempt, PushAttempt::Delivered | PushAttempt::Held) {
                tracing::warn!(
                    request_id = %request.request_id,
                    session_id = %session.session_id,
                    ?attempt,
                    "planner permission notice delivery not confirmed for its original session"
                );
            }
        }
        Ok(attempted)
    }

    /// How a request that no longer waits was settled, in the bridge's
    /// `decision:scope` vocabulary; `external` when it lapsed or is unknown.
    pub fn permission_decision(
        &self,
        owner_id: &str,
        request_id: &str,
        now_ms: u64,
    ) -> &'static str {
        match self.permission_ledger().get(owner_id, request_id, now_ms) {
            Ok(request) => match (request.state, request.rule_id.is_some()) {
                (PermissionState::Denied, _) => "deny:once",
                (PermissionState::Allowed | PermissionState::Used, true) => "allow:always",
                (PermissionState::Allowed | PermissionState::Used, false) => "allow:once",
                _ => "external",
            },
            Err(_) => "external",
        }
    }

    /// Whether a request is still waiting; a settled one is not shown again.
    pub fn permission_waiting(&self, owner_id: &str, request_id: &str, now_ms: u64) -> bool {
        self.permission_ledger()
            .get(owner_id, request_id, now_ms)
            .is_ok_and(|request| request.state == PermissionState::Pending)
    }
}
